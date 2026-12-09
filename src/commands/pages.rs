use crate::api::{ApiResponse, CloudflareClient};
use crate::auth;
use crate::commands::workers;
use crate::config::load_project_config;
use crate::output;
use crate::parser::ParsedArgs;
use anyhow::{bail, Result};
use reqwest::blocking::multipart::{Form, Part};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::PathBuf;
use walkdir::WalkDir;

pub fn handle_pages_deploy(sub: &[String], parsed: &ParsedArgs) -> Result<()> {
    let quiet = output::is_quiet(parsed.global.quiet);
    let dry_run = parsed.get_bool("dry-run");
    if parsed.global.help {
        println!(
            "cf pages deploy [directory] [--project-name <name>] [--branch <branch>] [--commit-hash <sha>] [--commit-message <msg>] [--dry-run]\n\nDeploy a directory of static assets to Cloudflare Pages."
        );
        return Ok(());
    }

    let cwd = std::env::current_dir()?;
    let cfg = load_project_config(&cwd, parsed.global.mode.as_deref())?.unwrap_or_default();
    let dir = sub
        .first()
        .map(PathBuf::from)
        .or_else(|| cfg.assets_dir.as_ref().map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("dist"));
    let project_name = parsed
        .get_str("project-name")
        .map(str::to_string)
        .or(cfg.name.clone())
        .unwrap_or_else(|| "pages-project".to_string());
    let branch = parsed.get_str("branch").unwrap_or("main");

    let mut manifest = Map::new();
    let mut files: Vec<(String, String, Vec<u8>)> = Vec::new();
    if dir.exists() {
        for entry in WalkDir::new(&dir).into_iter().flatten() {
            if entry.file_type().is_file() {
                let rel = entry
                    .path()
                    .strip_prefix(&dir)
                    .unwrap_or(entry.path())
                    .to_string_lossy()
                    .replace('\\', "/");
                let web_path = format!("/{rel}");
                let bytes = fs::read(entry.path())?;
                let hash = format!("{:x}", Sha256::digest(&bytes));
                let short_hash = hash[..32].to_string();
                manifest.insert(web_path.clone(), Value::String(short_hash.clone()));
                files.push((web_path, short_hash, bytes));
            }
        }
    } else if !dry_run {
        bail!("Pages deploy directory not found: {}", dir.display());
    }

    if dry_run {
        output::print_json(
            &json!({
                "command": "cf pages deploy",
                "projectName": project_name,
                "branch": branch,
                "directory": dir.display().to_string(),
                "fileCount": files.len(),
                "manifest": Value::Object(manifest),
            }),
            quiet,
        );
        return Ok(());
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

    let mut form = Form::new()
        .text("branch", branch.to_string())
        .text("manifest", serde_json::to_string(&Value::Object(manifest))?);
    if let Some(hash) = parsed.get_str("commit-hash") {
        form = form.text("commit_hash", hash.to_string());
    }
    if let Some(msg) = parsed.get_str("commit-message") {
        form = form.text("commit_message", msg.to_string());
    }
    for (_path, hash, bytes) in files {
        form = form.part(hash.clone(), Part::bytes(bytes).file_name(hash));
    }

    let api_path = format!("/accounts/{account_id}/pages/projects/{project_name}/deployments");
    match client.request_multipart("POST", &api_path, &[], form)? {
        ApiResponse::Json(v) => {
            output::print_success(&format!("Deployed Pages project '{project_name}'."), quiet);
            output::print_json_value(&v, quiet, None);
        }
        _ => output::print_success(&format!("Deployed Pages project '{project_name}'."), quiet),
    }
    Ok(())
}

pub fn handle_previews_deploy(sub: &[String], parsed: &ParsedArgs) -> Result<()> {
    let quiet = output::is_quiet(parsed.global.quiet);
    let dry_run = parsed.get_bool("dry-run");
    if parsed.global.help {
        println!(
            "cf previews deploy [preview-name] [--prebuilt] [--worker <name>] [--dry-run]\n\nUpload a Worker preview version with an optional preview alias."
        );
        return Ok(());
    }

    let preview_name = sub.first().cloned().unwrap_or_else(|| "preview".to_string());
    let mut forwarded = parsed.clone();
    forwarded
        .flags
        .entry("preview-alias".to_string())
        .or_default()
        .push(preview_name.clone());

    if dry_run {
        output::print_json(
            &json!({
                "command": "cf previews deploy",
                "previewName": preview_name,
                "prebuilt": parsed.get_bool("prebuilt"),
                "worker": parsed.get_str("worker"),
            }),
            quiet,
        );
        return Ok(());
    }

    let version_sub = vec!["versions".to_string(), "create".to_string()];
    workers::try_handle_workers_sub(&version_sub, &forwarded)?;
    Ok(())
}
