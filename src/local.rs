use crate::auth::config_root;
use crate::output;
use crate::parser::ParsedArgs;
use crate::registry::CommandMeta;
use anyhow::{bail, Context, Result};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};

pub fn state_dir(persist_to: Option<&str>) -> PathBuf {
    if let Some(dir) = persist_to {
        if !dir.is_empty() {
            return PathBuf::from(dir);
        }
    }
    config_root().join("state")
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct KvRecord {
    value: String,
    #[serde(default)]
    expiration: Option<i64>,
    #[serde(default)]
    metadata: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct R2Meta {
    key: String,
    size: u64,
    etag: String,
    uploaded: String,
    #[serde(default)]
    http_metadata: Option<Value>,
}

/// Execute a supported generated API command locally against persisted state (`--local`).
/// Returns an error for commands without a local simulation equivalent (never falls through to production).
pub fn execute_local_command(
    cmd: &CommandMeta,
    parsed: &ParsedArgs,
    positionals: &[String],
    body: Option<&Value>,
) -> Result<()> {
    let quiet = output::is_quiet(parsed.global.quiet);
    let root = state_dir(parsed.global.persist_to.as_deref());
    let path_str = cmd.full_path.join(" ");

    match path_str.as_str() {
        // --- KV ---
        "kv namespaces list" => {
            let kv_root = root.join("kv");
            let mut list = Vec::new();
            if let Ok(entries) = fs::read_dir(&kv_root) {
                for e in entries.flatten() {
                    if e.path().is_dir() {
                        let id = e.file_name().to_string_lossy().to_string();
                        list.push(json!({ "id": id, "title": id }));
                    }
                }
            }
            output::print_json(&list, quiet);
            Ok(())
        }
        "kv namespaces create" => {
            let title = parsed
                .get_str("title")
                .or_else(|| body.and_then(|b| b.get("title")).and_then(Value::as_str))
                .ok_or_else(|| anyhow::anyhow!("--title is required"))?;
            let id = format!("local-kv-{}", slug(title));
            fs::create_dir_all(root.join("kv").join(&id))?;
            output::print_json(&json!({ "id": id, "title": title }), quiet);
            Ok(())
        }
        "kv keys list" | "kv namespaces keys list" => {
            let ns = positionals
                .first()
                .map(String::as_str)
                .or_else(|| parsed.get_str("namespace-id"))
                .ok_or_else(|| anyhow::anyhow!("namespace-id is required"))?;
            let ns_dir = root.join("kv").join(ns);
            let prefix = parsed.get_str("prefix").unwrap_or("");
            let mut keys = Vec::new();
            if let Ok(entries) = fs::read_dir(&ns_dir) {
                for e in entries.flatten() {
                    let p = e.path();
                    if p.extension().and_then(|x| x.to_str()) == Some("json") {
                        if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                            let decoded = percent_decode(stem);
                            if decoded.starts_with(prefix) {
                                let rec: Option<KvRecord> =
                                    fs::read_to_string(&p).ok().and_then(|s| serde_json::from_str(&s).ok());
                                keys.push(json!({
                                    "name": decoded,
                                    "expiration": rec.as_ref().and_then(|r| r.expiration),
                                    "metadata": rec.as_ref().and_then(|r| r.metadata.clone()),
                                }));
                            }
                        }
                    }
                }
            }
            output::print_json(&keys, quiet);
            Ok(())
        }
        "kv values get" | "kv keys get" | "kv namespaces values get" => {
            let (ns, key) = two_args(positionals, parsed, "namespace-id", "key-name")?;
            let file = kv_key_path(&root, &ns, &key);
            let raw = fs::read_to_string(&file)
                .with_context(|| format!("Local KV key '{key}' not found in namespace '{ns}'"))?;
            let rec: KvRecord = serde_json::from_str(&raw)?;
            if let Some(exp) = rec.expiration {
                if exp <= Utc::now().timestamp() {
                    let _ = fs::remove_file(&file);
                    bail!("Local KV key '{key}' in namespace '{ns}' has expired");
                }
            }
            if !quiet {
                print!("{}", rec.value);
            }
            Ok(())
        }
        "kv values update" | "kv keys update" | "kv namespaces values update" => {
            let (ns, key) = two_args(positionals, parsed, "namespace-id", "key-name")?;
            let value = parsed
                .get_str("value")
                .map(str::to_string)
                .or_else(|| body.map(|b| b.as_str().map(str::to_string).unwrap_or_else(|| b.to_string())))
                .unwrap_or_default();
            let metadata = parsed
                .get_str("metadata")
                .and_then(|s| serde_json::from_str::<Value>(s).ok());
            let file = kv_key_path(&root, &ns, &key);
            if let Some(p) = file.parent() {
                fs::create_dir_all(p)?;
            }
            let rec = KvRecord {
                value,
                expiration: parsed.get_str("expiration").and_then(|s| s.parse().ok()),
                metadata,
            };
            fs::write(&file, serde_json::to_string_pretty(&rec)?)?;
            output::print_success("Updated", quiet);
            Ok(())
        }
        "kv values delete" | "kv keys delete" | "kv namespaces values delete" => {
            let (ns, key) = two_args(positionals, parsed, "namespace-id", "key-name")?;
            let file = kv_key_path(&root, &ns, &key);
            if file.exists() {
                fs::remove_file(&file)?;
            }
            output::print_success("Deleted", quiet);
            Ok(())
        }
        "kv bulk get" | "kv namespaces bulk get" => {
            let ns = positionals
                .first()
                .map(String::as_str)
                .or_else(|| parsed.get_str("namespace-id"))
                .ok_or_else(|| anyhow::anyhow!("namespace-id is required"))?;
            let keys_arr = body
                .and_then(|b| b.get("keys"))
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let mut map = serde_json::Map::new();
            for k in keys_arr {
                if let Some(ks) = k.as_str() {
                    let file = kv_key_path(&root, ns, ks);
                    let val = fs::read_to_string(&file)
                        .ok()
                        .and_then(|s| serde_json::from_str::<KvRecord>(&s).ok())
                        .map(|r| Value::String(r.value))
                        .unwrap_or(Value::Null);
                    map.insert(ks.to_string(), val);
                }
            }
            output::print_json(&json!({ "values": map }), quiet);
            Ok(())
        }

        // --- R2 ---
        "r2 buckets list" => {
            let r2_root = root.join("r2");
            let mut buckets = Vec::new();
            if let Ok(entries) = fs::read_dir(&r2_root) {
                for e in entries.flatten() {
                    if e.path().is_dir() {
                        buckets.push(json!({
                            "name": e.file_name().to_string_lossy().to_string(),
                        }));
                    }
                }
            }
            output::print_json(&json!({ "buckets": buckets }), quiet);
            Ok(())
        }
        "r2 objects list" => {
            let bucket = positionals
                .first()
                .map(String::as_str)
                .or_else(|| parsed.get_str("bucket-name"))
                .ok_or_else(|| anyhow::anyhow!("bucket-name is required"))?;
            let bdir = root.join("r2").join(bucket).join("meta");
            let prefix = parsed.get_str("prefix").unwrap_or("");
            let mut objects = Vec::new();
            if let Ok(entries) = fs::read_dir(&bdir) {
                for e in entries.flatten() {
                    if let Ok(s) = fs::read_to_string(e.path()) {
                        if let Ok(meta) = serde_json::from_str::<R2Meta>(&s) {
                            if meta.key.starts_with(prefix) {
                                objects.push(meta);
                            }
                        }
                    }
                }
            }
            output::print_json(&objects, quiet);
            Ok(())
        }
        "r2 objects get" => {
            let (bucket, key) = two_args(positionals, parsed, "bucket-name", "object-key")?;
            let data_path = r2_data_path(&root, &bucket, &key);
            let bytes = fs::read(&data_path)
                .with_context(|| format!("Local R2 object '{key}' not found in bucket '{bucket}'"))?;
            if !quiet {
                use std::io::Write;
                std::io::stdout().lock().write_all(&bytes)?;
            }
            Ok(())
        }
        "r2 objects put" | "r2 objects upload" => {
            let (bucket, key) = two_args(positionals, parsed, "bucket-name", "object-key")?;
            let bytes = if let Some(file_path) = parsed.get_str("file") {
                fs::read(file_path)?
            } else if let Some(b) = body {
                b.as_str()
                    .map(|s| s.as_bytes().to_vec())
                    .unwrap_or_else(|| b.to_string().into_bytes())
            } else {
                Vec::new()
            };
            let data_path = r2_data_path(&root, &bucket, &key);
            let meta_path = r2_meta_path(&root, &bucket, &key);
            if let Some(p) = data_path.parent() {
                fs::create_dir_all(p)?;
            }
            if let Some(p) = meta_path.parent() {
                fs::create_dir_all(p)?;
            }
            fs::write(&data_path, &bytes)?;
            let etag = format!("{:x}", Sha256::digest(&bytes));
            let meta = R2Meta {
                key: key.clone(),
                size: bytes.len() as u64,
                etag,
                uploaded: Utc::now().to_rfc3339(),
                http_metadata: None,
            };
            fs::write(&meta_path, serde_json::to_string_pretty(&meta)?)?;
            output::print_json(&meta, quiet);
            Ok(())
        }
        "r2 objects delete" => {
            if let Some(Value::Array(keys)) = body {
                let bucket = positionals
                    .first()
                    .map(String::as_str)
                    .or_else(|| parsed.get_str("bucket-name"))
                    .ok_or_else(|| anyhow::anyhow!("bucket-name is required"))?;
                let mut deleted = Vec::new();
                for k in keys {
                    if let Some(ks) = k.as_str() {
                        let _ = fs::remove_file(r2_data_path(&root, bucket, ks));
                        let _ = fs::remove_file(r2_meta_path(&root, bucket, ks));
                        deleted.push(ks.to_string());
                    }
                }
                output::print_json(&json!({ "deleted": deleted }), quiet);
                return Ok(());
            }
            let (bucket, key) = two_args(positionals, parsed, "bucket-name", "object-key")?;
            let _ = fs::remove_file(r2_data_path(&root, &bucket, &key));
            let _ = fs::remove_file(r2_meta_path(&root, &bucket, &key));
            output::print_success("Deleted", quiet);
            Ok(())
        }

        // --- D1 ---
        "d1 database raw" | "d1 database query" => {
            let db = positionals
                .first()
                .map(String::as_str)
                .or_else(|| parsed.get_str("database-id"))
                .ok_or_else(|| anyhow::anyhow!("database-id is required"))?;
            let sql = parsed
                .get_str("sql")
                .or_else(|| body.and_then(|b| b.get("sql")).and_then(Value::as_str))
                .ok_or_else(|| anyhow::anyhow!("--sql or --body with sql is required"))?;
            let result = execute_local_d1_sql(&root, db, sql)?;
            output::print_json(&result, quiet);
            Ok(())
        }

        _ => bail!(
            "`cf {}` does not have a --local simulation equivalent. Refusing to fall through to production.",
            cmd.full_path.join(" ")
        ),
    }
}

/// Execute SQL against a local SQLite database file for `--local` D1 operations using system `sqlite3`.
pub fn execute_local_d1_sql(state_root: &Path, database_id: &str, sql: &str) -> Result<Value> {
    let d1_dir = state_root.join("d1");
    fs::create_dir_all(&d1_dir)?;
    let db_file = d1_dir.join(format!("{}.sqlite", slug(database_id)));

    let output = std::process::Command::new("sqlite3")
        .arg("-json")
        .arg(&db_file)
        .arg(sql)
        .output()
        .context("Local D1 requires the `sqlite3` binary on PATH")?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!("Local D1 SQL error: {}", stderr.trim());
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let rows: Value = if stdout.trim().is_empty() {
        json!([])
    } else {
        serde_json::from_str(&stdout).unwrap_or_else(|_| json!([stdout.trim()]))
    };

    Ok(json!([{
        "success": true,
        "results": rows,
        "meta": {
            "database": db_file.display().to_string(),
            "local": true,
        }
    }]))
}

fn two_args(
    positionals: &[String],
    parsed: &ParsedArgs,
    flag1: &str,
    flag2: &str,
) -> Result<(String, String)> {
    let a = positionals
        .first()
        .cloned()
        .or_else(|| parsed.get_str(flag1).map(str::to_string))
        .ok_or_else(|| anyhow::anyhow!("Missing required argument <{flag1}>"))?;
    let b = positionals
        .get(1)
        .cloned()
        .or_else(|| parsed.get_str(flag2).map(str::to_string))
        .ok_or_else(|| anyhow::anyhow!("Missing required argument <{flag2}>"))?;
    Ok((a, b))
}

fn kv_key_path(root: &Path, ns: &str, key: &str) -> PathBuf {
    root.join("kv")
        .join(ns)
        .join(format!("{}.json", percent_encode(key)))
}

fn r2_data_path(root: &Path, bucket: &str, key: &str) -> PathBuf {
    root.join("r2")
        .join(bucket)
        .join("blobs")
        .join(percent_encode(key))
}

fn r2_meta_path(root: &Path, bucket: &str, key: &str) -> PathBuf {
    root.join("r2")
        .join(bucket)
        .join("meta")
        .join(format!("{}.json", percent_encode(key)))
}

fn slug(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect()
}

fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
