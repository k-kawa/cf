use crate::config::{parse_config_file, strip_jsonc, ProjectConfig};
use crate::output;
use crate::parser::ParsedArgs;
use anyhow::{bail, Result};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

pub fn handle(sub: &[String], parsed: &ParsedArgs) -> Result<()> {
    let quiet = output::is_quiet(parsed.global.quiet);
    let dry_run = parsed.get_bool("dry-run");
    let force = parsed.get_bool("force");
    if parsed.global.help {
        println!(
            "cf migrate [path] [--dry-run] [--force]\n\nMigrate an existing Wrangler project (wrangler.toml / wrangler.jsonc + package.json scripts) to cloudflare.config.ts."
        );
        return Ok(());
    }

    let target_dir = sub
        .first()
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));

    let source_path = ["wrangler.toml", "wrangler.jsonc", "wrangler.json"]
        .iter()
        .map(|f| target_dir.join(f))
        .find(|p| p.exists())
        .ok_or_else(|| {
            anyhow::anyhow!(
                "No wrangler.toml, wrangler.jsonc, or wrangler.json found in {}",
                target_dir.display()
            )
        })?;

    let cfg = parse_config_file(&source_path, None)?;
    let env_branches = extract_env_branches(&source_path)?;
    let dest_path = target_dir.join("cloudflare.config.ts");
    let generated = render_cloudflare_config_ts_with_envs(&cfg, &env_branches);

    let pkg_path = target_dir.join("package.json");
    let pkg_migration = plan_package_json_migration(&pkg_path)?;

    if dry_run {
        output::print_json(
            &json!({
                "command": "cf migrate",
                "source": source_path.display().to_string(),
                "destination": dest_path.display().to_string(),
                "envModes": env_branches.keys().collect::<Vec<_>>(),
                "content": generated,
                "packageJsonChanges": pkg_migration.as_ref().map(|(_, changes)| changes),
            }),
            quiet,
        );
        return Ok(());
    }

    if dest_path.exists() && !force {
        bail!(
            "{} already exists. Pass --force to overwrite.",
            dest_path.display()
        );
    }

    fs::write(&dest_path, &generated)?;
    let mut updated_pkg = false;
    if let Some((new_pkg_json, changes)) = &pkg_migration {
        if !changes.is_empty() {
            fs::write(&pkg_path, new_pkg_json)?;
            updated_pkg = true;
        }
    }

    output::print_success(
        &format!(
            "Migrated {} -> {}",
            source_path.display(),
            dest_path.display()
        ),
        quiet,
    );
    output::print_json(
        &json!({
            "source": source_path.display().to_string(),
            "destination": dest_path.display().to_string(),
            "envModes": env_branches.keys().collect::<Vec<_>>(),
            "packageJsonUpdated": updated_pkg,
            "packageJsonChanges": pkg_migration.map(|(_, c)| c).unwrap_or_default(),
        }),
        quiet,
    );
    Ok(())
}

fn extract_env_branches(source_path: &Path) -> Result<BTreeMap<String, Value>> {
    let content = fs::read_to_string(source_path)?;
    let ext = source_path.extension().and_then(|e| e.to_str()).unwrap_or("");
    let raw: Value = match ext {
        "toml" => serde_json::to_value(toml::from_str::<toml::Value>(&content)?)?,
        "json" | "jsonc" => serde_json::from_str(&strip_jsonc(&content))?,
        _ => return Ok(BTreeMap::new()),
    };
    let mut out = BTreeMap::new();
    if let Some(envs) = raw.get("env").and_then(Value::as_object) {
        for (k, v) in envs {
            out.insert(k.clone(), v.clone());
        }
    }
    Ok(out)
}

pub fn plan_package_json_migration(
    pkg_path: &Path,
) -> Result<Option<(String, Vec<Value>)>> {
    if !pkg_path.exists() {
        return Ok(None);
    }
    let raw = fs::read_to_string(pkg_path)?;
    let Ok(mut doc) = serde_json::from_str::<Value>(&raw) else {
        return Ok(None);
    };
    let mut changes = Vec::new();
    if let Some(scripts) = doc.get_mut("scripts").and_then(Value::as_object_mut) {
        for (name, val) in scripts.iter_mut() {
            if let Some(cmd) = val.as_str() {
                let rewritten = rewrite_wrangler_script(cmd);
                if rewritten != cmd {
                    changes.push(json!({
                        "script": name,
                        "before": cmd,
                        "after": rewritten,
                    }));
                    *val = Value::String(rewritten);
                }
            }
        }
    }
    if changes.is_empty() {
        return Ok(None);
    }
    let pretty = serde_json::to_string_pretty(&doc)? + "\n";
    Ok(Some((pretty, changes)))
}

pub fn rewrite_wrangler_script(cmd: &str) -> String {
    cmd.replace("wrangler types", "cf workers types")
        .replace("wrangler deploy", "cf deploy")
        .replace("wrangler dev", "cf dev")
        .replace("wrangler pages deploy", "cf pages deploy")
        .replace("wrangler d1 migrations", "cf d1 migrations")
        .replace("wrangler login", "cf auth login")
        .replace("wrangler whoami", "cf auth whoami")
}

pub fn render_cloudflare_config_ts(cfg: &ProjectConfig) -> String {
    render_cloudflare_config_ts_with_envs(cfg, &BTreeMap::new())
}

pub fn render_cloudflare_config_ts_with_envs(
    cfg: &ProjectConfig,
    envs: &BTreeMap<String, Value>,
) -> String {
    let mut base_fields = render_config_fields(cfg, "  ");
    if envs.is_empty() {
        let mut lines = vec![
            "import { defineConfig } from \"cf/config\";".to_string(),
            String::new(),
            "export default defineConfig({".to_string(),
        ];
        lines.append(&mut base_fields);
        lines.push("});".to_string());
        lines.push(String::new());
        return lines.join("\n");
    }

    let mut lines = vec![
        "import { defineConfig } from \"cf/config\";".to_string(),
        String::new(),
        "export default defineConfig(({ mode }) => {".to_string(),
        "  const base = {".to_string(),
    ];
    for f in render_config_fields(cfg, "    ") {
        lines.push(f);
    }
    lines.push("  };".to_string());
    lines.push(String::new());
    for (env_name, env_val) in envs {
        let override_json = serde_json::to_string_pretty(env_val)
            .unwrap_or_else(|_| "{}".to_string())
            .replace('\n', "\n    ");
        lines.push(format!("  if (mode === {}) {{", serde_json::to_string(env_name).unwrap()));
        lines.push(format!("    return {{ ...base, ...{override_json} }};"));
        lines.push("  }".to_string());
    }
    lines.push(String::new());
    lines.push("  return base;".to_string());
    lines.push("});".to_string());
    lines.push(String::new());
    lines.join("\n")
}

fn push_json_field(lines: &mut Vec<String>, indent: &str, key: &str, val: &Value) {
    let formatted = serde_json::to_string_pretty(val)
        .unwrap()
        .replace('\n', &format!("\n{indent}"));
    lines.push(format!("{indent}{key}: {formatted},"));
}

fn render_config_fields(cfg: &ProjectConfig, indent: &str) -> Vec<String> {
    let mut lines = Vec::new();

    if let Some(ref name) = cfg.name {
        lines.push(format!("{indent}name: {},", serde_json::to_string(name).unwrap()));
    }
    if let Some(ref main) = cfg.main {
        lines.push(format!("{indent}main: {},", serde_json::to_string(main).unwrap()));
    }
    if let Some(ref acct) = cfg.account_id {
        lines.push(format!("{indent}accountId: {},", serde_json::to_string(acct).unwrap()));
    }
    if let Some(ref cd) = cfg.compatibility_date {
        lines.push(format!(
            "{indent}compatibilityDate: {},",
            serde_json::to_string(cd).unwrap()
        ));
    }
    if !cfg.compatibility_flags.is_empty() {
        lines.push(format!(
            "{indent}compatibilityFlags: {},",
            serde_json::to_string(&cfg.compatibility_flags).unwrap()
        ));
    }
    if !cfg.vars.is_empty() {
        let obj: Map<String, Value> = cfg.vars.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        push_json_field(&mut lines, indent, "vars", &Value::Object(obj));
    }
    if !cfg.kv_namespaces.is_empty() {
        push_json_field(
            &mut lines,
            indent,
            "kvNamespaces",
            &serde_json::to_value(&cfg.kv_namespaces).unwrap(),
        );
    }
    if !cfg.d1_databases.is_empty() {
        push_json_field(
            &mut lines,
            indent,
            "d1Databases",
            &serde_json::to_value(&cfg.d1_databases).unwrap(),
        );
    }
    if !cfg.r2_buckets.is_empty() {
        push_json_field(
            &mut lines,
            indent,
            "r2Buckets",
            &serde_json::to_value(&cfg.r2_buckets).unwrap(),
        );
    }
    if !cfg.routes.is_empty() {
        push_json_field(
            &mut lines,
            indent,
            "routes",
            &serde_json::to_value(&cfg.routes).unwrap(),
        );
    }
    if !cfg.triggers.crons.is_empty() {
        lines.push(format!(
            "{indent}triggers: {{ crons: {} }},",
            serde_json::to_string(&cfg.triggers.crons).unwrap()
        ));
    }
    if let Some(ref assets) = cfg.assets_dir {
        lines.push(format!(
            "{indent}assets: {{ directory: {} }},",
            serde_json::to_string(assets).unwrap()
        ));
    }
    lines
}
