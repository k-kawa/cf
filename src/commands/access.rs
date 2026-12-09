use crate::output;
use crate::parser::ParsedArgs;
use anyhow::{bail, Context, Result};
use serde_json::json;
use std::process::Command;

pub fn handle(sub: &[String], parsed: &ParsedArgs) -> Result<()> {
    let quiet = output::is_quiet(parsed.global.quiet);
    let dry_run = parsed.get_bool("dry-run");
    if sub.is_empty() || parsed.global.help {
        println!(
            "cf access <command> [options]

Access protected applications and services (via cloudflared)

Commands
  cf access curl <url>          Run curl with Access JWT injected
  cf access login <url>         Authenticate to an Access-protected application
  cf access token <url>         Print the Access JWT for an application
  cf access tcp                 Proxy a TCP service through Cloudflare Access
  cf access ssh-config          Generate SSH config snippet for an Access hostname
  cf access ssh-gen             Generate short-lived SSH certificate for an Access hostname"
        );
        return Ok(());
    }

    let mut cf_args: Vec<String> = vec!["access".into()];
    match sub[0].as_str() {
        "curl" => {
            let url = sub
                .get(1)
                .ok_or_else(|| anyhow::anyhow!("Usage: cf access curl [--allow-request] <url> [-- <curl args...>]"))?;
            cf_args.push("curl".into());
            if parsed.get_bool("allow-request") {
                cf_args.push("--allow-request".into());
            }
            cf_args.push(url.clone());
            cf_args.extend(parsed.passthrough.iter().cloned());
        }
        "login" => {
            let url = sub
                .get(1)
                .ok_or_else(|| anyhow::anyhow!("Usage: cf access login <url>"))?;
            cf_args.push("login".into());
            cf_args.push(url.clone());
        }
        "token" => {
            let url = sub
                .get(1)
                .ok_or_else(|| anyhow::anyhow!("Usage: cf access token <url>"))?;
            cf_args.push("token".into());
            cf_args.push(format!("-app={url}"));
        }
        "ssh-config" => {
            cf_args.push("ssh-config".into());
            if let Some(h) = parsed.get_str("hostname") {
                cf_args.push("--hostname".into());
                cf_args.push(h.to_string());
            }
            if parsed.get_bool("short-lived-cert") {
                cf_args.push("--short-lived-cert".into());
            }
        }
        "ssh-gen" => {
            cf_args.push("ssh-gen".into());
            if let Some(h) = parsed.get_str("hostname") {
                cf_args.push("--hostname".into());
                cf_args.push(h.to_string());
            }
        }
        "tcp" => {
            cf_args.push("tcp".into());
            for flag in [
                "hostname",
                "destination",
                "url",
                "header",
                "service-token-id",
                "service-token-secret",
                "log-level",
            ] {
                if let Some(v) = parsed.get_str(flag) {
                    cf_args.push(format!("--{flag}"));
                    cf_args.push(v.to_string());
                }
            }
        }
        other => bail!("Unknown access subcommand '{other}'. Run `cf access --help`."),
    }

    if dry_run {
        output::print_json(
            &json!({
                "command": format!("cf access {}", sub[0]),
                "binary": "cloudflared",
                "args": cf_args,
            }),
            quiet,
        );
        return Ok(());
    }

    run_cloudflared(&cf_args)
}

pub fn run_cloudflared(args: &[String]) -> Result<()> {
    let status = Command::new("cloudflared")
        .args(args)
        .status()
        .context("Failed to launch `cloudflared`. Install it from https://developers.cloudflare.com/cloudflare-one/connections/connect-networks/downloads/")?;
    if !status.success() {
        bail!("cloudflared exited with status {}", status.code().unwrap_or(1));
    }
    Ok(())
}
