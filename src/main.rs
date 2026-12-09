mod api;
mod auth;
mod commands;
mod config;
mod executor;
mod local;
mod output;
mod parser;
mod registry;
mod ts_strip;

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

    // 1. Built-in (hand-written) commands (all 51 official cf hand-written commands)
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
        assert_eq!(reg.hand_written.len(), 51, "expected all 51 hand-written commands");

        let schemas = registry::schemas();
        assert!(schemas.schemas.contains_key("dns records create"));
        assert!(schemas.schemas.contains_key("zones list"));
        assert!(schemas.schemas.contains_key("kv namespaces create"));
    }

    #[test]
    fn all_51_hand_written_commands_are_dispatched_by_builtin_handler() {
        let reg = registry::registry();
        for cmd in &reg.hand_written {
            let mut raw = cmd.full_path.clone();
            raw.push("--help".to_string());
            let parsed = parser::parse_args(&raw, &[]).unwrap();
            let handled = commands::try_handle_builtin(&parsed)
                .unwrap_or_else(|e| panic!("Built-in command '{}' failed on --help: {e}", cmd.command));
            assert!(
                handled,
                "Hand-written command '{}' was NOT handled by try_handle_builtin",
                cmd.command
            );
        }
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
    fn parse_args_handles_global_local_and_nested_flags() {
        let raw: Vec<String> = vec![
            "dns",
            "records",
            "list",
            "-z",
            "example.com",
            "--type",
            "A",
            "--dry-run",
            "--local",
            "--persist-to",
            "/tmp/cf-state",
            "--per-page=50",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        let parsed = parser::parse_args(&raw, &[]).unwrap();
        assert_eq!(parsed.positionals, vec!["dns", "records", "list"]);
        assert_eq!(parsed.global.zone.as_deref(), Some("example.com"));
        assert!(parsed.global.local);
        assert_eq!(parsed.global.persist_to.as_deref(), Some("/tmp/cf-state"));
        assert_eq!(parsed.get_str("type"), Some("A"));
        assert_eq!(parsed.get_str("per-page"), Some("50"));
        assert!(parsed.get_bool("dry-run"));

        let mut root = serde_json::Map::new();
        parser::insert_nested_json(&mut root, "settings.ssl.mode", serde_json::json!("strict"));
        assert_eq!(root["settings"]["ssl"]["mode"], serde_json::json!("strict"));
    }

    #[test]
    fn config_parses_ts_and_migrates_wrangler_toml() {
        let ts = r#"
import { defineConfig } from "cf/config";
// comment
export default defineConfig({
  name: "my-app",
  main: "./src/index.ts",
  compatibilityDate: "2026-12-09",
  vars: { ENV: "prod" },
});
"#;
        let val = config::parse_ts_config(ts).expect("TS config should parse");
        assert_eq!(val["name"], "my-app");
        assert_eq!(val["vars"]["ENV"], "prod");

        let mut cfg = config::ProjectConfig::default();
        cfg.name = Some("demo".into());
        cfg.vars.insert("API_URL".into(), serde_json::json!("https://example.com"));
        cfg.kv_namespaces.push(config::KvBinding {
            binding: "MY_KV".into(),
            id: Some("kv123".into()),
            preview_id: None,
        });
        let dts = commands::workers::generate_env_dts(&cfg);
        assert!(dts.contains("API_URL: string;"));
        assert!(dts.contains("MY_KV: KVNamespace;"));

        let ts_out = commands::migrate::render_cloudflare_config_ts(&cfg);
        assert!(ts_out.contains("defineConfig"));
        assert!(ts_out.contains("name: \"demo\""));

        let mut envs = std::collections::BTreeMap::new();
        envs.insert("production".to_string(), serde_json::json!({"name": "demo-prod"}));
        let env_ts = commands::migrate::render_cloudflare_config_ts_with_envs(&cfg, &envs);
        assert!(env_ts.contains("({ mode }) =>"));
        assert!(env_ts.contains("mode === \"production\""));

        assert_eq!(
            commands::migrate::rewrite_wrangler_script("wrangler deploy && wrangler types"),
            "cf deploy && cf workers types"
        );

        let dir = std::env::temp_dir().join("cf_rs_test_autoconfig");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("package.json"), r#"{"dependencies":{"hono":"^4.0.0"}}"#).unwrap();
        let fw = commands::init::detect_framework(&dir);
        assert_eq!(fw.name, "Hono");
        let _ = std::fs::remove_dir_all(&dir);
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

    #[test]
    fn ts_strip_removes_types_and_preserves_valid_esm() {
        let ts = r#"
import type { ExportedHandler } from "@cloudflare/workers-types";

export interface Env {
  MY_KV: KVNamespace;
}

type Greeting = string;

export default {
  async fetch(request: Request, env: Env): Promise<Response> {
    const msg: Greeting = "Hello" as const;
    return new Response(msg);
  },
};
"#;
        let js = ts_strip::strip_typescript(ts);
        assert!(!js.contains("import type"));
        assert!(!js.contains("interface Env"));
        assert!(!js.contains("type Greeting"));
        assert!(!js.contains(": Request"));
        assert!(!js.contains(": Promise<Response>"));
        assert!(!js.contains("as const"));
        assert!(js.contains("async fetch(request, env) {"));
        assert!(js.contains("const msg = \"Hello\";"));
        assert!(js.contains("return new Response(msg);"));
    }

    #[test]
    fn secrets_file_parser_handles_env_and_json() {
        let dir = std::env::temp_dir().join("cf_rs_test_secrets");
        let _ = std::fs::create_dir_all(&dir);

        let env_file = dir.join(".dev.vars");
        std::fs::write(&env_file, "# comment\nAPI_KEY=\"secret123\"\nexport DB_PASS=hunter2\n").unwrap();
        let pairs = commands::workers::parse_secrets_file(&env_file).unwrap();
        assert_eq!(
            pairs,
            vec![
                ("API_KEY".to_string(), "secret123".to_string()),
                ("DB_PASS".to_string(), "hunter2".to_string()),
            ]
        );

        let json_file = dir.join("secrets.json");
        std::fs::write(&json_file, r#"{"TOKEN":"abc","NUM":42}"#).unwrap();
        let jpairs = commands::workers::parse_secrets_file(&json_file).unwrap();
        assert_eq!(jpairs.len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn enum_validation_rejects_invalid_option_value() {
        let reg = registry::registry();
        let pos: Vec<String> = vec!["kv".into(), "namespaces".into(), "create".into()];
        let (cmd, _) = reg.resolve_generated(&pos).unwrap();
        let raw: Vec<String> = vec![
            "kv".into(),
            "namespaces".into(),
            "create".into(),
            "--title".into(),
            "my-kv".into(),
            "--jurisdiction".into(),
            "invalid-region".into(),
            "--dry-run".into(),
        ];
        let err = executor::execute_generated_command(cmd, &raw, 3).unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("Invalid value 'invalid-region'"), "unexpected error: {msg}");
        assert!(msg.contains("eu"), "expected choices in error: {msg}");
    }

    #[test]
    fn mock_cloudflare_api_resolves_account_zone_and_retries() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        if let Err(e) = std::net::TcpStream::connect(addr) {
            if e.kind() == std::io::ErrorKind::PermissionDenied {
                return;
            }
        }
        let _ = listener.accept();
        let retry_hits = Arc::new(AtomicUsize::new(0));
        let retry_hits_srv = Arc::clone(&retry_hits);

        let handle = std::thread::spawn(move || {
            for _ in 0..4 {
                let Ok((mut stream, _)) = listener.accept() else {
                    break;
                };
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let first_line = req.lines().next().unwrap_or("");
                assert!(
                    req.to_lowercase().contains("authorization: bearer test-token-123"),
                    "missing auth header in request: {req}"
                );

                let (status, body) = if first_line.starts_with("GET /accounts") {
                    (
                        "200 OK",
                        r#"{"success":true,"result":[{"id":"acct_999","name":"My Acct"}],"result_info":{"count":1}}"#,
                    )
                } else if first_line.starts_with("GET /zones?name=example.com") {
                    (
                        "200 OK",
                        r#"{"success":true,"result":[{"id":"0123456789abcdef0123456789abcdef","name":"example.com"}],"result_info":{"count":1}}"#,
                    )
                } else if first_line.starts_with("GET /retry-test") {
                    let c = retry_hits_srv.fetch_add(1, Ordering::SeqCst);
                    if c == 0 {
                        ("503 Service Unavailable", r#"{"success":false,"errors":[{"message":"try again"}]}"#)
                    } else {
                        ("200 OK", r#"{"success":true,"result":{"ok":true}}"#)
                    }
                } else {
                    ("404 Not Found", r#"{"success":false,"errors":[{"message":"not found"}]}"#)
                };

                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes());
            }
        });

        // SAFETY: test-only env mutation; no parallel tests rely on CLOUDFLARE_API_BASE_URL
        std::env::set_var("CLOUDFLARE_API_BASE_URL", format!("http://{addr}"));
        let client = api::CloudflareClient::new("test-token-123".to_string()).unwrap();

        assert_eq!(client.resolve_account_id(None).unwrap(), "acct_999");
        assert_eq!(
            client.resolve_zone_id(Some("example.com")).unwrap(),
            "0123456789abcdef0123456789abcdef"
        );
        let retried = client.get_json("/retry-test", &[]).unwrap();
        assert_eq!(retried["ok"], serde_json::json!(true));
        assert_eq!(retry_hits.load(Ordering::SeqCst), 2);

        std::env::remove_var("CLOUDFLARE_API_BASE_URL");
        let _ = handle.join();
    }
}
