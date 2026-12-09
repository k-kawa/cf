use crate::api::{ApiResponse, CloudflareClient};
use crate::auth;
use crate::config::{load_project_config, ProjectConfig};
use crate::output;
use crate::parser::ParsedArgs;
use crate::ts_strip;
use anyhow::{bail, Context, Result};
use reqwest::blocking::multipart::{Form, Part};
use serde_json::{json, Value};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};

const BUILD_OUTPUT_DIR: &str = ".cloudflare/output/v1";

pub fn handle_build(parsed: &ParsedArgs) -> Result<()> {
    let quiet = output::is_quiet(parsed.global.quiet);
    let dry_run = parsed.get_bool("dry-run");
    if parsed.global.help {
        println!(
            "cf build [--mode <mode>] [--dry-run]\n\nBuild a Cloudflare Worker project and emit standardized build output to .cloudflare/output/v1/."
        );
        return Ok(());
    }

    let cwd = std::env::current_dir()?;
    let cfg = load_project_config(&cwd, parsed.global.mode.as_deref())?
        .ok_or_else(|| anyhow::anyhow!("No cloudflare.config.ts or wrangler.toml found in {}", cwd.display()))?;

    let worker_name = cfg.name.clone().unwrap_or_else(|| "worker".to_string());
    let main_entry = cfg.main.clone().unwrap_or_else(|| "src/index.ts".to_string());
    let entry_path = cwd.join(&main_entry);

    if dry_run {
        output::print_json(
            &json!({
                "command": "cf build",
                "worker": worker_name,
                "entry": main_entry,
                "outputDir": BUILD_OUTPUT_DIR,
            }),
            quiet,
        );
        return Ok(());
    }

    if !entry_path.exists() {
        bail!("Worker entry point not found: {}", entry_path.display());
    }

    let out_dir = cwd.join(BUILD_OUTPUT_DIR);
    fs::create_dir_all(&out_dir)?;

    let out_entry_name = "index.mjs";
    let bundled_js = ts_strip::bundle_esm(&entry_path)?;
    fs::write(out_dir.join(out_entry_name), &bundled_js)?;

    let manifest = json!({
        "version": 1,
        "name": worker_name,
        "main": out_entry_name,
        "compatibility_date": cfg.compatibility_date,
        "compatibility_flags": cfg.compatibility_flags,
        "vars": cfg.vars,
        "kv_namespaces": cfg.kv_namespaces,
        "d1_databases": cfg.d1_databases,
        "r2_buckets": cfg.r2_buckets,
        "routes": cfg.routes,
        "triggers": cfg.triggers,
    });
    fs::write(
        out_dir.join("manifest.json"),
        serde_json::to_string_pretty(&manifest)?,
    )?;

    output::print_success(
        &format!("Built worker '{worker_name}' -> {BUILD_OUTPUT_DIR}/{out_entry_name}"),
        quiet,
    );
    output::print_json(&manifest, quiet);
    Ok(())
}

pub fn handle_deploy(parsed: &ParsedArgs) -> Result<()> {
    let quiet = output::is_quiet(parsed.global.quiet);
    let dry_run = parsed.get_bool("dry-run");
    if parsed.global.help {
        println!(
            "cf deploy [--prebuilt] [--worker <name>] [--tag <tag>] [--message <msg>] [--secrets-file <path>] [--dispatch-namespace <ns>] [--dry-run]\n\nBuild (unless --prebuilt) and deploy a Worker to Cloudflare."
        );
        return Ok(());
    }

    let cwd = std::env::current_dir()?;
    let prebuilt = parsed.get_bool("prebuilt");
    if !prebuilt && !dry_run {
        handle_build(parsed)?;
    }

    let (cfg, script_path) = resolve_build_artifact(&cwd, parsed, prebuilt)?;
    let worker_name = parsed
        .get_str("worker")
        .map(str::to_string)
        .or(cfg.name.clone())
        .unwrap_or_else(|| "worker".to_string());
    let dispatch_ns = parsed.get_str("dispatch-namespace");

    let metadata = build_worker_metadata(&cfg, parsed)?;

    if dry_run {
        let acct = parsed
            .global
            .account_id
            .clone()
            .or(cfg.account_id.clone())
            .or_else(|| std::env::var("CLOUDFLARE_ACCOUNT_ID").ok())
            .unwrap_or_else(|| "<account_id>".to_string());
        let api_path = match dispatch_ns {
            Some(ns) => format!("/accounts/{acct}/workers/dispatch/namespaces/{ns}/scripts/{worker_name}"),
            None => format!("/accounts/{acct}/workers/scripts/{worker_name}"),
        };
        output::print_json(
            &json!({
                "command": "cf deploy",
                "method": "PUT",
                "apiPath": api_path,
                "worker": worker_name,
                "prebuilt": prebuilt,
                "scriptPath": script_path.display().to_string(),
                "metadata": metadata,
            }),
            quiet,
        );
        return Ok(());
    }

    let script_bytes = fs::read(&script_path)
        .with_context(|| format!("Failed to read worker script {}", script_path.display()))?;
    let resolved = auth::resolve_auth(parsed.global.profile.as_deref())?;
    let client = CloudflareClient::new(resolved.token)?;
    let account_id = client.resolve_account_id(
        parsed
            .global
            .account_id
            .as_deref()
            .or(cfg.account_id.as_deref()),
    )?;

    let api_path = match dispatch_ns {
        Some(ns) => format!("/accounts/{account_id}/workers/dispatch/namespaces/{ns}/scripts/{worker_name}"),
        None => format!("/accounts/{account_id}/workers/scripts/{worker_name}"),
    };

    let form = Form::new()
        .part(
            "metadata",
            Part::text(serde_json::to_string(&metadata)?).mime_str("application/json")?,
        )
        .part(
            "index.mjs",
            Part::bytes(script_bytes)
                .file_name("index.mjs")
                .mime_str("application/javascript+module")?,
        );

    match client.request_multipart("PUT", &api_path, &[], form)? {
        ApiResponse::Json(v) => {
            output::print_success(&format!("Deployed worker '{worker_name}'."), quiet);
            output::print_json_value(&v, quiet, None);
        }
        _ => output::print_success(&format!("Deployed worker '{worker_name}'."), quiet),
    }

    // Also deploy cron schedules if configured
    if !cfg.triggers.crons.is_empty() {
        let crons: Vec<Value> = cfg
            .triggers
            .crons
            .iter()
            .map(|c| json!({ "cron": c }))
            .collect();
        let sched_path = format!("/accounts/{account_id}/workers/scripts/{worker_name}/schedules");
        let _ = client.request("PUT", &sched_path, &[], Some(&Value::Array(crons)));
    }

    Ok(())
}

pub fn handle_dev(parsed: &ParsedArgs) -> Result<()> {
    let quiet = output::is_quiet(parsed.global.quiet);
    let dry_run = parsed.get_bool("dry-run");
    if parsed.global.help {
        println!(
            "cf dev [--port <port>] [--dry-run]\n\nStart a local HTTP development server for your Cloudflare project."
        );
        return Ok(());
    }

    let cwd = std::env::current_dir()?;
    let cfg = load_project_config(&cwd, parsed.global.mode.as_deref())?.unwrap_or_default();
    let port: u16 = parsed
        .get_str("port")
        .and_then(|s| s.parse().ok())
        .unwrap_or(8787);
    let addr = format!("127.0.0.1:{port}");
    let worker_name = cfg.name.clone().unwrap_or_else(|| "worker".to_string());
    let static_dir = cfg
        .assets_dir
        .as_ref()
        .map(|d| cwd.join(d))
        .unwrap_or_else(|| cwd.clone());

    if dry_run {
        output::print_json(
            &json!({
                "command": "cf dev",
                "worker": worker_name,
                "url": format!("http://{addr}"),
                "staticDir": static_dir.display().to_string(),
            }),
            quiet,
        );
        return Ok(());
    }

    let listener = TcpListener::bind(&addr)
        .with_context(|| format!("Failed to bind local dev server on {addr}"))?;
    output::print_info(
        &format!("Local dev server for '{worker_name}' listening on http://{addr} (Ctrl+C to stop)"),
        quiet,
    );

    for stream in listener.incoming().flatten() {
        let mut reader = BufReader::new(&stream);
        let mut req_line = String::new();
        if reader.read_line(&mut req_line).is_err() {
            continue;
        }
        let req_path = req_line
            .split_whitespace()
            .nth(1)
            .unwrap_or("/")
            .split('?')
            .next()
            .unwrap_or("/");
        let rel = req_path.trim_start_matches('/');
        let file_path = if rel.is_empty() {
            static_dir.join("index.html")
        } else {
            static_dir.join(rel)
        };

        let mut writer = &stream;
        if file_path.is_file() {
            if let Ok(bytes) = fs::read(&file_path) {
                let ctype = guess_content_type(&file_path);
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    bytes.len()
                );
                let _ = writer.write_all(header.as_bytes());
                let _ = writer.write_all(&bytes);
                continue;
            }
        }
        let body = format!(
            "cf-rs local dev server running for worker '{worker_name}' (requested: {req_path})\n"
        );
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let _ = writer.write_all(resp.as_bytes());
    }
    Ok(())
}

/// Handle hand-written `cf workers` subcommands (`check`, `types`, `triggers deploy`, `versions create`).
/// Returns `Ok(false)` to fall through to generated `workers` API commands.
pub fn try_handle_workers_sub(sub: &[String], parsed: &ParsedArgs) -> Result<bool> {
    let quiet = output::is_quiet(parsed.global.quiet);
    let dry_run = parsed.get_bool("dry-run");
    let Some(first) = sub.first().map(String::as_str) else {
        return Ok(false);
    };

    match first {
        "check" => {
            if parsed.global.help {
                println!("cf workers check [--prebuilt] [--worker <name>] [--outfile <path>] [--dry-run]\n\nValidate Worker configuration and entry point.");
                return Ok(true);
            }
            let cwd = std::env::current_dir()?;
            let cfg = load_project_config(&cwd, parsed.global.mode.as_deref())?;
            let mut errors: Vec<String> = Vec::new();
            let mut warnings: Vec<String> = Vec::new();

            if let Some(ref c) = cfg {
                if c.name.is_none() {
                    errors.push("Missing `name` in project configuration.".into());
                }
                if c.compatibility_date.is_none() {
                    warnings.push("Missing `compatibility_date` in project configuration.".into());
                }
                if let Some(ref main_rel) = c.main {
                    if !cwd.join(main_rel).exists() {
                        errors.push(format!("Entry file '{main_rel}' does not exist."));
                    }
                }
            } else {
                errors.push("No cloudflare.config.ts or wrangler.toml found.".into());
            }

            let report = json!({
                "ok": errors.is_empty(),
                "config": cfg.as_ref().and_then(|c| c.source_file.as_ref()).map(|p| p.display().to_string()),
                "errors": errors,
                "warnings": warnings,
            });
            if let Some(outfile) = parsed.get_str("outfile") {
                if !dry_run {
                    fs::write(outfile, serde_json::to_string_pretty(&report)?)?;
                }
            }
            output::print_json(&report, quiet);
            if !errors.is_empty() && !dry_run {
                bail!("Worker check failed with {} error(s).", errors.len());
            }
            Ok(true)
        }
        "types" => {
            if parsed.global.help {
                println!("cf workers types [--include-runtime] [--dry-run]\n\nGenerate TypeScript Env types in .cloudflare/types/index.d.ts from your project configuration.");
                return Ok(true);
            }
            let cwd = std::env::current_dir()?;
            let cfg = load_project_config(&cwd, parsed.global.mode.as_deref())?.unwrap_or_default();
            let dts = generate_env_dts(&cfg);
            let out_path = cwd.join(".cloudflare/types/index.d.ts");

            if dry_run {
                output::print_json(
                    &json!({
                        "command": "cf workers types",
                        "output": out_path.display().to_string(),
                        "content": dts,
                    }),
                    quiet,
                );
                return Ok(true);
            }

            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(&out_path, &dts)?;
            output::print_success(&format!("Generated Worker types at {}", out_path.display()), quiet);
            output::print_json(
                &json!({
                    "output": out_path.display().to_string(),
                    "bindings": {
                        "vars": cfg.vars.len(),
                        "kv": cfg.kv_namespaces.len(),
                        "d1": cfg.d1_databases.len(),
                        "r2": cfg.r2_buckets.len(),
                    }
                }),
                quiet,
            );
            Ok(true)
        }
        "triggers" if sub.get(1).map(String::as_str) == Some("deploy") => {
            if parsed.global.help {
                println!("cf workers triggers deploy [--prebuilt] [--worker <name>] [--dry-run]\n\nApply configured routes and cron schedules for a Worker.");
                return Ok(true);
            }
            let cwd = std::env::current_dir()?;
            let cfg = load_project_config(&cwd, parsed.global.mode.as_deref())?.unwrap_or_default();
            let worker_name = parsed
                .get_str("worker")
                .map(str::to_string)
                .or(cfg.name.clone())
                .unwrap_or_else(|| "worker".to_string());

            if dry_run {
                output::print_json(
                    &json!({
                        "command": "cf workers triggers deploy",
                        "worker": worker_name,
                        "routes": cfg.routes,
                        "crons": cfg.triggers.crons,
                    }),
                    quiet,
                );
                return Ok(true);
            }

            let resolved = auth::resolve_auth(parsed.global.profile.as_deref())?;
            let client = CloudflareClient::new(resolved.token)?;
            let account_id = client.resolve_account_id(
                parsed
                    .global
                    .account_id
                    .as_deref()
                    .or(cfg.account_id.as_deref()),
            )?;

            let crons: Vec<Value> = cfg
                .triggers
                .crons
                .iter()
                .map(|c| json!({ "cron": c }))
                .collect();
            let sched_resp = client.request(
                "PUT",
                &format!("/accounts/{account_id}/workers/scripts/{worker_name}/schedules"),
                &[],
                Some(&Value::Array(crons)),
            )?;
            output::print_success(&format!("Deployed triggers for worker '{worker_name}'."), quiet);
            if let ApiResponse::Json(v) = sched_resp {
                output::print_json_value(&v, quiet, None);
            }
            Ok(true)
        }
        "versions" if sub.get(1).map(String::as_str) == Some("create") => {
            if parsed.global.help {
                println!("cf workers versions create [--prebuilt] [--worker <name>] [--tag <tag>] [--message <msg>] [--preview-alias <alias>] [--dry-run]\n\nUpload a new Worker version without deploying it.");
                return Ok(true);
            }
            let cwd = std::env::current_dir()?;
            let prebuilt = parsed.get_bool("prebuilt");
            if !prebuilt && !dry_run {
                handle_build(parsed)?;
            }
            let (cfg, script_path) = resolve_build_artifact(&cwd, parsed, prebuilt)?;
            let worker_name = parsed
                .get_str("worker")
                .map(str::to_string)
                .or(cfg.name.clone())
                .unwrap_or_else(|| "worker".to_string());
            let mut metadata = build_worker_metadata(&cfg, parsed)?;
            if let Some(alias) = parsed.get_str("preview-alias") {
                if let Some(obj) = metadata.as_object_mut() {
                    obj.insert("preview_alias".into(), json!(alias));
                }
            }

            if dry_run {
                let acct = parsed
                    .global
                    .account_id
                    .clone()
                    .or(cfg.account_id.clone())
                    .or_else(|| std::env::var("CLOUDFLARE_ACCOUNT_ID").ok())
                    .unwrap_or_else(|| "<account_id>".to_string());
                output::print_json(
                    &json!({
                        "command": "cf workers versions create",
                        "method": "POST",
                        "apiPath": format!("/accounts/{acct}/workers/scripts/{worker_name}/versions"),
                        "worker": worker_name,
                        "metadata": metadata,
                    }),
                    quiet,
                );
                return Ok(true);
            }

            let script_bytes = fs::read(&script_path)?;
            let resolved = auth::resolve_auth(parsed.global.profile.as_deref())?;
            let client = CloudflareClient::new(resolved.token)?;
            let account_id = client.resolve_account_id(
                parsed
                    .global
                    .account_id
                    .as_deref()
                    .or(cfg.account_id.as_deref()),
            )?;
            let form = Form::new()
                .part(
                    "metadata",
                    Part::text(serde_json::to_string(&metadata)?).mime_str("application/json")?,
                )
                .part(
                    "index.mjs",
                    Part::bytes(script_bytes)
                        .file_name("index.mjs")
                        .mime_str("application/javascript+module")?,
                );
            let resp = client.request_multipart(
                "POST",
                &format!("/accounts/{account_id}/workers/scripts/{worker_name}/versions"),
                &[],
                form,
            )?;
            if let ApiResponse::Json(v) = resp {
                output::print_json_value(&v, quiet, Some("Created version"));
            }
            Ok(true)
        }
        _ => Ok(false),
    }
}

fn resolve_build_artifact(
    cwd: &Path,
    parsed: &ParsedArgs,
    prebuilt: bool,
) -> Result<(ProjectConfig, PathBuf)> {
    let cfg = load_project_config(cwd, parsed.global.mode.as_deref())?.unwrap_or_default();
    let built_entry = cwd.join(BUILD_OUTPUT_DIR).join("index.mjs");
    if prebuilt || built_entry.exists() {
        return Ok((cfg, built_entry));
    }
    let main_rel = cfg.main.clone().unwrap_or_else(|| "src/index.ts".to_string());
    Ok((cfg, cwd.join(main_rel)))
}

fn build_worker_metadata(cfg: &ProjectConfig, parsed: &ParsedArgs) -> Result<Value> {
    let mut bindings: Vec<Value> = Vec::new();
    for (k, v) in &cfg.vars {
        bindings.push(json!({
            "type": "plain_text",
            "name": k,
            "text": v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string()),
        }));
    }
    for kv in &cfg.kv_namespaces {
        bindings.push(json!({
            "type": "kv_namespace",
            "name": kv.binding,
            "namespace_id": kv.id,
        }));
    }
    for d1 in &cfg.d1_databases {
        bindings.push(json!({
            "type": "d1",
            "name": d1.binding,
            "id": d1.database_id,
        }));
    }
    for r2 in &cfg.r2_buckets {
        bindings.push(json!({
            "type": "r2_bucket",
            "name": r2.binding,
            "bucket_name": r2.bucket_name,
        }));
    }
    if let Some(secrets_path) = parsed.get_str("secrets-file") {
        let secrets = parse_secrets_file(Path::new(secrets_path))?;
        for (k, v) in secrets {
            bindings.push(json!({
                "type": "secret_text",
                "name": k,
                "text": v,
            }));
        }
    }

    let mut annotations = serde_json::Map::new();
    if let Some(tag) = parsed.get_str("tag") {
        annotations.insert("workers/tag".into(), json!(tag));
    }
    if let Some(msg) = parsed.get_str("message") {
        annotations.insert("workers/message".into(), json!(msg));
    }

    let mut meta = serde_json::Map::new();
    meta.insert("main_module".into(), json!("index.mjs"));
    if let Some(ref d) = cfg.compatibility_date {
        meta.insert("compatibility_date".into(), json!(d));
    }
    if !cfg.compatibility_flags.is_empty() {
        meta.insert("compatibility_flags".into(), json!(cfg.compatibility_flags));
    }
    if !bindings.is_empty() {
        meta.insert("bindings".into(), Value::Array(bindings));
    }
    if !annotations.is_empty() {
        meta.insert("annotations".into(), Value::Object(annotations));
    }
    Ok(Value::Object(meta))
}

pub fn generate_env_dts(cfg: &ProjectConfig) -> String {
    let mut out = String::new();
    out.push_str("// Generated by cf workers types\n");
    out.push_str("interface Env {\n");
    for (k, v) in &cfg.vars {
        let ts_type = match v {
            Value::String(_) => "string",
            Value::Number(_) => "number",
            Value::Bool(_) => "boolean",
            _ => "unknown",
        };
        out.push_str(&format!("  {k}: {ts_type};\n"));
    }
    for kv in &cfg.kv_namespaces {
        out.push_str(&format!("  {}: KVNamespace;\n", kv.binding));
    }
    for d1 in &cfg.d1_databases {
        out.push_str(&format!("  {}: D1Database;\n", d1.binding));
    }
    for r2 in &cfg.r2_buckets {
        out.push_str(&format!("  {}: R2Bucket;\n", r2.binding));
    }
    out.push_str("}\n");
    out
}

/// Parse a `.dev.vars` / `.env` or `.json` secrets file into key/value pairs.
pub fn parse_secrets_file(path: &Path) -> Result<Vec<(String, String)>> {
    let content = fs::read_to_string(path)
        .with_context(|| format!("Failed to read secrets file {}", path.display()))?;
    let trimmed = content.trim();
    if trimmed.starts_with('{') {
        let map: serde_json::Map<String, Value> = serde_json::from_str(trimmed)
            .with_context(|| format!("Invalid JSON in secrets file {}", path.display()))?;
        return Ok(map
            .into_iter()
            .map(|(k, v)| {
                let s = v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string());
                (k, s)
            })
            .collect());
    }
    let mut out = Vec::new();
    for line in content.lines() {
        let l = line.trim();
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        let l = l.strip_prefix("export ").unwrap_or(l);
        if let Some((k, v)) = l.split_once('=') {
            let key = k.trim().to_string();
            let val = v
                .trim()
                .trim_matches('"')
                .trim_matches('\'')
                .to_string();
            if !key.is_empty() {
                out.push((key, val));
            }
        }
    }
    Ok(out)
}

fn guess_content_type(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "html" | "htm" => "text/html; charset=utf-8",
        "js" | "mjs" => "application/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "ico" => "image/x-icon",
        "wasm" => "application/wasm",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}
