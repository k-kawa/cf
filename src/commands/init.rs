use crate::output;
use crate::parser::ParsedArgs;
use anyhow::{bail, Result};
use chrono::Utc;
use serde_json::json;
use std::fs;
use std::path::PathBuf;

pub fn handle(sub: &[String], parsed: &ParsedArgs) -> Result<()> {
    let quiet = output::is_quiet(parsed.global.quiet);
    if parsed.global.help {
        println!(
            "cf init [workers] <directory>

Initialize a new Cloudflare Worker project with cloudflare.config.ts and src/index.ts."
        );
        return Ok(());
    }

    let dir_arg = match sub.first().map(String::as_str) {
        Some("workers") => sub.get(1),
        Some(_) => sub.first(),
        None => None,
    };

    let Some(dir_str) = dir_arg else {
        bail!("Usage: cf init <directory> (use `cf init .` for the current directory)");
    };

    let target_dir = PathBuf::from(dir_str);
    let project_name = target_dir
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty() && *s != ".")
        .unwrap_or("my-worker")
        .to_string();

    let today = Utc::now().format("%Y-%m-%d").to_string();
    if parsed.get_bool("dry-run") {
        output::print_json(
            &json!({
                "command": "cf init",
                "directory": target_dir.display().to_string(),
                "name": project_name,
                "files": ["cloudflare.config.ts", "src/index.ts", ".gitignore"],
            }),
            quiet,
        );
        return Ok(());
    }
    fs::create_dir_all(target_dir.join("src"))?;

    let config_ts = format!(
        r#"import {{ defineConfig }} from "cf/config";

export default defineConfig({{
  name: "{project_name}",
  main: "./src/index.ts",
  compatibilityDate: "{today}",
}});
"#
    );

    let index_ts = r#"export default {
  async fetch(_request: Request): Promise<Response> {
    return new Response("Hello from Cloudflare Workers!");
  },
};
"#;

    let gitignore = "node_modules/\n.cloudflare/\ndist/\n";

    fs::write(target_dir.join("cloudflare.config.ts"), config_ts)?;
    fs::write(target_dir.join("src/index.ts"), index_ts)?;
    if !target_dir.join(".gitignore").exists() {
        fs::write(target_dir.join(".gitignore"), gitignore)?;
    }

    output::print_success(
        &format!("Initialized Cloudflare Worker project in {}", target_dir.display()),
        quiet,
    );
    output::print_json(
        &json!({
            "directory": target_dir.display().to_string(),
            "name": project_name,
            "files": [
                "cloudflare.config.ts",
                "src/index.ts",
                ".gitignore",
            ]
        }),
        quiet,
    );
    Ok(())
}
