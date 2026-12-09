use crate::output;
use crate::parser::ParsedArgs;
use anyhow::Result;
use serde_json::json;
use std::process::Command;

pub fn handle(parsed: &ParsedArgs) -> Result<()> {
    let quiet = output::is_quiet(parsed.global.quiet);
    if parsed.global.help {
        println!(
            "cf tools\n\nShow companion binaries and runtime tools detected in the current environment."
        );
        return Ok(());
    }

    let tools = ["cloudflared", "docker", "sqlite3", "git", "curl"];
    let mut statuses = Vec::new();
    for tool in tools {
        let version = probe_version(tool);
        statuses.push(json!({
            "name": tool,
            "available": version.is_some(),
            "version": version,
        }));
    }

    output::print_json(
        &json!({
            "cli": {
                "name": "cf",
                "implementation": "rust",
                "version": env!("CARGO_PKG_VERSION"),
                "nodeDependency": false,
            },
            "tools": statuses,
        }),
        quiet,
    );
    Ok(())
}

fn probe_version(bin: &str) -> Option<String> {
    let out = Command::new(bin).arg("--version").output().ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout);
    let line = s.lines().next().unwrap_or("").trim();
    if line.is_empty() {
        let e = String::from_utf8_lossy(&out.stderr);
        Some(e.lines().next().unwrap_or("").trim().to_string())
    } else {
        Some(line.to_string())
    }
}
