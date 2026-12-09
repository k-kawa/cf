use crate::api::{ApiResponse, CloudflareClient};
use crate::auth;
use crate::output;
use crate::parser::{parse_json_arg, ParsedArgs};
use anyhow::{bail, Result};
use serde_json::{json, Value};

pub fn handle_registrations_create(sub: &[String], parsed: &ParsedArgs) -> Result<()> {
    let quiet = output::is_quiet(parsed.global.quiet);
    let dry_run = parsed.get_bool("dry-run");
    if parsed.global.help {
        println!(
            "cf registrar registrations create [domain-name] [--extension <tld>] [--contacts <json|@file>] [--body <json|@file>] [--force] [--dry-run]\n\nRegister a domain via Cloudflare Registrar."
        );
        return Ok(());
    }

    let domain = sub
        .first()
        .cloned()
        .or_else(|| parsed.get_str("domain-name").map(str::to_string));

    let body = if let Some(raw) = parsed.get_str("body") {
        parse_json_arg(raw, "body")?
    } else {
        let Some(ref d) = domain else {
            bail!("Usage: cf registrar registrations create <domain-name> [--body <json|@file>]");
        };
        let mut obj = serde_json::Map::new();
        obj.insert("name".into(), json!(d));
        if let Some(ext) = parsed.get_str("extension") {
            obj.insert("extension".into(), json!(ext));
        }
        if let Some(pref) = parsed.get_str("prefer") {
            obj.insert("prefer".into(), json!(pref));
        }
        if let Some(contacts) = parsed.get_str("contacts") {
            obj.insert("contacts".into(), parse_json_arg(contacts, "contacts")?);
        }
        Value::Object(obj)
    };

    if dry_run {
        let acct = parsed
            .global
            .account_id
            .clone()
            .or_else(|| std::env::var("CLOUDFLARE_ACCOUNT_ID").ok())
            .unwrap_or_else(|| "<account_id>".to_string());
        output::print_json(
            &json!({
                "command": "cf registrar registrations create",
                "method": "POST",
                "apiPath": format!("/accounts/{acct}/registrar/domains"),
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
    let api_path = format!("/accounts/{account_id}/registrar/domains");
    match client.request("POST", &api_path, &[], Some(&body))? {
        ApiResponse::Json(v) => output::print_json_value(&v, quiet, Some("Registered")),
        _ => output::print_success("Registered", quiet),
    }
    Ok(())
}
