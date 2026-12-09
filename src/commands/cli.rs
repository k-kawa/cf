use crate::auth::config_root;
use crate::output;
use crate::parser::ParsedArgs;
use crate::registry::registry;
use anyhow::{bail, Result};
use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;

pub fn handle(sub: &[String], parsed: &ParsedArgs) -> Result<()> {
    let quiet = output::is_quiet(parsed.global.quiet);
    if sub.is_empty() || (sub.len() == 1 && parsed.global.help && sub[0] != "search") {
        println!(
            "cf cli <command> [options]

Discover commands and configure the cf CLI

Commands
  cf cli search <query>                  Search available cf commands
  cf cli telemetry status|enable|disable Manage telemetry settings"
        );
        return Ok(());
    }

    match sub[0].as_str() {
        "search" => {
            if parsed.global.help {
                println!("cf cli search <query> [--limit <n>]\n\nSearch across all 3,000+ Cloudflare CLI commands.");
                return Ok(());
            }
            if parsed.get_bool("dry-run") {
                output::print_json(
                    &json!({
                        "command": "cf cli search",
                        "dryRun": true,
                        "executed": false,
                        "validated": "arguments only",
                    }),
                    quiet,
                );
                return Ok(());
            }
            let query = sub[1..].join(" ");
            if query.trim().is_empty() {
                bail!("Usage: cf cli search <query> [--limit <n>]");
            }
            let limit: usize = parsed
                .get_str("limit")
                .and_then(|s| s.parse().ok())
                .unwrap_or(20);
            let results = registry().search(&query, limit);
            output::print_json(&results, quiet);
            Ok(())
        }
        "telemetry" => {
            if parsed.global.help {
                println!("cf cli telemetry <status|enable|disable>\n\nManage cf CLI telemetry settings.");
                return Ok(());
            }
            let action = sub.get(1).map(String::as_str).unwrap_or("status");
            match action {
                "status" => {
                    let enabled = read_telemetry_enabled();
                    output::print_json(&json!({ "enabled": enabled }), quiet);
                    Ok(())
                }
                "enable" => {
                    write_telemetry_enabled(true)?;
                    output::print_success("Telemetry enabled.", quiet);
                    Ok(())
                }
                "disable" => {
                    write_telemetry_enabled(false)?;
                    output::print_success("Telemetry disabled.", quiet);
                    Ok(())
                }
                other => bail!("Unknown telemetry action '{other}'. Use status, enable, or disable."),
            }
        }
        other => bail!("Unknown cli subcommand '{other}'. Run `cf cli --help`."),
    }
}

fn telemetry_path() -> PathBuf {
    config_root().join("metrics.json")
}

fn read_telemetry_enabled() -> bool {
    let Ok(content) = fs::read_to_string(telemetry_path()) else {
        return false;
    };
    serde_json::from_str::<Value>(&content)
        .ok()
        .and_then(|v| v.get("permission")?.get("enabled")?.as_bool())
        .unwrap_or(false)
}

fn write_telemetry_enabled(enabled: bool) -> Result<()> {
    let path = telemetry_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let val = json!({
        "permission": {
            "enabled": enabled
        }
    });
    fs::write(path, serde_json::to_string_pretty(&val)?)?;
    Ok(())
}
