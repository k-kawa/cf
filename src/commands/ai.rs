use crate::api::{ApiResponse, CloudflareClient, DEFAULT_API_BASE_URL};
use crate::auth;
use crate::output;
use crate::parser::{parse_json_arg, ParsedArgs};
use anyhow::{bail, Result};
use serde_json::{json, Map, Value};
use std::io::{self, Write};

pub fn handle_run(sub: &[String], parsed: &ParsedArgs) -> Result<()> {
    let quiet = output::is_quiet(parsed.global.quiet);
    if parsed.global.help || sub.is_empty() {
        println!(
            "cf ai run <model> [--prompt <text>] [--body <json|@file>] [--dry-run]

Run a Workers AI model on Cloudflare.

Example:
  cf ai run @cf/meta/llama-3.1-8b-instruct --prompt \"Hello, Cloudflare!\""
        );
        return Ok(());
    }

    let model = &sub[0];
    let body = if let Some(raw) = parsed.get_str("body") {
        parse_json_arg(raw, "body")?
    } else {
        let mut map = Map::new();
        for (k, vals) in &parsed.flags {
            if matches!(
                k.as_str(),
                "dry-run" | "force" | "quiet" | "help" | "account-id" | "profile" | "zone"
            ) {
                continue;
            }
            if let Some(last) = vals.last() {
                let val = serde_json::from_str::<Value>(last)
                    .unwrap_or_else(|_| Value::String(last.clone()));
                map.insert(k.replace('-', "_"), val);
            }
        }
        if map.is_empty() {
            bail!("Provide --prompt <text> or --body <json> for `cf ai run {model}`.");
        }
        Value::Object(map)
    };

    if parsed.get_bool("dry-run") {
        let acct = parsed
            .global
            .account_id
            .clone()
            .or_else(|| std::env::var("CLOUDFLARE_ACCOUNT_ID").ok())
            .unwrap_or_else(|| "<account_id>".to_string());
        let base = std::env::var("CLOUDFLARE_API_BASE_URL")
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| DEFAULT_API_BASE_URL.to_string());
        output::print_json(
            &json!({
                "command": "cf ai run",
                "method": "POST",
                "url": format!("{}/accounts/{acct}/ai/run/{model}", base.trim_end_matches('/')),
                "bodyKind": "json",
                "body": body,
            }),
            quiet,
        );
        return Ok(());
    }

    let resolved = auth::resolve_auth(parsed.global.profile.as_deref())?;
    let client = CloudflareClient::new(resolved.token)?;
    let account_id = client.resolve_account_id(parsed.global.account_id.as_deref())?;
    let api_path = format!("/accounts/{account_id}/ai/run/{model}");

    match client.request("POST", &api_path, &[], Some(&body))? {
        ApiResponse::Json(v) => output::print_json_value(&v, quiet, None),
        ApiResponse::Text(t) => {
            if !quiet {
                print!("{t}");
            }
        }
        ApiResponse::Binary(bytes) => {
            if !quiet {
                io::stdout().lock().write_all(&bytes)?;
            }
        }
        ApiResponse::Empty => {}
    }
    Ok(())
}
