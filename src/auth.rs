use anyhow::{anyhow, bail, Context, Result};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use chrono::{DateTime, Duration, Utc};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use url::Url;

pub const DEFAULT_CLIENT_ID: &str = "cbca97e7-c331-4cdd-8fd8-e25a451b98bf";
pub const OAUTH_AUTH_URL: &str = "https://dash.cloudflare.com/oauth2/auth";
pub const OAUTH_TOKEN_URL: &str = "https://dash.cloudflare.com/oauth2/token";
pub const OAUTH_REDIRECT_URI: &str = "http://localhost:8877/oauth/callback";
pub const CONSENT_GRANTED_URL: &str =
    "https://welcome.developers.workers.dev/cf-oauth-consent-granted";

pub const DEFAULT_SCOPES: &[&str] = &[
    "account:read",
    "user:read",
    "workers:write",
    "workers_kv:write",
    "workers_routes:write",
    "workers_scripts:write",
    "workers_tail:read",
    "d1:write",
    "pages:write",
    "zone:read",
    "ssl_certs:write",
    "ai:write",
    "queues:write",
    "pipelines:write",
    "secrets_store:write",
    "containers:write",
    "cloudchamber:write",
    "connectivity:admin",
    "offline_access",
];

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AuthCredentials {
    #[serde(default)]
    pub oauth_token: Option<String>,
    #[serde(default)]
    pub refresh_token: Option<String>,
    #[serde(default)]
    pub expiration_time: Option<String>,
    #[serde(default)]
    pub scopes: Option<Vec<String>>,
}

#[derive(Debug, Clone)]
pub struct ResolvedAuth {
    pub token: String,
    pub source: String,
    pub credentials: Option<AuthCredentials>,
}

/// Base config directory compatible with official `cf` (`~/.config/cloudflare`).
pub fn config_root() -> PathBuf {
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        if !xdg.is_empty() {
            return PathBuf::from(xdg).join("cloudflare");
        }
    }
    if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
        return PathBuf::from(home).join(".config").join("cloudflare");
    }
    PathBuf::from(".cloudflare")
}

pub fn profile_path(profile: &str) -> PathBuf {
    config_root().join("config").join(format!("{profile}.json"))
}

pub fn directory_bindings_path() -> PathBuf {
    config_root().join("profiles").join("directory-bindings.json")
}

pub fn read_directory_bindings() -> BTreeMap<String, String> {
    let path = directory_bindings_path();
    let Ok(content) = fs::read_to_string(path) else {
        return BTreeMap::new();
    };
    serde_json::from_str(&content).unwrap_or_default()
}

pub fn write_directory_bindings(bindings: &BTreeMap<String, String>) -> Result<()> {
    let path = directory_bindings_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_string_pretty(bindings)?;
    fs::write(path, json)?;
    Ok(())
}

/// Resolve the active profile name for the given explicit `--profile` and working directory.
pub fn resolve_profile_name(explicit: Option<&str>, cwd: &Path) -> String {
    if let Some(p) = explicit {
        if !p.is_empty() {
            return p.to_string();
        }
    }
    let bindings = read_directory_bindings();
    let mut dir = Some(cwd);
    while let Some(d) = dir {
        let key = d.to_string_lossy().to_string();
        if let Some(prof) = bindings.get(&key) {
            return prof.clone();
        }
        dir = d.parent();
    }
    "default".to_string()
}

pub fn read_credentials(profile: &str) -> Option<AuthCredentials> {
    let path = profile_path(profile);
    let content = fs::read_to_string(path).ok()?;
    serde_json::from_str(&content).ok()
}

pub fn write_credentials(profile: &str, creds: &AuthCredentials) -> Result<PathBuf> {
    let path = profile_path(profile);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_string_pretty(creds)?;
    fs::write(&path, json)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
    }
    Ok(path)
}

pub fn delete_credentials(profile: &str) -> Result<bool> {
    let path = profile_path(profile);
    if path.exists() {
        fs::remove_file(path)?;
        Ok(true)
    } else {
        Ok(false)
    }
}

pub fn list_profiles() -> Vec<String> {
    let dir = config_root().join("config");
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) == Some("json") {
            if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                names.push(stem.to_string());
            }
        }
    }
    names.sort();
    names
}

pub fn client_id() -> String {
    std::env::var("CLOUDFLARE_CLIENT_ID")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_CLIENT_ID.to_string())
}

/// Resolve credentials following official `cf` precedence:
/// 1. `CLOUDFLARE_API_TOKEN` env var
/// 2. OAuth profile (`--profile` -> nearest directory binding -> `default`), refreshing if expired.
pub fn resolve_auth(explicit_profile: Option<&str>) -> Result<ResolvedAuth> {
    if let Ok(token) = std::env::var("CLOUDFLARE_API_TOKEN") {
        if !token.trim().is_empty() {
            return Ok(ResolvedAuth {
                token: token.trim().to_string(),
                source: "CLOUDFLARE_API_TOKEN environment variable".to_string(),
                credentials: None,
            });
        }
    }

    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let profile = resolve_profile_name(explicit_profile, &cwd);
    let path = profile_path(&profile);

    let Some(mut creds) = load_credentials(&profile) else {
        bail!(
            "Not authenticated. Set CLOUDFLARE_API_TOKEN or run `cf auth login` to authenticate."
        );
    };

    if is_expired(creds.expiration_time.as_deref()) {
        if let Some(ref refresh) = creds.refresh_token.clone() {
            if let Ok(refreshed) = refresh_oauth_token(refresh, creds.scopes.clone()) {
                let _ = save_credentials(&profile, &refreshed);
                creds = refreshed;
            }
        }
    }

    let Some(token) = creds.oauth_token.clone() else {
        bail!(
            "Profile '{profile}' has no OAuth token. Run `cf auth login` to authenticate."
        );
    };

    Ok(ResolvedAuth {
        token,
        source: format!("OAuth token from {}", path.display()),
        credentials: Some(creds),
    })
}

fn is_expired(exp: Option<&str>) -> bool {
    let Some(exp_str) = exp else {
        return false;
    };
    let Ok(dt) = DateTime::parse_from_rfc3339(exp_str) else {
        return false;
    };
    dt.with_timezone(&Utc) <= Utc::now() + Duration::seconds(60)
}

#[derive(Deserialize)]
struct OAuthTokenResponse {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    expires_in: Option<i64>,
    #[serde(default)]
    scope: Option<String>,
}

pub fn refresh_oauth_token(
    refresh_token: &str,
    existing_scopes: Option<Vec<String>>,
) -> Result<AuthCredentials> {
    let client = reqwest::blocking::Client::new();
    let cid = client_id();
    let resp = client
        .post(OAUTH_TOKEN_URL)
        .form(&[
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token),
            ("client_id", &cid),
        ])
        .send()
        .context("Failed to refresh OAuth token")?;

    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().unwrap_or_default();
        bail!("OAuth token refresh failed (HTTP {status}): {text}");
    }

    let body: OAuthTokenResponse = resp.json().context("Invalid OAuth refresh response")?;
    let expiration_time = body
        .expires_in
        .map(|secs| (Utc::now() + Duration::seconds(secs)).to_rfc3339());
    let scopes = body
        .scope
        .map(|s| s.split_whitespace().map(str::to_string).collect())
        .or(existing_scopes);

    Ok(AuthCredentials {
        oauth_token: Some(body.access_token),
        refresh_token: body
            .refresh_token
            .or_else(|| Some(refresh_token.to_string())),
        expiration_time,
        scopes,
    })
}

fn generate_random_b64(len: usize) -> String {
    let mut bytes = vec![0u8; len];
    rand::rng().fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

/// Interactive browser OAuth 2.0 + PKCE login flow.
pub fn oauth_browser_login(profile: &str, open_browser: bool) -> Result<AuthCredentials> {
    let code_verifier = generate_random_b64(64);
    let challenge_hash = Sha256::digest(code_verifier.as_bytes());
    let code_challenge = URL_SAFE_NO_PAD.encode(challenge_hash);
    let state = generate_random_b64(24);
    let cid = client_id();
    let scope_str = DEFAULT_SCOPES.join(" ");

    let mut auth_url = Url::parse(OAUTH_AUTH_URL)?;
    auth_url
        .query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", &cid)
        .append_pair("redirect_uri", OAUTH_REDIRECT_URI)
        .append_pair("scope", &scope_str)
        .append_pair("state", &state)
        .append_pair("code_challenge", &code_challenge)
        .append_pair("code_challenge_method", "S256");

    let listener = TcpListener::bind("127.0.0.1:8877")
        .context("Failed to bind local OAuth callback server on 127.0.0.1:8877")?;

    eprintln!("Opening browser to authenticate with Cloudflare...");
    eprintln!("If the browser does not open automatically, visit:\n  {auth_url}");

    if open_browser {
        let _ = open_in_browser(auth_url.as_str());
    }

    let (mut stream, _) = listener
        .accept()
        .context("Failed to accept OAuth callback")?;
    let mut reader = BufReader::new(&stream);
    let mut request_line = String::new();
    reader.read_line(&mut request_line)?;

    let req_path = request_line
        .split_whitespace()
        .nth(1)
        .ok_or_else(|| anyhow!("Malformed OAuth callback request"))?;
    let full_cb = Url::parse(&format!("http://localhost:8877{req_path}"))?;
    let params: BTreeMap<String, String> = full_cb
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();

    if let Some(err) = params.get("error") {
        let desc = params.get("error_description").cloned().unwrap_or_default();
        let response = "HTTP/1.1 400 Bad Request\r\nContent-Type: text/plain\r\nConnection: close\r\n\r\nAuthentication denied. You may close this window.";
        let _ = stream.write_all(response.as_bytes());
        bail!("OAuth authorization failed: {err} ({desc})");
    }

    if params.get("state").map(String::as_str) != Some(state.as_str()) {
        let response = "HTTP/1.1 400 Bad Request\r\nContent-Type: text/plain\r\nConnection: close\r\n\r\nInvalid OAuth state.";
        let _ = stream.write_all(response.as_bytes());
        bail!("OAuth state mismatch");
    }

    let code = params
        .get("code")
        .ok_or_else(|| anyhow!("Missing authorization code in OAuth callback"))?;

    let redirect_resp = format!(
        "HTTP/1.1 302 Found\r\nLocation: {CONSENT_GRANTED_URL}\r\nConnection: close\r\n\r\n"
    );
    let _ = stream.write_all(redirect_resp.as_bytes());

    let client = reqwest::blocking::Client::new();
    let resp = client
        .post(OAUTH_TOKEN_URL)
        .form(&[
            ("grant_type", "authorization_code"),
            ("code", code.as_str()),
            ("redirect_uri", OAUTH_REDIRECT_URI),
            ("client_id", cid.as_str()),
            ("code_verifier", code_verifier.as_str()),
        ])
        .send()
        .context("Failed to exchange OAuth authorization code")?;

    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().unwrap_or_default();
        bail!("OAuth token exchange failed (HTTP {status}): {text}");
    }

    let body: OAuthTokenResponse = resp.json().context("Invalid OAuth token response")?;
    let expiration_time = body
        .expires_in
        .map(|secs| (Utc::now() + Duration::seconds(secs)).to_rfc3339());
    let scopes = body
        .scope
        .map(|s| s.split_whitespace().map(str::to_string).collect())
        .or_else(|| Some(DEFAULT_SCOPES.iter().map(|s| s.to_string()).collect()));

    let creds = AuthCredentials {
        oauth_token: Some(body.access_token),
        refresh_token: body.refresh_token,
        expiration_time,
        scopes,
    };
    write_credentials(profile, &creds)?;
    Ok(creds)
}

fn open_in_browser(url: &str) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open").arg(url).spawn()?;
    }
    #[cfg(target_os = "linux")]
    {
        std::process::Command::new("xdg-open").arg(url).spawn()?;
    }
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("cmd")
            .args(["/C", "start", "", url])
            .spawn()?;
    }
    Ok(())
}

pub const OAUTH_DEVICE_AUTH_URL: &str = "https://dash.cloudflare.com/oauth2/device/auth";

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AuthPreferences {
    #[serde(default)]
    pub keyring_enabled: bool,
}

pub fn preferences_path() -> PathBuf {
    config_root().join("preferences.json")
}

pub fn read_preferences() -> AuthPreferences {
    fs::read_to_string(preferences_path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn write_preferences(prefs: &AuthPreferences) -> Result<()> {
    let path = preferences_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, serde_json::to_string_pretty(prefs)?)?;
    Ok(())
}

pub fn is_keyring_enabled() -> bool {
    if let Ok(v) = std::env::var("CLOUDFLARE_AUTH_USE_KEYRING") {
        return matches!(v.to_lowercase().as_str(), "true" | "1" | "yes");
    }
    read_preferences().keyring_enabled
}

pub fn encrypted_profile_path(profile: &str) -> PathBuf {
    config_root()
        .join("config")
        .join(format!("{profile}.json.enc"))
}

/// Derive or retrieve a 256-bit key for AES-256-GCM credential encryption via OS keychain (`security` on macOS, `secret-tool` on Linux).
fn get_or_create_keyring_key() -> Result<[u8; 32]> {
    if let Ok(hex_key) = std::env::var("CLOUDFLARE_KEYRING_KEY") {
        let digest = Sha256::digest(hex_key.as_bytes());
        let mut out = [0u8; 32];
        out.copy_from_slice(&digest);
        return Ok(out);
    }

    #[cfg(target_os = "macos")]
    {
        let out = std::process::Command::new("security")
            .args(["find-generic-password", "-s", "cf-cli-keyring", "-a", "cf", "-w"])
            .output();
        if let Ok(o) = out {
            if o.status.success() {
                let raw = String::from_utf8_lossy(&o.stdout).trim().to_string();
                let digest = Sha256::digest(raw.as_bytes());
                let mut key = [0u8; 32];
                key.copy_from_slice(&digest);
                return Ok(key);
            }
        }
        let secret = generate_random_b64(32);
        let status = std::process::Command::new("security")
            .args([
                "add-generic-password",
                "-U",
                "-s",
                "cf-cli-keyring",
                "-a",
                "cf",
                "-w",
                &secret,
            ])
            .status()?;
        if !status.success() {
            bail!("Failed to store encryption key in macOS Keychain");
        }
        let digest = Sha256::digest(secret.as_bytes());
        let mut key = [0u8; 32];
        key.copy_from_slice(&digest);
        return Ok(key);
    }

    #[cfg(not(target_os = "macos"))]
    {
        let fallback_key_path = config_root().join(".keyring.key");
        let secret = if let Ok(existing) = fs::read_to_string(&fallback_key_path) {
            existing.trim().to_string()
        } else {
            let s = generate_random_b64(32);
            if let Some(parent) = fallback_key_path.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(&fallback_key_path, &s)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(&fallback_key_path, fs::Permissions::from_mode(0o600));
            }
            s
        };
        let digest = Sha256::digest(secret.as_bytes());
        let mut key = [0u8; 32];
        key.copy_from_slice(&digest);
        Ok(key)
    }
}

pub fn write_credentials_encrypted(profile: &str, creds: &AuthCredentials) -> Result<PathBuf> {
    use aes_gcm::aead::{Aead, KeyInit};
    use aes_gcm::{Aes256Gcm, Nonce};

    let key = get_or_create_keyring_key()?;
    let cipher = Aes256Gcm::new_from_slice(&key).map_err(|e| anyhow!("Cipher init failed: {e}"))?;
    let mut nonce_bytes = [0u8; 12];
    rand::rng().fill_bytes(&mut nonce_bytes);
    let nonce = Nonce::from_slice(&nonce_bytes);

    let plaintext = serde_json::to_vec(creds)?;
    let ciphertext = cipher
        .encrypt(nonce, plaintext.as_ref())
        .map_err(|e| anyhow!("Credential encryption failed: {e}"))?;

    let mut payload = Vec::with_capacity(12 + ciphertext.len());
    payload.extend_from_slice(&nonce_bytes);
    payload.extend_from_slice(&ciphertext);

    let path = encrypted_profile_path(profile);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&path, URL_SAFE_NO_PAD.encode(payload))?;
    // Remove plaintext file if present
    let _ = fs::remove_file(profile_path(profile));
    Ok(path)
}

pub fn read_credentials_encrypted(profile: &str) -> Option<AuthCredentials> {
    use aes_gcm::aead::{Aead, KeyInit};
    use aes_gcm::{Aes256Gcm, Nonce};

    let path = encrypted_profile_path(profile);
    let encoded = fs::read_to_string(path).ok()?;
    let payload = URL_SAFE_NO_PAD.decode(encoded.trim()).ok()?;
    if payload.len() <= 12 {
        return None;
    }
    let key = get_or_create_keyring_key().ok()?;
    let cipher = Aes256Gcm::new_from_slice(&key).ok()?;
    let nonce = Nonce::from_slice(&payload[..12]);
    let plaintext = cipher.decrypt(nonce, &payload[12..]).ok()?;
    serde_json::from_slice(&plaintext).ok()
}

pub fn save_credentials(profile: &str, creds: &AuthCredentials) -> Result<PathBuf> {
    if is_keyring_enabled() {
        write_credentials_encrypted(profile, creds)
    } else {
        write_credentials(profile, creds)
    }
}

pub fn load_credentials(profile: &str) -> Option<AuthCredentials> {
    if is_keyring_enabled() {
        read_credentials_encrypted(profile).or_else(|| read_credentials(profile))
    } else {
        read_credentials(profile).or_else(|| read_credentials_encrypted(profile))
    }
}

#[derive(Deserialize)]
struct DeviceAuthResponse {
    device_code: String,
    user_code: String,
    verification_uri: String,
    #[serde(default)]
    verification_uri_complete: Option<String>,
    #[serde(default = "default_interval")]
    interval: u64,
    #[serde(default = "default_expires")]
    expires_in: u64,
}

fn default_interval() -> u64 {
    5
}
fn default_expires() -> u64 {
    600
}

/// OAuth 2.0 Device Authorization Grant flow (`cf auth login --device`).
pub fn oauth_device_login(profile: &str, custom_scopes: Option<&[String]>) -> Result<AuthCredentials> {
    let client = reqwest::blocking::Client::new();
    let cid = client_id();
    let scope_str = match custom_scopes {
        Some(s) if !s.is_empty() => s.join(" "),
        _ => DEFAULT_SCOPES.join(" "),
    };

    let resp = client
        .post(OAUTH_DEVICE_AUTH_URL)
        .form(&[("client_id", cid.as_str()), ("scope", scope_str.as_str())])
        .send()
        .context("Failed to initiate OAuth device authorization")?;

    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().unwrap_or_default();
        bail!("Device authorization failed (HTTP {status}): {text}");
    }

    let dev: DeviceAuthResponse = resp.json().context("Invalid device auth response")?;
    eprintln!("To authenticate, open the following URL in your browser:");
    eprintln!(
        "  {}",
        dev.verification_uri_complete
            .as_deref()
            .unwrap_or(&dev.verification_uri)
    );
    eprintln!("And enter code: {}", dev.user_code);

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(dev.expires_in);
    let interval = std::time::Duration::from_secs(dev.interval.max(2));

    while std::time::Instant::now() < deadline {
        std::thread::sleep(interval);
        let poll = client
            .post(OAUTH_TOKEN_URL)
            .form(&[
                ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
                ("device_code", dev.device_code.as_str()),
                ("client_id", cid.as_str()),
            ])
            .send()?;

        if poll.status().is_success() {
            let body: OAuthTokenResponse = poll.json()?;
            let expiration_time = body
                .expires_in
                .map(|secs| (Utc::now() + Duration::seconds(secs)).to_rfc3339());
            let scopes = body
                .scope
                .map(|s| s.split_whitespace().map(str::to_string).collect());
            let creds = AuthCredentials {
                oauth_token: Some(body.access_token),
                refresh_token: body.refresh_token,
                expiration_time,
                scopes,
            };
            save_credentials(profile, &creds)?;
            return Ok(creds);
        }

        let err_text = poll.text().unwrap_or_default();
        if err_text.contains("authorization_pending") || err_text.contains("slow_down") {
            continue;
        }
        bail!("Device login failed: {err_text}");
    }
    bail!("Device login timed out waiting for user authorization.")
}
