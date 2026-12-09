use crate::api::CloudflareClient;
use crate::auth;
use crate::output;
use crate::parser::ParsedArgs;
use anyhow::{bail, Result};
use serde_json::{json, Map, Value};
use std::path::PathBuf;

pub fn handle(sub: &[String], parsed: &ParsedArgs) -> Result<()> {
    let quiet = output::is_quiet(parsed.global.quiet);
    if sub.is_empty() || (sub.len() == 1 && parsed.global.help) {
        print_help();
        return Ok(());
    }

    match sub[0].as_str() {
        "login" => {
            if parsed.global.help {
                println!("cf auth login [--no-browser] [--profile <name>]\n\nAuthenticate with Cloudflare via OAuth 2.0 PKCE.");
                return Ok(());
            }
            let profile = parsed.global.profile.as_deref().unwrap_or("default");
            let open_browser = !parsed.has_flag("browser") || parsed.get_bool("browser");
            let creds = auth::oauth_browser_login(profile, open_browser)?;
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
            let removed = auth::delete_credentials("default")?;
            if removed {
                output::print_success("Logged out (removed default profile credentials).", quiet);
            } else {
                output::print_info("No stored credentials found for default profile.", quiet);
            }
            Ok(())
        }
        "whoami" => {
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
            let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
            let active = auth::resolve_profile_name(parsed.global.profile.as_deref(), &cwd);
            let profiles = auth::list_profiles();
            let items: Vec<Value> = profiles
                .into_iter()
                .map(|name| {
                    let creds = auth::read_credentials(&name);
                    json!({
                        "name": name,
                        "active": name == active,
                        "expiresAt": creds.and_then(|c| c.expiration_time),
                    })
                })
                .collect();
            output::print_json(&items, quiet);
            Ok(())
        }
        "create" => {
            let Some(name) = sub.get(1) else {
                bail!("Usage: cf auth create <name>");
            };
            let open_browser = !parsed.has_flag("browser") || parsed.get_bool("browser");
            let creds = auth::oauth_browser_login(name, open_browser)?;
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
            let removed = auth::delete_credentials(name)?;
            if removed {
                output::print_success(&format!("Deleted profile '{name}'."), quiet);
            } else {
                bail!("Profile '{name}' does not exist.");
            }
            Ok(())
        }
        "activate" => {
            let Some(name) = sub.get(1) else {
                bail!("Usage: cf auth activate <name>");
            };
            let cwd = std::env::current_dir()?;
            let mut bindings = auth::read_directory_bindings();
            bindings.insert(cwd.to_string_lossy().to_string(), name.clone());
            auth::write_directory_bindings(&bindings)?;
            output::print_success(
                &format!("Activated profile '{name}' for {}", cwd.display()),
                quiet,
            );
            Ok(())
        }
        "deactivate" => {
            let cwd = std::env::current_dir()?;
            let key = cwd.to_string_lossy().to_string();
            let mut bindings = auth::read_directory_bindings();
            if bindings.remove(&key).is_some() {
                auth::write_directory_bindings(&bindings)?;
                output::print_success(
                    &format!("Deactivated profile binding for {}", cwd.display()),
                    quiet,
                );
            } else {
                output::print_info("No profile binding active in this directory.", quiet);
            }
            Ok(())
        }
        "scopes" => {
            if std::env::var("CLOUDFLARE_API_TOKEN").is_ok() {
                output::print_warn("CLOUDFLARE_API_TOKEN is set; its own permissions apply rather than OAuth scopes.");
                return Ok(());
            }
            let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
            let profile = auth::resolve_profile_name(parsed.global.profile.as_deref(), &cwd);
            let Some(creds) = auth::read_credentials(&profile) else {
                output::print_info("Not logged in. Run `cf auth login` to authenticate.", quiet);
                return Ok(());
            };
            let mut scopes = creds.scopes.unwrap_or_default();
            if let Some(filter) = parsed.get_str("filter").or_else(|| sub.get(1).map(String::as_str)) {
                let f = filter.to_lowercase();
                scopes.retain(|s| s.to_lowercase().contains(&f));
            }
            output::print_json(&scopes, quiet);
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
  cf auth activate     Bind a profile to the current directory
  cf auth deactivate   Remove the profile binding for the current directory
  cf auth scopes       Show granted OAuth scopes"
    );
}
