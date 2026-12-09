use crate::api::{ApiResponse, CloudflareClient};
use crate::auth;
use crate::local;
use crate::output;
use crate::parser::ParsedArgs;
use anyhow::{bail, Result};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

pub fn handle_migrations(sub: &[String], parsed: &ParsedArgs) -> Result<()> {
    let quiet = output::is_quiet(parsed.global.quiet);
    let dry_run = parsed.get_bool("dry-run");
    if sub.is_empty() || parsed.global.help {
        println!(
            "cf d1 migrations <command> [options]

Manage D1 database SQL migrations

Commands
  cf d1 migrations list <database> [--dir <dir>] [--table <name>] [--local]   List pending and applied migrations
  cf d1 migrations create <message> [--dir <dir>]                             Create a new SQL migration file
  cf d1 migrations apply <database> [--dir <dir>] [--table <name>] [--local]  Apply pending migrations"
        );
        return Ok(());
    }

    let migrations_dir = parsed
        .get_str("dir")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("migrations"));
    let table_name = parsed.get_str("table").unwrap_or("d1_migrations");
    let pattern = parsed.get_str("pattern");

    match sub[0].as_str() {
        "create" => {
            let Some(message) = sub.get(2).or_else(|| sub.get(1)) else {
                bail!("Usage: cf d1 migrations create <message> [--dir <dir>]");
            };
            let next_num = list_sql_files(&migrations_dir, pattern)?.len() + 1;
            let slug: String = message
                .to_lowercase()
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
                .collect();
            let filename = format!("{next_num:04}_{slug}.sql");
            let file_path = migrations_dir.join(&filename);
            if dry_run {
                output::print_json(
                    &json!({
                        "command": "cf d1 migrations create",
                        "file": file_path.display().to_string(),
                        "name": filename,
                    }),
                    quiet,
                );
                return Ok(());
            }
            fs::create_dir_all(&migrations_dir)?;
            fs::write(
                &file_path,
                format!("-- Migration number: {next_num:04} \t {message}\n"),
            )?;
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
            let files = list_sql_files(&migrations_dir, pattern)?;
            let applied: HashSet<String> = if let Some(db_id) = sub.get(1) {
                if !dry_run {
                    fetch_applied_migrations(db_id, table_name, parsed).unwrap_or_default()
                } else {
                    HashSet::new()
                }
            } else {
                HashSet::new()
            };

            let items: Vec<Value> = files
                .iter()
                .map(|p| {
                    let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                    json!({
                        "name": name,
                        "path": p.display().to_string(),
                        "applied": applied.contains(name),
                    })
                })
                .collect();
            output::print_json(&items, quiet);
            Ok(())
        }
        "apply" => {
            let Some(database_id) = sub.get(1) else {
                bail!("Usage: cf d1 migrations apply <database-id> [--dir <migrations-dir>] [--table <name>] [--local] [--dry-run]");
            };
            let files = list_sql_files(&migrations_dir, pattern)?;
            if dry_run {
                output::print_json(
                    &json!({
                        "command": "cf d1 migrations apply",
                        "database": database_id,
                        "table": table_name,
                        "local": parsed.global.local,
                        "migrations": files.iter().map(|p| p.display().to_string()).collect::<Vec<_>>(),
                    }),
                    quiet,
                );
                return Ok(());
            }

            ensure_migrations_table(database_id, table_name, parsed)?;
            let already_applied =
                fetch_applied_migrations(database_id, table_name, parsed).unwrap_or_default();

            let mut applied = Vec::new();
            for file in &files {
                let name = file
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .to_string();
                if already_applied.contains(&name) {
                    continue;
                }
                let sql = fs::read_to_string(file)?;
                run_d1_sql(database_id, &sql, parsed)?;
                let escaped = name.replace('\'', "''");
                run_d1_sql(
                    database_id,
                    &format!("INSERT INTO \"{table_name}\" (name) VALUES ('{escaped}');"),
                    parsed,
                )?;
                applied.push(name);
            }
            output::print_success(&format!("Applied {} migration(s).", applied.len()), quiet);
            output::print_json(
                &json!({
                    "database": database_id,
                    "table": table_name,
                    "local": parsed.global.local,
                    "applied": applied,
                }),
                quiet,
            );
            Ok(())
        }
        other => bail!("Unknown d1 migrations subcommand '{other}'. Use list, create, or apply."),
    }
}

fn ensure_migrations_table(database_id: &str, table: &str, parsed: &ParsedArgs) -> Result<()> {
    let sql = format!(
        "CREATE TABLE IF NOT EXISTS \"{table}\" (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT UNIQUE, applied_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP NOT NULL);"
    );
    run_d1_sql(database_id, &sql, parsed)?;
    Ok(())
}

fn fetch_applied_migrations(
    database_id: &str,
    table: &str,
    parsed: &ParsedArgs,
) -> Result<HashSet<String>> {
    let sql = format!("SELECT name FROM \"{table}\";");
    let resp = run_d1_sql(database_id, &sql, parsed)?;
    let mut set = HashSet::new();
    if let Some(arr) = resp.as_array() {
        for item in arr {
            if let Some(rows) = item.get("results").and_then(Value::as_array) {
                for row in rows {
                    if let Some(name) = row.get("name").and_then(Value::as_str) {
                        set.insert(name.to_string());
                    }
                }
            }
        }
    }
    Ok(set)
}

fn run_d1_sql(database_id: &str, sql: &str, parsed: &ParsedArgs) -> Result<Value> {
    if parsed.global.local {
        let root = local::state_dir(parsed.global.persist_to.as_deref());
        return local::execute_local_d1_sql(&root, database_id, sql);
    }
    let resolved = auth::resolve_auth(parsed.global.profile.as_deref())?;
    let client = CloudflareClient::new(resolved.token)?;
    let account_id = client.resolve_account_id(parsed.global.account_id.as_deref())?;
    let api_path = format!("/accounts/{account_id}/d1/database/{database_id}/query");
    match client.request("POST", &api_path, &[], Some(&json!({ "sql": sql })))? {
        ApiResponse::Json(v) => Ok(v),
        _ => Ok(Value::Null),
    }
}

fn list_sql_files(dir: &Path, pattern: Option<&str>) -> Result<Vec<PathBuf>> {
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let mut files: Vec<PathBuf> = fs::read_dir(dir)?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("sql"))
        .filter(|p| {
            if let Some(pat) = pattern {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .map(|n| n.contains(pat))
                    .unwrap_or(false)
            } else {
                true
            }
        })
        .collect();
    files.sort();
    Ok(files)
}
