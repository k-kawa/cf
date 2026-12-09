use crate::output;
use crate::parser::ParsedArgs;
use anyhow::{bail, Result};
use chrono::Utc;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

pub fn handle(sub: &[String], parsed: &ParsedArgs) -> Result<()> {
    let quiet = output::is_quiet(parsed.global.quiet);
    let dry_run = parsed.get_bool("dry-run");
    if parsed.global.help {
        println!(
            "cf init [workers] <directory> [--dry-run] [--no-install]\n\nInitialize a new Cloudflare Worker project, or autoconfigure an existing project directory."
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
        .map(str::to_string)
        .or_else(|| {
            std::env::current_dir()
                .ok()
                .and_then(|p| p.file_name().map(|s| s.to_string_lossy().into_owned()))
        })
        .unwrap_or_else(|| "my-worker".to_string());

    let today = Utc::now().format("%Y-%m-%d").to_string();

    // Check if directory already has files (other than .git) -> autoconfig mode
    if has_existing_project_files(&target_dir) {
        let detected = detect_framework(&target_dir);
        let config_ts = render_autoconfig(&project_name, &today, &detected);
        let config_path = target_dir.join("cloudflare.config.ts");

        if dry_run {
            output::print_json(
                &json!({
                    "command": "cf init",
                    "mode": "autoconfig",
                    "directory": target_dir.display().to_string(),
                    "name": project_name,
                    "framework": detected.name,
                    "outputDirectory": detected.assets_dir,
                    "entry": detected.main_entry,
                    "files": ["cloudflare.config.ts"],
                }),
                quiet,
            );
            return Ok(());
        }

        fs::write(&config_path, &config_ts)?;
        output::print_success(
            &format!(
                "Autoconfigured {} project '{}' in {}",
                detected.name,
                project_name,
                target_dir.display()
            ),
            quiet,
        );
        output::print_json(
            &json!({
                "mode": "autoconfig",
                "directory": target_dir.display().to_string(),
                "name": project_name,
                "framework": detected.name,
                "files": ["cloudflare.config.ts"],
            }),
            quiet,
        );
        return Ok(());
    }

    // New/empty directory -> full Worker scaffold
    let files = [
        "cloudflare.config.ts",
        "src/index.ts",
        "tsconfig.json",
        "package.json",
        ".gitignore",
    ];
    if dry_run {
        output::print_json(
            &json!({
                "command": "cf init",
                "mode": "scaffold",
                "directory": target_dir.display().to_string(),
                "name": project_name,
                "files": files,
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

    let tsconfig = r#"{
  "compilerOptions": {
    "target": "ES2022",
    "module": "ES2022",
    "moduleResolution": "Bundler",
    "strict": true,
    "noEmit": true
  },
  "include": ["src", ".cloudflare/types"]
}
"#;

    let pkg_json = json!({
        "name": project_name,
        "private": true,
        "type": "module",
        "scripts": {
            "dev": "cf dev",
            "build": "cf build",
            "deploy": "cf deploy",
            "typecheck": "cf workers types && tsc"
        }
    });

    let gitignore = "node_modules/\n.cloudflare/\ndist/\n";

    fs::write(target_dir.join("cloudflare.config.ts"), config_ts)?;
    fs::write(target_dir.join("src/index.ts"), index_ts)?;
    fs::write(target_dir.join("tsconfig.json"), tsconfig)?;
    fs::write(
        target_dir.join("package.json"),
        serde_json::to_string_pretty(&pkg_json)? + "\n",
    )?;
    if !target_dir.join(".gitignore").exists() {
        fs::write(target_dir.join(".gitignore"), gitignore)?;
    }

    output::print_success(
        &format!("Initialized Cloudflare Worker project in {}", target_dir.display()),
        quiet,
    );
    output::print_json(
        &json!({
            "mode": "scaffold",
            "directory": target_dir.display().to_string(),
            "name": project_name,
            "files": files,
        }),
        quiet,
    );
    Ok(())
}

#[derive(Debug, Clone)]
pub struct DetectedFramework {
    pub name: &'static str,
    pub main_entry: Option<&'static str>,
    pub assets_dir: Option<&'static str>,
}

pub fn has_existing_project_files(dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    entries
        .flatten()
        .any(|e| e.file_name().to_str() != Some(".git"))
}

pub fn detect_framework(dir: &Path) -> DetectedFramework {
    let pkg_text = fs::read_to_string(dir.join("package.json")).unwrap_or_default();
    let pkg: Value = serde_json::from_str(&pkg_text).unwrap_or(Value::Null);
    let has_dep = |name: &str| -> bool {
        pkg.get("dependencies")
            .and_then(|d| d.get(name))
            .is_some()
            || pkg
                .get("devDependencies")
                .and_then(|d| d.get(name))
                .is_some()
    };

    if has_dep("next") {
        return DetectedFramework {
            name: "Next.js",
            main_entry: None,
            assets_dir: Some(".open-next/assets"),
        };
    }
    if has_dep("astro") {
        return DetectedFramework {
            name: "Astro",
            main_entry: None,
            assets_dir: Some("dist"),
        };
    }
    if has_dep("@sveltejs/kit") {
        return DetectedFramework {
            name: "SvelteKit",
            main_entry: Some(".svelte-kit/cloudflare/_worker.js"),
            assets_dir: Some(".svelte-kit/cloudflare"),
        };
    }
    if has_dep("hono") {
        return DetectedFramework {
            name: "Hono",
            main_entry: Some("./src/index.ts"),
            assets_dir: None,
        };
    }
    if has_dep("vite") {
        return DetectedFramework {
            name: "Vite",
            main_entry: None,
            assets_dir: Some("dist"),
        };
    }
    if dir.join("public").is_dir() {
        return DetectedFramework {
            name: "Static Site",
            main_entry: None,
            assets_dir: Some("public"),
        };
    }
    DetectedFramework {
        name: "Workers",
        main_entry: Some("./src/index.ts"),
        assets_dir: None,
    }
}

fn render_autoconfig(name: &str, today: &str, fw: &DetectedFramework) -> String {
    let mut lines = vec![
        "import { defineConfig } from \"cf/config\";".to_string(),
        String::new(),
        format!("// Autoconfigured for {}", fw.name),
        "export default defineConfig({".to_string(),
        format!("  name: {},", serde_json::to_string(name).unwrap()),
        format!("  compatibilityDate: {},", serde_json::to_string(today).unwrap()),
    ];
    if let Some(main) = fw.main_entry {
        lines.push(format!("  main: {},", serde_json::to_string(main).unwrap()));
    }
    if let Some(assets) = fw.assets_dir {
        lines.push(format!(
            "  assets: {{ directory: {} }},",
            serde_json::to_string(assets).unwrap()
        ));
    }
    lines.push("});".to_string());
    lines.push(String::new());
    lines.join("\n")
}
