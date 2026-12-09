use crate::output;
use crate::parser::ParsedArgs;
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::time::Duration;
use url::Url;

const DOCS_SEARCH_URL: &str = "https://ai-search.developers.cloudflare.com/api/ai-search/search";
const DOCS_ORIGIN: &str = "https://developers.cloudflare.com";

pub fn handle(sub: &[String], parsed: &ParsedArgs) -> Result<()> {
    let quiet = output::is_quiet(parsed.global.quiet);
    if sub.is_empty() || (sub[0] != "search") {
        println!(
            "cf docs search <query>\n\nSearch live Cloudflare documentation, guides, tutorials, and examples.\nNo Cloudflare login is required."
        );
        return Ok(());
    }
    if parsed.global.help {
        println!(
            "cf docs search <query>\n\nSearch live Cloudflare documentation, guides, tutorials, and examples.\nExample: cf docs search \"schedule a worker\""
        );
        return Ok(());
    }

    let query = sub[1..].join(" ").trim().to_string();
    if query.is_empty() {
        bail!("query must not be empty. Usage: cf docs search <query>");
    }

    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()?;

    let resp = client
        .post(DOCS_SEARCH_URL)
        .header("Accept", "application/json")
        .header("User-Agent", format!("cf-rs/{}", env!("CARGO_PKG_VERSION")))
        .json(&json!({
            "messages": [{ "role": "user", "content": query }],
            "stream": false,
            "ai_search_options": {
                "retrieval": {
                    "metadata_only": true,
                    "max_num_results": 5
                }
            }
        }))
        .send()
        .context("Unable to reach Cloudflare docs search. Check your connection and try again.")?;

    if !resp.status().is_success() {
        bail!("Cloudflare docs search failed (HTTP {}).", resp.status().as_u16());
    }

    let body: Value = resp
        .json()
        .context("Cloudflare docs search returned an invalid JSON response.")?;
    if body.get("success").and_then(Value::as_bool) != Some(true) {
        let err = body
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("Unknown error");
        bail!("Cloudflare docs search failed: {err}");
    }

    let chunks = body
        .get("result")
        .and_then(|r| r.get("chunks"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let base = Url::parse(&format!("{DOCS_ORIGIN}/"))?;
    let mut results = Vec::new();
    for chunk in chunks.into_iter().take(5) {
        let Some(item) = chunk.get("item") else {
            continue;
        };
        let Some(key) = item.get("key").and_then(Value::as_str) else {
            continue;
        };
        let Ok(resolved) = base.join(key) else {
            continue;
        };
        if resolved.origin().ascii_serialization() != DOCS_ORIGIN {
            continue;
        }
        let meta = item.get("metadata");
        let title = meta
            .and_then(|m| m.get("title"))
            .and_then(Value::as_str)
            .unwrap_or("Untitled");
        let description = meta
            .and_then(|m| m.get("description"))
            .and_then(Value::as_str)
            .unwrap_or("");
        results.push(json!({
            "title": title,
            "description": description,
            "url": resolved.as_str(),
        }));
    }

    output::print_json(&results, quiet);
    Ok(())
}
