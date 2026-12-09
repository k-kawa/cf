use anyhow::{bail, Result};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;

#[derive(Debug, Clone, Default)]
pub struct GlobalFlags {
    pub quiet: bool,
    pub help: bool,
    pub version: bool,
    pub zone: Option<String>,
    pub account_id: Option<String>,
    pub profile: Option<String>,
    pub mode: Option<String>,
    pub local: bool,
    pub persist_to: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct ParsedArgs {
    pub global: GlobalFlags,
    pub positionals: Vec<String>,
    /// Map of flag name (without leading `--`) to list of values.
    /// Boolean flags with no explicit value are stored as `"true"` (or `"false"` for `--no-<flag>`).
    pub flags: BTreeMap<String, Vec<String>>,
    /// Arguments after `--` passthrough delimiter.
    pub passthrough: Vec<String>,
}

impl ParsedArgs {
    pub fn get_str(&self, name: &str) -> Option<&str> {
        self.flags.get(name).and_then(|v| v.last()).map(String::as_str)
    }

    pub fn get_bool(&self, name: &str) -> bool {
        self.get_str(name)
            .map(|v| !matches!(v.to_lowercase().as_str(), "false" | "0" | "no"))
            .unwrap_or(false)
    }

    pub fn has_flag(&self, name: &str) -> bool {
        self.flags.contains_key(name)
    }
}

/// Known boolean flags that should NOT greedily consume the next positional token.
fn is_known_bool_flag(name: &str) -> bool {
    matches!(
        name,
        "quiet"
            | "help"
            | "version"
            | "dry-run"
            | "force"
            | "local"
            | "list"
            | "all"
            | "text"
            | "browser"
            | "device"
            | "no-install"
            | "prebuilt"
            | "json"
            | "remote"
            | "allow-request"
            | "use-keyring"
    )
}

/// Parse raw CLI arguments (`args` excluding argv[0]).
/// `bool_flags` can optionally supply additional command-specific boolean flag names.
pub fn parse_args(raw: &[String], extra_bool_flags: &[&str]) -> Result<ParsedArgs> {
    let mut parsed = ParsedArgs::default();
    let mut i = 0;

    while i < raw.len() {
        let arg = &raw[i];

        if arg == "--" {
            parsed.passthrough.extend_from_slice(&raw[i + 1..]);
            break;
        }

        if let Some(long) = arg.strip_prefix("--") {
            if let Some((k, v)) = long.split_once('=') {
                apply_long_flag(&mut parsed, k, Some(v.to_string()));
                i += 1;
                continue;
            }

            if let Some(negated) = long.strip_prefix("no-") {
                apply_long_flag(&mut parsed, negated, Some("false".to_string()));
                i += 1;
                continue;
            }

            let is_bool = is_known_bool_flag(long) || extra_bool_flags.contains(&long);
            if is_bool {
                apply_long_flag(&mut parsed, long, Some("true".to_string()));
                i += 1;
            } else if i + 1 < raw.len() && !raw[i + 1].starts_with('-') {
                let val = raw[i + 1].clone();
                apply_long_flag(&mut parsed, long, Some(val));
                i += 2;
            } else {
                // Treat flag with no following value as boolean true
                apply_long_flag(&mut parsed, long, Some("true".to_string()));
                i += 1;
            }
            continue;
        }

        if arg.starts_with('-') && arg.len() > 1 {
            let short = &arg[1..];
            match short {
                "h" => {
                    parsed.global.help = true;
                    i += 1;
                }
                "v" => {
                    parsed.global.version = true;
                    i += 1;
                }
                "q" => {
                    parsed.global.quiet = true;
                    i += 1;
                }
                "f" => {
                    parsed
                        .flags
                        .entry("force".to_string())
                        .or_default()
                        .push("true".to_string());
                    i += 1;
                }
                "z" => {
                    if i + 1 >= raw.len() {
                        bail!("Option -z / --zone requires a value");
                    }
                    parsed.global.zone = Some(raw[i + 1].clone());
                    i += 2;
                }
                "m" => {
                    if i + 1 >= raw.len() {
                        bail!("Option -m / --mode requires a value");
                    }
                    parsed.global.mode = Some(raw[i + 1].clone());
                    i += 2;
                }
                other => {
                    if i + 1 < raw.len() && !raw[i + 1].starts_with('-') {
                        parsed
                            .flags
                            .entry(other.to_string())
                            .or_default()
                            .push(raw[i + 1].clone());
                        i += 2;
                    } else {
                        parsed
                            .flags
                            .entry(other.to_string())
                            .or_default()
                            .push("true".to_string());
                        i += 1;
                    }
                }
            }
            continue;
        }

        parsed.positionals.push(arg.clone());
        i += 1;
    }

    Ok(parsed)
}

fn apply_long_flag(parsed: &mut ParsedArgs, key: &str, val: Option<String>) {
    match key {
        "quiet" => parsed.global.quiet = val.as_deref() != Some("false"),
        "help" => parsed.global.help = val.as_deref() != Some("false"),
        "version" => parsed.global.version = val.as_deref() != Some("false"),
        "zone" => parsed.global.zone = val,
        "account-id" => {
            if let Some(v) = val {
                parsed.global.account_id = Some(v.clone());
                parsed
                    .flags
                    .entry("account-id".to_string())
                    .or_default()
                    .push(v);
            }
        }
        "profile" => parsed.global.profile = val,
        "mode" => parsed.global.mode = val,
        "local" => parsed.global.local = val.as_deref() != Some("false"),
        "persist-to" => parsed.global.persist_to = val,
        other => {
            parsed
                .flags
                .entry(other.to_string())
                .or_default()
                .push(val.unwrap_or_else(|| "true".to_string()));
        }
    }
}

/// Parse a JSON value from a flag string, supporting `@filepath` to read from disk.
pub fn parse_json_arg(raw: &str, flag_name: &str) -> Result<Value> {
    let content = if let Some(path) = raw.strip_prefix('@') {
        if path.is_empty() {
            bail!("--{flag_name}: '@' must be followed by a file path");
        }
        fs::read_to_string(path)
            .map_err(|e| anyhow::anyhow!("--{flag_name}: cannot read file '{path}': {e}"))?
    } else {
        raw.to_string()
    };

    serde_json::from_str(&content)
        .map_err(|e| anyhow::anyhow!("Invalid JSON in --{flag_name}: {e}"))
}

/// Coerce a CLI string value according to its schema type (`boolean`, `number`, `integer`, `array`, `object`, `string`).
pub fn coerce_value(raw: &str, expected_type: &str, flag_name: &str) -> Result<Value> {
    match expected_type {
        "boolean" => match raw.to_lowercase().as_str() {
            "true" | "1" | "yes" => Ok(Value::Bool(true)),
            "false" | "0" | "no" => Ok(Value::Bool(false)),
            _ => bail!("--{flag_name} must be a boolean (true/false), got '{raw}'"),
        },
        "number" | "integer" => {
            if let Ok(n) = raw.parse::<i64>() {
                Ok(Value::Number(n.into()))
            } else if let Ok(f) = raw.parse::<f64>() {
                serde_json::Number::from_f64(f)
                    .map(Value::Number)
                    .ok_or_else(|| anyhow::anyhow!("--{flag_name}: invalid number '{raw}'"))
            } else {
                bail!("--{flag_name} must be a number, got '{raw}'");
            }
        }
        "object" | "array" => parse_json_arg(raw, flag_name),
        _ => {
            if let Some(path) = raw.strip_prefix('@') {
                if !path.is_empty() && std::path::Path::new(path).exists() {
                    let s = fs::read_to_string(path)?;
                    return Ok(Value::String(s));
                }
            }
            Ok(Value::String(raw.to_string()))
        }
    }
}

/// Insert a value into a nested JSON object using dot-separated path segments (e.g. `a.b.c`).
pub fn insert_nested_json(root: &mut serde_json::Map<String, Value>, dot_path: &str, value: Value) {
    let parts: Vec<&str> = dot_path.split('.').collect();
    if parts.len() == 1 {
        root.insert(dot_path.to_string(), value);
        return;
    }
    let mut current = root;
    for &seg in &parts[..parts.len() - 1] {
        let entry = current
            .entry(seg.to_string())
            .or_insert_with(|| Value::Object(serde_json::Map::new()));
        if !entry.is_object() {
            *entry = Value::Object(serde_json::Map::new());
        }
        current = entry.as_object_mut().expect("just ensured object");
    }
    if let Some(&last) = parts.last() {
        current.insert(last.to_string(), value);
    }
}
