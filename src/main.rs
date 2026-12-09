mod api;
mod auth;
mod commands;
mod executor;
mod output;
mod parser;
mod registry;

use anyhow::Result;
use std::process::ExitCode;

fn main() -> ExitCode {
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    match run(&raw_args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            output::print_error(&format!("{err:#}"));
            ExitCode::FAILURE
        }
    }
}

fn run(raw_args: &[String]) -> Result<()> {
    let parsed = parser::parse_args(raw_args, &[])?;

    if parsed.global.version && parsed.positionals.is_empty() {
        println!("{}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }

    if parsed.positionals.is_empty() {
        print!("{}", registry::registry().format_group_help(&[]));
        return Ok(());
    }

    // 1. Built-in (hand-written) commands
    if commands::try_handle_builtin(&parsed)? {
        return Ok(());
    }

    // 2. Generated OpenAPI commands (3,035+ commands)
    let reg = registry::registry();
    if let Some((cmd, _remaining)) = reg.resolve_generated(&parsed.positionals) {
        let path_len = cmd.full_path.len();
        return executor::execute_generated_command(cmd, raw_args, path_len);
    }

    // 3. Command group help (e.g. `cf zones`, `cf dns records`, `cf kv`)
    let children = reg.children_of(&parsed.positionals);
    if !children.is_empty() {
        print!("{}", reg.format_group_help(&parsed.positionals));
        return Ok(());
    }

    // 4. Unknown command -> suggest similar commands
    let query = parsed.positionals.join(" ");
    let suggestions = reg.search(&query, 5);
    let mut msg = format!("Unknown command: `cf {query}`.");
    if !suggestions.is_empty() {
        msg.push_str("\n\nDid you mean:");
        for s in suggestions {
            msg.push_str(&format!("\n  {}  ({})", s.command, s.summary));
        }
    }
    msg.push_str("\n\nRun `cf --help` or `cf cli search <query>` to discover commands.");
    anyhow::bail!("{msg}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_loads_all_commands_and_schemas() {
        let reg = registry::registry();
        assert!(reg.generated.len() > 3000, "expected >3000 generated commands");
        assert!(reg.hand_written.len() >= 50, "expected >=50 hand-written commands");

        let schemas = registry::schemas();
        assert!(schemas.schemas.contains_key("dns records create"));
        assert!(schemas.schemas.contains_key("zones list"));
        assert!(schemas.schemas.contains_key("kv namespaces create"));
    }

    #[test]
    fn resolve_generated_command_with_positionals() {
        let reg = registry::registry();
        let pos: Vec<String> = vec![
            "zones".into(),
            "get".into(),
            "0123456789abcdef0123456789abcdef".into(),
        ];
        let (cmd, rem) = reg.resolve_generated(&pos).expect("zones get should resolve");
        assert_eq!(cmd.command, "cf zones get");
        assert_eq!(rem, vec!["0123456789abcdef0123456789abcdef"]);
    }

    #[test]
    fn search_finds_dns_commands() {
        let reg = registry::registry();
        let res = reg.search("dns records create", 5);
        assert!(!res.is_empty());
        assert_eq!(res[0].command, "cf dns records create");
    }

    #[test]
    fn parse_args_handles_global_and_command_flags() {
        let raw: Vec<String> = vec![
            "dns",
            "records",
            "list",
            "-z",
            "example.com",
            "--type",
            "A",
            "--dry-run",
            "--per-page=50",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        let parsed = parser::parse_args(&raw, &[]).unwrap();
        assert_eq!(parsed.positionals, vec!["dns", "records", "list"]);
        assert_eq!(parsed.global.zone.as_deref(), Some("example.com"));
        assert_eq!(parsed.get_str("type"), Some("A"));
        assert_eq!(parsed.get_str("per-page"), Some("50"));
        assert!(parsed.get_bool("dry-run"));
    }

    #[test]
    fn api_envelope_unwraps_single_and_array() {
        let single = serde_json::json!({"success": true, "result": {"id": "abc"}});
        assert_eq!(
            api::unwrap_cf_envelope(single).unwrap(),
            serde_json::json!({"id": "abc"})
        );

        let err = serde_json::json!({"success": false, "errors": [{"code": 1000, "message": "Invalid token"}]});
        assert!(api::unwrap_cf_envelope(err).is_err());
    }
}
