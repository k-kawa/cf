use crate::api::CloudflareClient;
use crate::auth;
use crate::output;
use crate::parser::ParsedArgs;
use anyhow::{bail, Result};
use serde_json::{json, Map, Value};
use std::path::PathBuf;

pub fn handle(sub: &[String], parsed: &ParsedArgs) -> Result<()> {
    let quiet = output::is_quiet(parsed.global.quiet);
    let dry_run = parsed.get_bool("dry-run");
    if sub.is_empty() || (sub.len() == 1 && parsed.global.help) {
        print_help();
        return Ok(());
    }

    match sub[0].as_str() {
        "login" => {
            if parsed.global.help {
                println!(
                    "cf auth login [--browser] [--device] [--scopes <scopes>] [--use-keyring|--no-use-keyring] [--force] [--dry-run]\n\nAuthenticate with Cloudflare via OAuth 2.0."
                );
                return Ok(());
            }
            let profile = parsed.global.profile.as_deref().unwrap_or("default");
            let use_device = parsed.get_bool("device");
            let open_browser = !parsed.has_flag("browser") || parsed.get_bool("browser");
            let custom_scopes: Option<Vec<String>> = parsed
                .get_str("scopes")
                .map(|s| s.split([',', ' ']).filter(|x| !x.is_empty()).map(str::to_string).collect());

            if parsed.has_flag("use-keyring") {
                let enable = parsed.get_bool("use-keyring");
                if !dry_run {
                    let mut prefs = auth::read_preferences();
                    prefs.keyring_enabled = enable;
                    auth::write_preferences(&prefs)?;
                }
            }

            if dry_run {
                output::print_json(
                    &json!({
                        "command": "cf auth login",
                        "profile": profile,
                        "flow": if use_device { "device" } else { "browser-pkce" },
                        "useKeyring": if parsed.has_flag("use-keyring") { parsed.get_bool("use-keyring") } else { auth::is_keyring_enabled() },
                        "scopes": custom_scopes,
                    }),
                    quiet,
                );
                return Ok(());
            }

            let creds = if use_device {
                auth::oauth_device_login(profile, custom_scopes.as_deref())?
            } else {
                let c = auth::oauth_browser_login(profile, open_browser)?;
                auth::save_credentials(profile, &c)?;
                c
            };
            output::print_success(&format!("Logged in to profile '{profile}'."), quiet);
            output::print_json(
                &json!({
                    "authenticated": true,
                    "profile": profile,
                    "expiresAt": creds.expiration_time,
                }),
                quiet,
            );
            Ok(())
        }
        "logout" => {
            if dry_run {
                output::print_json(&json!({ "command": "cf auth logout", "profile": "default" }), quiet);
                return Ok(());
            }
            let removed = auth::delete_credentials("default")?;
            let _ = std::fs::remove_file(auth::encrypted_profile_path("default"));
            if removed {
                output::print_success("Logged out (removed default profile credentials).", quiet);
            } else {
                output::print_info("No stored credentials found for default profile.", quiet);
            }
            Ok(())
        }
        "whoami" => {
            if dry_run {
                output::print_json(&json!({ "command": "cf auth whoami", "profile": parsed.global.profile }), quiet);
                return Ok(());
            }
            let resolved = match auth::resolve_auth(parsed.global.profile.as_deref()) {
                Ok(r) => r,
                Err(_) => {
                    output::print_json(
                        &json!({
                            "authenticated": false,
                            "error": "Not logged in"
                        }),
                        quiet,
                    );
                    return Ok(());
                }
            };

            let client = CloudflareClient::new(resolved.token.clone())?;
            let user_res = client.get_json("/user", &[]);
            let accounts_res = client.get_json("/accounts", &[("per_page".into(), "50".into())]);

            let email = user_res
                .as_ref()
                .ok()
                .and_then(|v| v.get("email"))
                .and_then(Value::as_str)
                .map(str::to_string);

            let accounts = match &accounts_res {
                Ok(Value::Array(arr)) => arr.clone(),
                Ok(v) => v
                    .get("result")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default(),
                Err(_) => Vec::new(),
            };

            let token_valid = user_res.is_ok() || accounts_res.is_ok();
            let mut out = Map::new();
            out.insert("authenticated".into(), json!(true));
            out.insert("authSource".into(), json!(resolved.source));
            out.insert("tokenValid".into(), json!(token_valid));
            if let Some(em) = email {
                out.insert("email".into(), json!(em));
            }
            out.insert("accounts".into(), Value::Array(accounts));
            if let Some(creds) = resolved.credentials {
                if let Some(scopes) = creds.scopes {
                    out.insert("scopes".into(), json!(scopes));
                }
                if let Some(exp) = creds.expiration_time {
                    out.insert("expiresAt".into(), json!(exp));
                }
            }
            output::print_json_value(&Value::Object(out), quiet, None);
            Ok(())
        }
        "list" => {
            let bindings = auth::read_directory_bindings();
            let mut profiles = auth::list_profiles();
            if !profiles.iter().any(|p| p == "default") {
                profiles.insert(0, "default".to_string());
            }
            let items: Vec<Value> = profiles
                .into_iter()
                .map(|name| {
                    let bound: Vec<String> = bindings
                        .iter()
                        .filter(|(_, p)| *p == &name)
                        .map(|(dir, _)| dir.clone())
                        .collect();
                    json!({
                        "name": name,
                        "boundDirectories": bound,
                    })
                })
                .collect();
            output::print_json(&items, quiet);
            Ok(())
        }
        "create" => {
            let Some(name) = sub.get(1) else {
                bail!("Usage: cf auth create <name> [--device] [--no-browser] [--scopes <scopes>]");
            };
            let use_device = parsed.get_bool("device");
            let open_browser = !parsed.has_flag("browser") || parsed.get_bool("browser");
            if dry_run {
                output::print_json(
                    &json!({
                        "command": "cf auth create",
                        "profile": name,
                        "flow": if use_device { "device" } else { "browser-pkce" },
                    }),
                    quiet,
                );
                return Ok(());
            }
            let creds = if use_device {
                auth::oauth_device_login(name, None)?
            } else {
                let c = auth::oauth_browser_login(name, open_browser)?;
                auth::save_credentials(name, &c)?;
                c
            };
            output::print_success(&format!("Created and authenticated profile '{name}'."), quiet);
            output::print_json(
                &json!({
                    "profile": name,
                    "expiresAt": creds.expiration_time,
                }),
                quiet,
            );
            Ok(())
        }
        "delete" => {
            let Some(name) = sub.get(1) else {
                bail!("Usage: cf auth delete <name>");
            };
            if dry_run {
                output::print_json(&json!({ "command": "cf auth delete", "profile": name }), quiet);
                return Ok(());
            }
            let removed = auth::delete_credentials(name)?;
            let enc_removed = std::fs::remove_file(auth::encrypted_profile_path(name)).is_ok();
            if removed || enc_removed {
                output::print_success(&format!("Deleted profile '{name}'."), quiet);
            } else {
                bail!("Profile '{name}' does not exist.");
            }
            Ok(())
        }
        "activate" => {
            let Some(name) = sub.get(1) else {
                bail!("Usage: cf auth activate <name> [dir]");
            };
            let target_dir = match sub.get(2) {
                Some(d) => PathBuf::from(d),
                None => std::env::current_dir()?,
            };
            if dry_run {
                output::print_json(
                    &json!({
                        "command": "cf auth activate",
                        "profile": name,
                        "directory": target_dir.display().to_string(),
                    }),
                    quiet,
                );
                return Ok(());
            }
            let mut bindings = auth::read_directory_bindings();
            bindings.insert(target_dir.to_string_lossy().to_string(), name.clone());
            auth::write_directory_bindings(&bindings)?;
            output::print_success(
                &format!("Activated profile '{name}' for {}", target_dir.display()),
                quiet,
            );
            Ok(())
        }
        "deactivate" => {
            let target_dir = match sub.get(1) {
                Some(d) => PathBuf::from(d),
                None => std::env::current_dir()?,
            };
            if dry_run {
                output::print_json(
                    &json!({
                        "command": "cf auth deactivate",
                        "directory": target_dir.display().to_string(),
                    }),
                    quiet,
                );
                return Ok(());
            }
            let key = target_dir.to_string_lossy().to_string();
            let mut bindings = auth::read_directory_bindings();
            if bindings.remove(&key).is_some() {
                auth::write_directory_bindings(&bindings)?;
                output::print_success(
                    &format!("Deactivated profile binding for {}", target_dir.display()),
                    quiet,
                );
            } else {
                output::print_info("No profile binding active in this directory.", quiet);
            }
            Ok(())
        }
        "scopes" => {
            if dry_run {
                output::print_json(&json!({ "command": "cf auth scopes" }), quiet);
                return Ok(());
            }
            if std::env::var("CLOUDFLARE_API_TOKEN").is_ok() {
                output::print_warn("CLOUDFLARE_API_TOKEN is set; its own permissions apply rather than OAuth scopes.");
                return Ok(());
            }
            let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
            let profile = auth::resolve_profile_name(parsed.global.profile.as_deref(), &cwd);
            let Some(creds) = auth::load_credentials(&profile) else {
                output::print_info("Not logged in. Run `cf auth login` to authenticate.", quiet);
                return Ok(());
            };
            let mut scopes = creds.scopes.unwrap_or_default();
            let product = sub.get(1).map(|s| s.to_lowercase());
            let filter = parsed.get_str("filter").map(|s| s.to_lowercase());
            let show_all = parsed.get_bool("all");

            if let Some(ref f) = filter {
                scopes.retain(|s| s.to_lowercase().contains(f));
            }
            let grouped = group_scopes_by_category(&scopes);
            if let Some(ref prod) = product {
                let filtered: serde_json::Map<String, Value> = grouped
                    .into_iter()
                    .filter(|(cat, list)| {
                        cat.to_lowercase().contains(prod)
                            || list.iter().any(|s| s.to_lowercase().contains(prod))
                    })
                    .map(|(cat, list)| (cat, json!(list)))
                    .collect();
                output::print_json(&Value::Object(filtered), quiet);
            } else if show_all || filter.is_some() {
                let obj: serde_json::Map<String, Value> = grouped
                    .into_iter()
                    .map(|(cat, list)| (cat, json!(list)))
                    .collect();
                output::print_json(&Value::Object(obj), quiet);
            } else {
                let summary: Vec<Value> = grouped
                    .into_iter()
                    .map(|(cat, list)| json!({ "category": cat, "count": list.len(), "scopes": list }))
                    .collect();
                output::print_json(&summary, quiet);
            }
            Ok(())
        }
        other => bail!("Unknown auth subcommand '{other}'. Run `cf auth --help`."),
    }
}

fn print_help() {
    println!(
        "cf auth <command> [options]

Manage authentication and profiles

Commands
  cf auth login        Authenticate with Cloudflare (default profile)
  cf auth logout       Log out and remove default profile credentials
  cf auth whoami       Show current user and authentication status
  cf auth list         List saved authentication profiles
  cf auth create       Create and authenticate a named profile
  cf auth delete       Delete a named profile
  cf auth activate     Bind a profile to a directory
  cf auth deactivate   Remove the profile binding for a directory
  cf auth scopes       Show granted OAuth scopes"
    );
}

fn group_scopes_by_category(scopes: &[String]) -> std::collections::BTreeMap<String, Vec<String>> {
    let mut map: std::collections::BTreeMap<String, Vec<String>> = std::collections::BTreeMap::new();
    for s in scopes {
        let lower = s.to_lowercase();
        let cat = if lower.starts_with("workers")
            || lower.starts_with("d1")
            || lower.starts_with("pages")
            || lower.starts_with("queues")
            || lower.starts_with("pipelines")
            || lower.starts_with("containers")
            || lower.starts_with("cloudchamber")
            || lower.starts_with("secrets_store")
        {
            "Developer Platform"
        } else if lower.starts_with("zone") || lower.starts_with("dns") || lower.starts_with("ssl") {
            "DNS & Zones"
        } else if lower.starts_with("ai") || lower.starts_with("vectorize") {
            "AI & Machine Learning"
        } else if lower.starts_with("account") || lower.starts_with("user") || lower.starts_with("billing") {
            "Account & Billing"
        } else if lower.starts_with("access") || lower.starts_with("zero_trust") || lower.starts_with("connectivity") {
            "Cloudflare One / Zero Trust"
        } else if lower.starts_with("stream") || lower.starts_with("images") {
            "Media"
        } else {
            "Other"
        };
        map.entry(cat.to_string()).or_default().push(s.clone());
    }
    map
}
