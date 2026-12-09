use anyhow::{bail, Context, Result};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProjectConfig {
    pub name: Option<String>,
    pub main: Option<String>,
    pub account_id: Option<String>,
    pub compatibility_date: Option<String>,
    #[serde(default)]
    pub compatibility_flags: Vec<String>,
    #[serde(default)]
    pub vars: BTreeMap<String, Value>,
    #[serde(default)]
    pub kv_namespaces: Vec<KvBinding>,
    #[serde(default)]
    pub d1_databases: Vec<D1Binding>,
    #[serde(default)]
    pub r2_buckets: Vec<R2Binding>,
    #[serde(default)]
    pub routes: Vec<RouteConfig>,
    #[serde(default)]
    pub triggers: TriggersConfig,
    pub assets_dir: Option<String>,
    pub source_file: Option<PathBuf>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct KvBinding {
    pub binding: String,
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub preview_id: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct D1Binding {
    pub binding: String,
    #[serde(default)]
    pub database_name: Option<String>,
    #[serde(default)]
    pub database_id: Option<String>,
    #[serde(default)]
    pub migrations_dir: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct R2Binding {
    pub binding: String,
    #[serde(default)]
    pub bucket_name: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RouteConfig {
    pub pattern: String,
    #[serde(default)]
    pub zone_name: Option<String>,
    #[serde(default)]
    pub zone_id: Option<String>,
    #[serde(default)]
    pub custom_domain: Option<bool>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TriggersConfig {
    #[serde(default)]
    pub crons: Vec<String>,
}

/// Discover and load `cloudflare.config.ts`, `wrangler.toml`, `wrangler.jsonc`, or `wrangler.json`.
pub fn load_project_config(dir: &Path, mode: Option<&str>) -> Result<Option<ProjectConfig>> {
    let candidates = [
        "cloudflare.config.ts",
        "cloudflare.config.mjs",
        "cloudflare.config.js",
        "wrangler.jsonc",
        "wrangler.json",
        "wrangler.toml",
    ];
    for file in candidates {
        let path = dir.join(file);
        if path.exists() {
            let mut cfg = parse_config_file(&path, mode)?;
            cfg.source_file = Some(path);
            return Ok(Some(cfg));
        }
    }
    Ok(None)
}

pub fn parse_config_file(path: &Path, mode: Option<&str>) -> Result<ProjectConfig> {
    let content = fs::read_to_string(path)
        .with_context(|| format!("Failed to read config file {}", path.display()))?;
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    let root: Value = match ext {
        "toml" => {
            let toml_val: toml::Value = toml::from_str(&content)
                .with_context(|| format!("Invalid TOML in {}", path.display()))?;
            serde_json::to_value(toml_val)?
        }
        "json" | "jsonc" => {
            let stripped = strip_jsonc(&content);
            serde_json::from_str(&stripped)
                .with_context(|| format!("Invalid JSONC in {}", path.display()))?
        }
        "ts" | "mts" | "js" | "mjs" => parse_ts_config(&content)
            .with_context(|| format!("Failed to parse TypeScript config {}", path.display()))?,
        _ => bail!("Unsupported config file format: {}", path.display()),
    };

    Ok(extract_project_config(&root, mode))
}

fn extract_project_config(root: &Value, mode: Option<&str>) -> ProjectConfig {
    let mut merged = root.clone();
    if let Some(m) = mode {
        if let Some(env_obj) = root.get("env").and_then(|e| e.get(m)).and_then(Value::as_object) {
            if let Some(base) = merged.as_object_mut() {
                for (k, v) in env_obj {
                    base.insert(k.clone(), v.clone());
                }
            }
        }
    }

    let get_str = |k1: &str, k2: &str| -> Option<String> {
        merged
            .get(k1)
            .or_else(|| merged.get(k2))
            .and_then(Value::as_str)
            .map(str::to_string)
    };

    let compatibility_flags = merged
        .get("compatibility_flags")
        .or_else(|| merged.get("compatibilityFlags"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();

    let vars = merged
        .get("vars")
        .and_then(Value::as_object)
        .map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
        .unwrap_or_default();

    let kv_namespaces = merged
        .get("kv_namespaces")
        .or_else(|| merged.get("kvNamespaces"))
        .and_then(|v| serde_json::from_value::<Vec<KvBinding>>(v.clone()).ok())
        .unwrap_or_default();

    let d1_databases = merged
        .get("d1_databases")
        .or_else(|| merged.get("d1Databases"))
        .and_then(|v| serde_json::from_value::<Vec<D1Binding>>(v.clone()).ok())
        .unwrap_or_default();

    let r2_buckets = merged
        .get("r2_buckets")
        .or_else(|| merged.get("r2Buckets"))
        .and_then(|v| serde_json::from_value::<Vec<R2Binding>>(v.clone()).ok())
        .unwrap_or_default();

    let routes = merged
        .get("routes")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    if let Some(s) = item.as_str() {
                        Some(RouteConfig {
                            pattern: s.to_string(),
                            ..Default::default()
                        })
                    } else {
                        serde_json::from_value::<RouteConfig>(item.clone()).ok()
                    }
                })
                .collect()
        })
        .unwrap_or_default();

    let triggers = merged
        .get("triggers")
        .and_then(|v| serde_json::from_value::<TriggersConfig>(v.clone()).ok())
        .unwrap_or_default();

    let assets_dir = merged
        .get("assets")
        .and_then(|a| a.get("directory"))
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| {
            merged
                .get("pages_build_output_dir")
                .and_then(Value::as_str)
                .map(str::to_string)
        });

    ProjectConfig {
        name: get_str("name", "name"),
        main: get_str("main", "main"),
        account_id: get_str("account_id", "accountId"),
        compatibility_date: get_str("compatibility_date", "compatibilityDate"),
        compatibility_flags,
        vars,
        kv_namespaces,
        d1_databases,
        r2_buckets,
        routes,
        triggers,
        assets_dir,
        source_file: None,
    }
}

/// Strip `//` line comments, `/* ... */` block comments, and trailing commas from JSONC.
pub fn strip_jsonc(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;
    let mut in_str = false;
    let mut str_quote = '"';

    while i < chars.len() {
        let c = chars[i];
        if in_str {
            out.push(c);
            if c == '\\' && i + 1 < chars.len() {
                i += 1;
                out.push(chars[i]);
            } else if c == str_quote {
                in_str = false;
            }
            i += 1;
            continue;
        }
        if c == '"' || c == '\'' {
            in_str = true;
            str_quote = c;
            out.push('"');
            i += 1;
            continue;
        }
        if c == '/' && i + 1 < chars.len() && chars[i + 1] == '/' {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if c == '/' && i + 1 < chars.len() && chars[i + 1] == '*' {
            i += 2;
            while i + 1 < chars.len() && !(chars[i] == '*' && chars[i + 1] == '/') {
                i += 1;
            }
            i += 2;
            continue;
        }
        out.push(c);
        i += 1;
    }

    // Remove trailing commas before `}` or `]`
    let re_trailing = Regex::new(r",(\s*[}\]])").unwrap();
    re_trailing.replace_all(&out, "$1").into_owned()
}

/// Extract the exported object literal from `cloudflare.config.ts` (`defineConfig({ ... })` or `export default { ... }`).
pub fn parse_ts_config(content: &str) -> Result<Value> {
    let start_idx = if let Some(pos) = content.find("defineConfig") {
        content[pos..].find('{').map(|o| pos + o)
    } else if let Some(pos) = content.find("export default") {
        content[pos..].find('{').map(|o| pos + o)
    } else {
        content.find('{')
    }
    .ok_or_else(|| anyhow::anyhow!("Could not locate config object literal"))?;

    let mut depth = 0i32;
    let mut end_idx = None;
    let mut in_str = false;
    let mut quote = '"';
    let bytes = content.as_bytes();
    let mut i = start_idx;
    while i < bytes.len() {
        let b = bytes[i] as char;
        if in_str {
            if b == '\\' {
                i += 2;
                continue;
            }
            if b == quote {
                in_str = false;
            }
            i += 1;
            continue;
        }
        if b == '"' || b == '\'' || b == '`' {
            in_str = true;
            quote = b;
            i += 1;
            continue;
        }
        if b == '{' {
            depth += 1;
        } else if b == '}' {
            depth -= 1;
            if depth == 0 {
                end_idx = Some(i);
                break;
            }
        }
        i += 1;
    }

    let end = end_idx.ok_or_else(|| anyhow::anyhow!("Unbalanced braces in config file"))?;
    let raw_obj = &content[start_idx..=end];
    let stripped = strip_jsonc(raw_obj);
    // Quote unquoted JS object keys: `{ foo: "bar" }` -> `{ "foo": "bar" }`
    let re_keys = Regex::new(r#"(?m)([{,\s])([A-Za-z_][A-Za-z0-9_-]*)\s*:"#).unwrap();
    let jsonish = re_keys.replace_all(&stripped, r#"$1"$2":"#);
    serde_json::from_str(&jsonish).context("Could not convert TS config object to JSON")
}
