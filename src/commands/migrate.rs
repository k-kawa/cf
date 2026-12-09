use crate::config::{parse_config_file, ProjectConfig};
use crate::output;
use crate::parser::ParsedArgs;
use anyhow::{bail, Result};
use serde_json::json;
use std::fs;
use std::path::PathBuf;

pub fn handle(sub: &[String], parsed: &ParsedArgs) -> Result<()> {
    let quiet = output::is_quiet(parsed.global.quiet);
    let dry_run = parsed.get_bool("dry-run");
    let force = parsed.get_bool("force");
    if parsed.global.help {
        println!(
            "cf migrate [path] [--dry-run] [--force]\n\nMigrate an existing Wrangler project (wrangler.toml / wrangler.jsonc) to cloudflare.config.ts."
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
    let dest_path = target_dir.join("cloudflare.config.ts");
    let generated = render_cloudflare_config_ts(&cfg);

    if dry_run {
        output::print_json(
            &json!({
                "command": "cf migrate",
                "source": source_path.display().to_string(),
                "destination": dest_path.display().to_string(),
                "content": generated,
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
        }),
        quiet,
    );
    Ok(())
}

pub fn render_cloudflare_config_ts(cfg: &ProjectConfig) -> String {
    let mut lines = vec![
        "import { defineConfig } from \"cf/config\";".to_string(),
        String::new(),
        "export default defineConfig({".to_string(),
    ];
    if let Some(ref name) = cfg.name {
        lines.push(format!("  name: {},", serde_json::to_string(name).unwrap()));
    }
    if let Some(ref main) = cfg.main {
        lines.push(format!("  main: {},", serde_json::to_string(main).unwrap()));
    }
    if let Some(ref acct) = cfg.account_id {
        lines.push(format!("  accountId: {},", serde_json::to_string(acct).unwrap()));
    }
    if let Some(ref cd) = cfg.compatibility_date {
        lines.push(format!(
            "  compatibilityDate: {},",
            serde_json::to_string(cd).unwrap()
        ));
    }
    if !cfg.compatibility_flags.is_empty() {
        lines.push(format!(
            "  compatibilityFlags: {},",
            serde_json::to_string(&cfg.compatibility_flags).unwrap()
        ));
    }
    if !cfg.vars.is_empty() {
        lines.push(format!(
            "  vars: {},",
            serde_json::to_string_pretty(&cfg.vars)
                .unwrap()
                .replace('\n', "\n  ")
        ));
    }
    if !cfg.kv_namespaces.is_empty() {
        lines.push(format!(
            "  kvNamespaces: {},",
            serde_json::to_string_pretty(&cfg.kv_namespaces)
                .unwrap()
                .replace('\n', "\n  ")
        ));
    }
    if !cfg.d1_databases.is_empty() {
        lines.push(format!(
            "  d1Databases: {},",
            serde_json::to_string_pretty(&cfg.d1_databases)
                .unwrap()
                .replace('\n', "\n  ")
        ));
    }
    if !cfg.r2_buckets.is_empty() {
        lines.push(format!(
            "  r2Buckets: {},",
            serde_json::to_string_pretty(&cfg.r2_buckets)
                .unwrap()
                .replace('\n', "\n  ")
        ));
    }
    if !cfg.routes.is_empty() {
        lines.push(format!(
            "  routes: {},",
            serde_json::to_string_pretty(&cfg.routes)
                .unwrap()
                .replace('\n', "\n  ")
        ));
    }
    if !cfg.triggers.crons.is_empty() {
        lines.push(format!(
            "  triggers: {{ crons: {} }},",
            serde_json::to_string(&cfg.triggers.crons).unwrap()
        ));
    }
    lines.push("});".to_string());
    lines.push(String::new());
    lines.join("\n")
}
