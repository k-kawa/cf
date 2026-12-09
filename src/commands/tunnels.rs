use crate::commands::access::run_cloudflared;
use crate::output;
use crate::parser::ParsedArgs;
use anyhow::{bail, Result};
use serde_json::json;

pub fn handle(sub: &[String], parsed: &ParsedArgs) -> Result<()> {
    let quiet = output::is_quiet(parsed.global.quiet);
    let dry_run = parsed.get_bool("dry-run");
    if sub.is_empty() || parsed.global.help {
        println!(
            "cf tunnels <command> [options]

Manage and run Cloudflare Tunnels (via cloudflared)

Commands
  cf tunnels login                Authenticate cloudflared with your Cloudflare account
  cf tunnels run [tunnel]         Run a named or token-authenticated tunnel
  cf tunnels quick-start <url>    Expose a local URL with a temporary TryCloudflare tunnel
  cf tunnels ready                Check whether a running cloudflared tunnel is ready
  cf tunnels diag                 Collect diagnostic bundle from a running cloudflared instance
  cf tunnels tail [tunnel-id]     Stream live tunnel logs"
        );
        return Ok(());
    }

    let mut cf_args: Vec<String> = Vec::new();
    match sub[0].as_str() {
        "login" => {
            cf_args.extend(["tunnel".into(), "login".into()]);
        }
        "quick-start" => {
            let url = sub
                .get(1)
                .ok_or_else(|| anyhow::anyhow!("Usage: cf tunnels quick-start <url>"))?;
            cf_args.extend(["tunnel".into(), "--url".into(), url.clone()]);
            if let Some(ll) = parsed.get_str("log-level") {
                cf_args.extend(["--loglevel".into(), ll.to_string()]);
            }
        }
        "run" => {
            cf_args.extend(["tunnel".into(), "run".into()]);
            if let Some(tok) = parsed.get_str("token") {
                cf_args.extend(["--token".into(), tok.to_string()]);
            }
            if let Some(ll) = parsed.get_str("log-level") {
                cf_args.extend(["--loglevel".into(), ll.to_string()]);
            }
            if let Some(name) = sub.get(1) {
                cf_args.push(name.clone());
            }
        }
        "ready" => {
            cf_args.extend(["tunnel".into(), "ready".into()]);
            if let Some(m) = parsed.get_str("metrics") {
                cf_args.extend(["--metrics".into(), m.to_string()]);
            }
        }
        "diag" => {
            cf_args.extend(["tunnel".into(), "diag".into()]);
            for flag in ["metrics", "diag-container-id", "diag-pod-id"] {
                if let Some(v) = parsed.get_str(flag) {
                    cf_args.extend([format!("--{flag}"), v.to_string()]);
                }
            }
            for bflag in [
                "no-diag-logs",
                "no-diag-metrics",
                "no-diag-network",
                "no-diag-runtime",
                "no-diag-system",
            ] {
                if parsed.get_bool(bflag) {
                    cf_args.push(format!("--{bflag}"));
                }
            }
        }
        "tail" => {
            cf_args.extend(["tail".into()]);
            if let Some(id) = sub.get(1) {
                cf_args.push(id.clone());
            }
            for flag in ["connector-id", "event", "level", "sample"] {
                if let Some(v) = parsed.get_str(flag) {
                    cf_args.extend([format!("--{flag}"), v.to_string()]);
                }
            }
        }
        other => bail!("Unknown tunnels subcommand '{other}'. Run `cf tunnels --help`."),
    }

    if dry_run {
        output::print_json(
            &json!({
                "command": format!("cf tunnels {}", sub[0]),
                "binary": "cloudflared",
                "args": cf_args,
            }),
            quiet,
        );
        return Ok(());
    }

    run_cloudflared(&cf_args)
}
