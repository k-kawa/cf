use anyhow::{anyhow, bail, Context, Result};
use reqwest::blocking::{Client, Response};
use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, AUTHORIZATION, CONTENT_TYPE, USER_AGENT};
use reqwest::Method;
use serde_json::{json, Value};
use std::time::Duration;
use url::Url;

pub const DEFAULT_API_BASE_URL: &str = "https://api.cloudflare.com/client/v4";
const RETRYABLE_STATUSES: &[u16] = &[408, 429, 502, 503, 504];

#[derive(Debug)]
pub enum ApiResponse {
    Json(Value),
    Text(String),
    Binary(Vec<u8>),
    Empty,
}

pub struct CloudflareClient {
    http: Client,
    base_url: String,
    token: String,
    max_retries: usize,
}

impl CloudflareClient {
    pub fn new(token: String) -> Result<Self> {
        let base_url = std::env::var("CLOUDFLARE_API_BASE_URL")
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| DEFAULT_API_BASE_URL.to_string());

        let mut builder = Client::builder().timeout(Duration::from_secs(60));
        if base_url.starts_with("http://127.0.0.1") || base_url.starts_with("http://localhost") {
            builder = builder.no_proxy();
        }
        let http = builder
            .build()
            .context("Failed to initialize HTTP client")?;

        Ok(Self {
            http,
            base_url: base_url.trim_end_matches('/').to_string(),
            token,
            max_retries: 2,
        })
    }

    pub fn build_url(&self, api_path: &str, query: &[(String, String)]) -> Result<Url> {
        let clean_path = api_path.trim_start_matches('/');
        let full = format!("{}/{clean_path}", self.base_url);
        let mut url = Url::parse(&full).with_context(|| format!("Invalid API URL: {full}"))?;
        if !query.is_empty() {
            let mut pairs = url.query_pairs_mut();
            for (k, v) in query {
                pairs.append_pair(k, v);
            }
        }
        Ok(url)
    }

    pub fn request(
        &self,
        method: &str,
        api_path: &str,
        query: &[(String, String)],
        body: Option<&Value>,
    ) -> Result<ApiResponse> {
        let http_method: Method = method
            .parse()
            .with_context(|| format!("Invalid HTTP method: {method}"))?;
        let url = self.build_url(api_path, query)?;

        let mut headers = HeaderMap::new();
        headers.insert(
            AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {}", self.token))
                .context("Invalid auth token header")?,
        );
        headers.insert(
            USER_AGENT,
            HeaderValue::from_str(&format!("cf-rs/{}", env!("CARGO_PKG_VERSION")))
                .unwrap_or_else(|_| HeaderValue::from_static("cf-rs/1.0.0")),
        );
        headers.insert(ACCEPT, HeaderValue::from_static("*/*"));
        if body.is_some() {
            headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        }

        let mut attempt = 0usize;
        let resp = loop {
            let mut req = self
                .http
                .request(http_method.clone(), url.clone())
                .headers(headers.clone());
            if let Some(b) = body {
                req = req.json(b);
            }
            let r = req
                .send()
                .with_context(|| format!("Request failed: {method} {url}"))?;
            let status = r.status().as_u16();
            if attempt < self.max_retries && RETRYABLE_STATUSES.contains(&status) {
                let wait = retry_delay(&r, attempt);
                std::thread::sleep(wait);
                attempt += 1;
                continue;
            }
            break r;
        };

        parse_response(resp)
    }

    pub fn request_multipart(
        &self,
        method: &str,
        api_path: &str,
        query: &[(String, String)],
        form: reqwest::blocking::multipart::Form,
    ) -> Result<ApiResponse> {
        let http_method: Method = method
            .parse()
            .with_context(|| format!("Invalid HTTP method: {method}"))?;
        let url = self.build_url(api_path, query)?;

        let mut headers = HeaderMap::new();
        headers.insert(
            AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {}", self.token))
                .context("Invalid auth token header")?,
        );
        headers.insert(
            USER_AGENT,
            HeaderValue::from_str(&format!("cf-rs/{}", env!("CARGO_PKG_VERSION")))
                .unwrap_or_else(|_| HeaderValue::from_static("cf-rs/1.0.0")),
        );
        headers.insert(ACCEPT, HeaderValue::from_static("*/*"));

        let resp = self
            .http
            .request(http_method, url.clone())
            .headers(headers)
            .multipart(form)
            .send()
            .with_context(|| format!("Multipart request failed: {method} {url}"))?;

        parse_response(resp)
    }

    pub fn get_json(&self, api_path: &str, query: &[(String, String)]) -> Result<Value> {
        match self.request("GET", api_path, query, None)? {
            ApiResponse::Json(v) => Ok(v),
            ApiResponse::Empty => Ok(Value::Null),
            ApiResponse::Text(t) => Ok(Value::String(t)),
            ApiResponse::Binary(_) => bail!("Unexpected binary response from {api_path}"),
        }
    }

    /// Resolve Cloudflare Account ID: explicit flag -> CLOUDFLARE_ACCOUNT_ID -> auto-detect if single account.
    pub fn resolve_account_id(&self, explicit: Option<&str>) -> Result<String> {
        if let Some(id) = explicit {
            if !id.is_empty() {
                return Ok(id.to_string());
            }
        }
        if let Ok(id) = std::env::var("CLOUDFLARE_ACCOUNT_ID") {
            if !id.trim().is_empty() {
                return Ok(id.trim().to_string());
            }
        }
        if let Ok(cwd) = std::env::current_dir() {
            if let Ok(Some(cfg)) = crate::config::load_project_config(&cwd, None) {
                if let Some(id) = cfg.account_id {
                    if !id.is_empty() {
                        return Ok(id);
                    }
                }
            }
        }

        let resp = self.get_json("/accounts", &[("per_page".to_string(), "50".to_string())])?;
        let accounts = extract_array(&resp);
        match accounts.len() {
            1 => accounts[0]
                .get("id")
                .and_then(Value::as_str)
                .map(str::to_string)
                .ok_or_else(|| anyhow!("Account object missing 'id'")),
            0 => bail!("No Cloudflare accounts found for this token. Pass --account-id or set CLOUDFLARE_ACCOUNT_ID."),
            n => {
                let list: Vec<String> = accounts
                    .iter()
                    .take(10)
                    .filter_map(|a| {
                        let id = a.get("id")?.as_str()?;
                        let name = a.get("name").and_then(Value::as_str).unwrap_or("");
                        Some(format!("  {id}  ({name})"))
                    })
                    .collect();
                bail!(
                    "Multiple accounts found ({n}). Specify one with --account-id or CLOUDFLARE_ACCOUNT_ID:\n{}",
                    list.join("\n")
                )
            }
        }
    }

    /// Resolve Cloudflare Zone ID: accepts either a 32-char hex Zone ID or a domain name.
    pub fn resolve_zone_id(&self, explicit: Option<&str>) -> Result<String> {
        let candidate = explicit
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| {
                std::env::var("CLOUDFLARE_ZONE_ID")
                    .ok()
                    .filter(|s| !s.trim().is_empty())
                    .map(|s| s.trim().to_string())
            })
            .ok_or_else(|| {
                anyhow!("Zone ID or domain name is required. Pass -z / --zone <id|domain> or set CLOUDFLARE_ZONE_ID.")
            })?;

        if is_hex_id(&candidate) {
            return Ok(candidate);
        }

        // Treat as domain name and look up via /zones?name=<domain>
        let resp = self.get_json("/zones", &[("name".to_string(), candidate.clone())])?;
        let zones = extract_array(&resp);
        if let Some(first) = zones.first() {
            if let Some(id) = first.get("id").and_then(Value::as_str) {
                return Ok(id.to_string());
            }
        }
        bail!("Could not resolve zone '{candidate}'. Verify the domain name or pass its 32-character zone ID.")
    }
}

fn is_hex_id(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn extract_array(v: &Value) -> &[Value] {
    if let Some(arr) = v.as_array() {
        arr
    } else if let Some(arr) = v.get("result").and_then(Value::as_array) {
        arr
    } else {
        &[]
    }
}

fn retry_delay(resp: &Response, attempt: usize) -> Duration {
    if let Some(ra) = resp
        .headers()
        .get("retry-after")
        .and_then(|v| v.to_str().ok())
    {
        if let Ok(secs) = ra.trim().parse::<u64>() {
            return Duration::from_secs(secs.min(60));
        }
    }
    Duration::from_millis((1000u64 * (1u64 << attempt)).min(60_000))
}

fn parse_response(resp: Response) -> Result<ApiResponse> {
    let status = resp.status();
    let content_type = resp
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_lowercase();

    if status.as_u16() == 204 {
        return Ok(ApiResponse::Empty);
    }

    if !status.is_success() {
        let body_text = resp.text().unwrap_or_default();
        if let Ok(json_err) = serde_json::from_str::<Value>(&body_text) {
            let msg = extract_cf_error_message(&json_err)
                .unwrap_or_else(|| format!("Cloudflare API error (HTTP {})", status.as_u16()));
            bail!("{msg}\nStatus code: {}\n{}", status.as_u16(), serde_json::to_string_pretty(&json_err).unwrap_or(body_text));
        }
        bail!("Cloudflare API error (HTTP {}): {body_text}", status.as_u16());
    }

    let is_json = content_type.contains("json") || content_type.is_empty();
    let is_text = content_type.starts_with("text/") && !content_type.contains("json");

    if is_text {
        return Ok(ApiResponse::Text(resp.text()?));
    }
    if !is_json {
        return Ok(ApiResponse::Binary(resp.bytes()?.to_vec()));
    }

    let text = resp.text()?;
    if text.trim().is_empty() {
        return Ok(ApiResponse::Empty);
    }
    let val: Value = match serde_json::from_str(&text) {
        Ok(v) => v,
        Err(_) => return Ok(ApiResponse::Text(text)),
    };

    Ok(ApiResponse::Json(unwrap_cf_envelope(val)?))
}

pub fn unwrap_cf_envelope(val: Value) -> Result<Value> {
    let Some(obj) = val.as_object() else {
        return Ok(val);
    };
    if let Some(Value::Bool(false)) = obj.get("success") {
        let msg = extract_cf_error_message(&val)
            .unwrap_or_else(|| "Cloudflare API request failed".to_string());
        bail!("{msg}");
    }
    if let Some(result) = obj.get("result") {
        if result.is_array() {
            return Ok(json!({
                "result": result,
                "result_info": obj.get("result_info").cloned().unwrap_or(Value::Null),
            }));
        }
        return Ok(result.clone());
    }
    Ok(val)
}

fn extract_cf_error_message(val: &Value) -> Option<String> {
    let errors = val.get("errors")?.as_array()?;
    let msgs: Vec<String> = errors
        .iter()
        .filter_map(|e| {
            if let Some(s) = e.as_str() {
                Some(s.to_string())
            } else {
                let code = e.get("code").and_then(Value::as_i64);
                let msg = e.get("message").and_then(Value::as_str)?;
                match code {
                    Some(c) => Some(format!("[{c}] {msg}")),
                    None => Some(msg.to_string()),
                }
            }
        })
        .collect();
    if msgs.is_empty() {
        None
    } else {
        Some(msgs.join("; "))
    }
}
