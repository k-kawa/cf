use crate::api::CloudflareClient;
use crate::auth;
use crate::output;
use crate::parser::ParsedArgs;
use anyhow::{bail, Result};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

pub fn handle_migrations(sub: &[String], parsed: &ParsedArgs) -> Result<()> {
    let quiet = output::is_quiet(parsed.global.quiet);
    if sub.is_empty() || (sub.len() == 1 && parsed.global.help) {
        println!(
            "cf d1 migrations <command> [options]

Manage D1 database SQL migrations

Commands
  cf d1 migrations list <database>                List local and unapplied migrations
  cf d1 migrations create <database> <message>    Create a new SQL migration file
  cf d1 migrations apply <database>               Apply pending migrations to a remote D1 database"
        );
        return Ok(());
    }

    let migrations_dir = parsed
        .get_str("dir")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("migrations"));

    match sub[0].as_str() {
        "create" => {
            let Some(message) = sub.get(2).or_else(|| sub.get(1)) else {
                bail!("Usage: cf d1 migrations create <database> <message>");
            };
            fs::create_dir_all(&migrations_dir)?;
            let next_num = list_sql_files(&migrations_dir)?.len() + 1;
            let slug: String = message
                .to_lowercase()
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
                .collect();
            let filename = format!("{next_num:04}_{slug}.sql");
            let file_path = migrations_dir.join(&filename);
            fs::write(&file_path, format!("-- Migration number: {next_num:04} \t {message}\n"))?;
            output::print_success(&format!("Created migration {}", file_path.display()), quiet);
            output::print_json(
                &json!({
                    "file": file_path.display().to_string(),
                    "name": filename,
                }),
                quiet,
            );
            Ok(())
        }
        "list" => {
            let files = list_sql_files(&migrations_dir)?;
            let items: Vec<Value> = files
                .iter()
                .map(|p| {
                    json!({
                        "name": p.file_name().and_then(|n| n.to_str()).unwrap_or(""),
                        "path": p.display().to_string(),
                    })
                })
                .collect();
            output::print_json(&items, quiet);
            Ok(())
        }
        "apply" => {
            let Some(database_id) = sub.get(1) else {
                bail!("Usage: cf d1 migrations apply <database-id> [--dir <migrations-dir>] [--dry-run]");
            };
            let files = list_sql_files(&migrations_dir)?;
            if parsed.get_bool("dry-run") {
                output::print_json(
                    &json!({
                        "command": "cf d1 migrations apply",
                        "database": database_id,
                        "migrations": files.iter().map(|p| p.display().to_string()).collect::<Vec<_>>(),
                    }),
                    quiet,
                );
                return Ok(());
            }

            let resolved = auth::resolve_auth(parsed.global.profile.as_deref())?;
            let client = CloudflareClient::new(resolved.token)?;
            let account_id = client.resolve_account_id(parsed.global.account_id.as_deref())?;

            let mut applied = Vec::new();
            for file in &files {
                let sql = fs::read_to_string(file)?;
                let api_path = format!("/accounts/{account_id}/d1/database/{database_id}/query");
                client.request("POST", &api_path, &[], Some(&json!({ "sql": sql })))?;
                applied.push(file.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string());
            }
            output::print_success(&format!("Applied {} migration(s).", applied.len()), quiet);
            output::print_json(&json!({ "database": database_id, "applied": applied }), quiet);
            Ok(())
        }
        other => bail!("Unknown d1 migrations subcommand '{other}'. Use list, create, or apply."),
    }
}

fn list_sql_files(dir: &Path) -> Result<Vec<PathBuf>> {
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let mut files: Vec<PathBuf> = fs::read_dir(dir)?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("sql"))
        .collect();
    files.sort();
    Ok(files)
}
