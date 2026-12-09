use crate::api::CloudflareClient;
use crate::auth;
use crate::output;
use crate::parser::ParsedArgs;
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::process::Command;

/// Handle hand-written `cf containers` subcommands (`build`, `push`, `ssh`, `images list|delete`).
/// Returns `Ok(true)` if handled, `Ok(false)` to fall through to generated API commands.
pub fn try_handle(sub: &[String], parsed: &ParsedArgs) -> Result<bool> {
    let quiet = output::is_quiet(parsed.global.quiet);
    let dry_run = parsed.get_bool("dry-run");
    let Some(first) = sub.first().map(String::as_str) else {
        return Ok(false);
    };

    let docker_bin = parsed.get_str("path-to-docker").unwrap_or("docker");

    match first {
        "build" => {
            if parsed.global.help {
                println!(
                    "cf containers build <path> -t <tag> [--push] [--path-to-docker <bin>] [--dry-run]\n\nBuild a container image for Cloudflare Containers (linux/amd64)."
                );
                return Ok(true);
            }
            let context_path = sub
                .get(1)
                .map(String::as_str)
                .unwrap_or(".");
            let tag = parsed
                .get_str("tag")
                .or_else(|| parsed.get_str("t"))
                .ok_or_else(|| anyhow::anyhow!("--tag (-t) is required for `cf containers build`"))?;
            let push = parsed.get_bool("push");

            let args = vec![
                "build".to_string(),
                "--platform".to_string(),
                "linux/amd64".to_string(),
                "-t".to_string(),
                tag.to_string(),
                context_path.to_string(),
            ];

            if dry_run {
                output::print_json(
                    &json!({
                        "command": "cf containers build",
                        "binary": docker_bin,
                        "args": args,
                        "push": push,
                    }),
                    quiet,
                );
                return Ok(true);
            }

            run_docker(docker_bin, &args)?;
            if push {
                push_image(docker_bin, tag, parsed, quiet)?;
            }
            output::print_success(&format!("Built container image '{tag}'."), quiet);
            Ok(true)
        }
        "push" => {
            if parsed.global.help {
                println!(
                    "cf containers push --tag <tag> [--path-to-docker <bin>] [--dry-run]\n\nPush a container image to the Cloudflare Container Registry."
                );
                return Ok(true);
            }
            let tag = parsed
                .get_str("tag")
                .or_else(|| parsed.get_str("t"))
                .or_else(|| sub.get(1).map(String::as_str))
                .ok_or_else(|| anyhow::anyhow!("--tag (-t) is required for `cf containers push`"))?;

            if dry_run {
                output::print_json(
                    &json!({
                        "command": "cf containers push",
                        "binary": docker_bin,
                        "tag": tag,
                    }),
                    quiet,
                );
                return Ok(true);
            }

            push_image(docker_bin, tag, parsed, quiet)?;
            Ok(true)
        }
        "images" => {
            let Some(action) = sub.get(1).map(String::as_str) else {
                return Ok(false);
            };
            if parsed.global.help && matches!(action, "list" | "delete") {
                println!("cf containers images {action} [options]\n\nManage Cloudflare Container Registry images.");
                return Ok(true);
            }
            match action {
                "list" => {
                    if dry_run {
                        output::print_json(
                            &json!({
                                "command": "cf containers images list",
                                "method": "GET",
                                "filter": parsed.get_str("filter"),
                            }),
                            quiet,
                        );
                        return Ok(true);
                    }
                    let resolved = auth::resolve_auth(parsed.global.profile.as_deref())?;
                    let client = CloudflareClient::new(resolved.token)?;
                    let account_id = client.resolve_account_id(parsed.global.account_id.as_deref())?;
                    let resp = client.get_json(
                        &format!("/accounts/{account_id}/containers/images"),
                        &[],
                    )?;
                    if let Some(filter) = parsed.get_str("filter") {
                        if let Some(arr) = resp.as_array() {
                            let filtered: Vec<Value> = arr
                                .iter()
                                .filter(|v| v.to_string().contains(filter))
                                .cloned()
                                .collect();
                            output::print_json(&filtered, quiet);
                            return Ok(true);
                        }
                    }
                    output::print_json_value(&resp, quiet, None);
                    Ok(true)
                }
                "delete" => {
                    let image = sub
                        .get(2)
                        .ok_or_else(|| anyhow::anyhow!("Usage: cf containers images delete <image> [--force]"))?;
                    if dry_run {
                        output::print_json(
                            &json!({
                                "command": "cf containers images delete",
                                "method": "DELETE",
                                "image": image,
                            }),
                            quiet,
                        );
                        return Ok(true);
                    }
                    let resolved = auth::resolve_auth(parsed.global.profile.as_deref())?;
                    let client = CloudflareClient::new(resolved.token)?;
                    let account_id = client.resolve_account_id(parsed.global.account_id.as_deref())?;
                    let api_path = format!("/accounts/{account_id}/containers/images/{image}");
                    client.request("DELETE", &api_path, &[], None)?;
                    output::print_success(&format!("Deleted container image '{image}'."), quiet);
                    Ok(true)
                }
                _ => Ok(false),
            }
        }
        "ssh" => {
            if parsed.global.help {
                println!(
                    "cf containers ssh <id> [ssh-command...] [--stdio] [--dry-run]\n\nOpen an SSH session to a running Cloudflare Container instance."
                );
                return Ok(true);
            }
            let id = sub
                .get(1)
                .ok_or_else(|| anyhow::anyhow!("Usage: cf containers ssh <id> [command...]"))?;
            let extra = &sub[2..];
            if dry_run {
                output::print_json(
                    &json!({
                        "command": "cf containers ssh",
                        "instanceId": id,
                        "stdio": parsed.get_bool("stdio"),
                        "sshCommand": extra,
                    }),
                    quiet,
                );
                return Ok(true);
            }
            let resolved = auth::resolve_auth(parsed.global.profile.as_deref())?;
            let client = CloudflareClient::new(resolved.token)?;
            let account_id = client.resolve_account_id(parsed.global.account_id.as_deref())?;
            let info = client.get_json(
                &format!("/accounts/{account_id}/containers/instances/{id}/ssh"),
                &[],
            )?;
            output::print_json_value(&info, quiet, None);
            Ok(true)
        }
        _ => Ok(false),
    }
}

fn push_image(docker_bin: &str, tag: &str, parsed: &ParsedArgs, quiet: bool) -> Result<()> {
    let resolved = auth::resolve_auth(parsed.global.profile.as_deref())?;
    let client = CloudflareClient::new(resolved.token)?;
    let account_id = client.resolve_account_id(parsed.global.account_id.as_deref())?;
    let creds = client.request(
        "POST",
        &format!("/accounts/{account_id}/containers/registries/credentials"),
        &[],
        Some(&json!({ "permissions": ["push", "pull"] })),
    )?;
    if let crate::api::ApiResponse::Json(val) = creds {
        if let (Some(password), Some(registry)) = (
            val.get("password").and_then(Value::as_str),
            val.get("registry_domain").and_then(Value::as_str),
        ) {
            let mut login = Command::new(docker_bin)
                .args(["login", "--username", "v1", "--password-stdin", registry])
                .stdin(std::process::Stdio::piped())
                .spawn()
                .with_context(|| format!("Failed to launch `{docker_bin}`"))?;
            if let Some(mut stdin) = login.stdin.take() {
                use std::io::Write;
                let _ = stdin.write_all(password.as_bytes());
            }
            let status = login.wait()?;
            if !status.success() {
                bail!("Docker login to Cloudflare Container Registry failed");
            }
        }
    }
    run_docker(docker_bin, &["push".to_string(), tag.to_string()])?;
    output::print_success(&format!("Pushed container image '{tag}'."), quiet);
    Ok(())
}

fn run_docker(docker_bin: &str, args: &[String]) -> Result<()> {
    let status = Command::new(docker_bin)
        .args(args)
        .status()
        .with_context(|| format!("Failed to launch `{docker_bin}`. Ensure Docker is installed and running."))?;
    if !status.success() {
        bail!("{docker_bin} exited with status {}", status.code().unwrap_or(1));
    }
    Ok(())
}
