use crate::api::{ApiResponse, CloudflareClient, DEFAULT_API_BASE_URL};
use crate::auth;
use crate::local;
use crate::output;
use crate::parser::{coerce_value, insert_nested_json, parse_args, parse_json_arg, ParsedArgs};
use crate::registry::{schemas, CommandMeta, OptionMeta, SchemaEntry};
use anyhow::{bail, Result};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap};
use std::io::{self, IsTerminal, Write};

const META_FLAGS: &[&str] = &[
    "dry-run",
    "force",
    "quiet",
    "help",
    "version",
    "zone",
    "profile",
    "mode",
    "local",
    "persist-to",
    "body",
    "text",
];

pub fn execute_generated_command(
    cmd: &CommandMeta,
    raw_args: &[String],
    path_len: usize,
) -> Result<()> {
    // Re-parse with command-specific boolean flags so they don't consume positional args.
    let bool_flags: Vec<&str> = cmd
        .options
        .iter()
        .filter(|o| o.opt_type == "boolean")
        .map(|o| o.name.as_str())
        .collect();
    let parsed = parse_args(raw_args, &bool_flags)?;
    let cmd_positionals = if parsed.positionals.len() >= path_len {
        &parsed.positionals[path_len..]
    } else {
        &[]
    };

    if parsed.global.help {
        print!("{}", crate::registry::registry().format_command_help(cmd));
        return Ok(());
    }

    let method = cmd.http_method.as_deref().unwrap_or("GET");
    let api_path_template = cmd
        .api_path
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("Command '{}' has no API path", cmd.command))?;
    let schema_key = cmd.full_path.join(" ");
    let schema = schemas().schemas.get(&schema_key);

    let dry_run = parsed.get_bool("dry-run");
    let force = parsed.get_bool("force");
    let quiet = output::is_quiet(parsed.global.quiet);

    // 1. Collect path parameter placeholders from apiPath (e.g. `{account_id}`, `{zone_id}`, `{record_id}`).
    let placeholders = extract_placeholders(api_path_template);

    // Map positional arguments to command's `arguments` metadata.
    let mut arg_values: HashMap<String, String> = HashMap::new();
    for (idx, arg_meta) in cmd.arguments.iter().enumerate() {
        if let Some(val) = cmd_positionals.get(idx) {
            arg_values.insert(arg_meta.name.clone(), val.clone());
            arg_values.insert(arg_meta.name.replace('-', "_"), val.clone());
        } else if let Some(val) = parsed.get_str(&arg_meta.name) {
            arg_values.insert(arg_meta.name.clone(), val.to_string());
            arg_values.insert(arg_meta.name.replace('-', "_"), val.to_string());
        } else if arg_meta.required && !dry_run {
            bail!(
                "Missing required argument <{}>.\nUsage: {}",
                arg_meta.name,
                cmd.usage.as_deref().unwrap_or(&cmd.command)
            );
        }
    }

    // 2. Build query parameters and request body.
    let (query_params, body_value) = build_query_and_body(cmd, schema, &parsed, &placeholders)?;

    // 2b. Validate --persist-to requires --local, and route --local to local simulation.
    if parsed.global.persist_to.is_some() && !parsed.global.local {
        bail!("--persist-to is only valid when used with --local.");
    }
    if parsed.global.local && !dry_run {
        return local::execute_local_command(cmd, &parsed, cmd_positionals, body_value.as_ref());
    }

    // 3. Handle --dry-run without making any API call (matching official cf dry-run JSON schema).
    if dry_run {
        let mut resolved_path = api_path_template.to_string();
        let mut path_param_map = BTreeMap::new();
        for ph in &placeholders {
            let kebab = ph.replace('_', "-");
            if ph == "account_id" {
                let val = parsed
                    .global
                    .account_id
                    .clone()
                    .or_else(|| std::env::var("CLOUDFLARE_ACCOUNT_ID").ok())
                    .unwrap_or_else(|| "<account-id>".to_string());
                resolved_path = resolved_path.replace("{account_id}", &val);
            } else if ph == "zone_id" {
                let val = parsed
                    .global
                    .zone
                    .clone()
                    .or_else(|| std::env::var("CLOUDFLARE_ZONE_ID").ok())
                    .unwrap_or_else(|| "<zone>".to_string());
                resolved_path = resolved_path.replace("{zone_id}", &val);
                path_param_map.insert(kebab, val);
            } else {
                let val = arg_values
                    .get(ph)
                    .or_else(|| arg_values.get(&kebab))
                    .cloned()
                    .unwrap_or_else(|| format!("<{kebab}>"));
                resolved_path = resolved_path.replace(&format!("{{{ph}}}"), &val);
                path_param_map.insert(kebab, val);
            }
        }

        let base_url = std::env::var("CLOUDFLARE_API_BASE_URL")
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| DEFAULT_API_BASE_URL.to_string());
        let url_str = format!(
            "{}/{}",
            base_url.trim_end_matches('/'),
            resolved_path.trim_start_matches('/')
        );

        let mut dry_obj = Map::new();
        dry_obj.insert("command".into(), json!(cmd.command));
        dry_obj.insert("method".into(), json!(method));
        dry_obj.insert("url".into(), json!(url_str));
        dry_obj.insert("pathParams".into(), json!(path_param_map));

        let has_schema_query = schema.map(|s| !s.query_params.is_empty()).unwrap_or(false);
        if has_schema_query || !query_params.is_empty() {
            let mut qmap = Map::new();
            for (k, v) in &query_params {
                let qtype = schema
                    .and_then(|s| s.query_params.iter().find(|qp| qp.name == *k))
                    .map(|qp| qp.param_type.as_str())
                    .unwrap_or("string");
                let typed_val = coerce_value(v, qtype, k).unwrap_or_else(|_| Value::String(v.clone()));
                qmap.insert(k.clone(), typed_val);
            }
            dry_obj.insert("query".into(), Value::Object(qmap));
        }

        if let Some(file_parts) = detect_multipart_files(&parsed) {
            dry_obj.insert("bodyKind".into(), json!("multipart"));
            dry_obj.insert("files".into(), json!(file_parts));
            if let Some(ref body) = body_value {
                dry_obj.insert("body".into(), body.clone());
            }
        } else if let Some(ref body) = body_value {
            dry_obj.insert("bodyKind".into(), json!("json"));
            dry_obj.insert("body".into(), body.clone());
        } else {
            dry_obj.insert("bodyKind".into(), json!("none"));
        }

        output::print_json_value(&Value::Object(dry_obj), quiet, None);
        return Ok(());
    }

    // 4. Authenticate and resolve path parameters via API if needed.
    let resolved_auth = auth::resolve_auth(parsed.global.profile.as_deref())?;
    let client = CloudflareClient::new(resolved_auth.token)?;

    let mut resolved_path = api_path_template.to_string();
    for ph in &placeholders {
        let kebab = ph.replace('_', "-");
        let val = if ph == "account_id" {
            client.resolve_account_id(parsed.global.account_id.as_deref())?
        } else if ph == "zone_id" {
            client.resolve_zone_id(parsed.global.zone.as_deref())?
        } else if let Some(v) = arg_values.get(ph).or_else(|| arg_values.get(&kebab)) {
            v.clone()
        } else if let Some(v) = parsed.get_str(&kebab).or_else(|| parsed.get_str(ph)) {
            v.to_string()
        } else {
            bail!("Missing required path parameter '{kebab}' for {}", cmd.command);
        };
        let encoded = urlencoding_segment(&val);
        resolved_path = resolved_path.replace(&format!("{{{ph}}}"), &encoded);
    }

    // 5. Confirmation prompt for destructive DELETE operations on interactive terminals.
    if method == "DELETE" && !force && io::stdin().is_terminal() && io::stderr().is_terminal() {
        eprint!("Are you sure you want to execute `{}`? [y/N] ", cmd.command);
        let _ = io::stderr().flush();
        let mut line = String::new();
        io::stdin().read_line(&mut line)?;
        if !matches!(line.trim().to_lowercase().as_str(), "y" | "yes") {
            output::print_info("Cancelled.", quiet);
            return Ok(());
        }
    }

    // 6. Execute HTTP request (automatically using multipart/form-data when file upload flags are provided).
    let resp = if let Some(file_parts) = detect_multipart_files(&parsed) {
        let mut form = reqwest::blocking::multipart::Form::new();
        for (field, file_path) in &file_parts {
            let bytes = std::fs::read(file_path)?;
            let fname = std::path::Path::new(file_path)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("upload.bin")
                .to_string();
            form = form.part(
                field.clone(),
                reqwest::blocking::multipart::Part::bytes(bytes).file_name(fname),
            );
        }
        if let Some(Value::Object(map)) = &body_value {
            for (k, v) in map {
                if file_parts.iter().any(|(f, _)| f == k) {
                    continue;
                }
                let text = v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string());
                form = form.text(k.clone(), text);
            }
        }
        client.request_multipart(method, &resolved_path, &query_params, form)?
    } else {
        client.request(method, &resolved_path, &query_params, body_value.as_ref())?
    };
    let success_label = match method {
        "DELETE" => Some("Deleted"),
        "POST" => Some("Created"),
        "PUT" | "PATCH" => Some("Updated"),
        _ => None,
    };

    match resp {
        ApiResponse::Json(val) => output::print_json_value(&val, quiet, success_label),
        ApiResponse::Text(text) => {
            if !quiet {
                print!("{text}");
            }
        }
        ApiResponse::Binary(bytes) => {
            if !quiet {
                let mut stdout = io::stdout().lock();
                stdout.write_all(&bytes)?;
            }
        }
        ApiResponse::Empty => {
            if let Some(label) = success_label {
                output::print_success(label, quiet);
            }
        }
    }

    Ok(())
}

fn build_query_and_body(
    cmd: &CommandMeta,
    schema: Option<&SchemaEntry>,
    parsed: &ParsedArgs,
    placeholders: &[String],
) -> Result<(Vec<(String, String)>, Option<Value>)> {
    // Index option metadata by name and alias
    let mut opt_meta: HashMap<&str, &OptionMeta> = HashMap::new();
    for o in &cmd.options {
        opt_meta.insert(o.name.as_str(), o);
        if let Some(alias) = &o.alias {
            opt_meta.insert(alias.as_str(), o);
        }
    }

    // Map CLI flag names (kebab-case) -> exact query param names from schema
    let mut query_name_map: HashMap<String, String> = HashMap::new();
    if let Some(s) = schema {
        for qp in &s.query_params {
            query_name_map.insert(qp.name.clone(), qp.name.clone());
            query_name_map.insert(qp.name.replace(['_', '.'], "-"), qp.name.clone());
        }
    }

    // Map CLI flag names -> requestBodyField names from schema
    let mut body_field_types: HashMap<String, String> = HashMap::new();
    if let Some(s) = schema {
        for bf in &s.request_body_fields {
            body_field_types.insert(bf.name.clone(), bf.param_type.clone());
            body_field_types.insert(bf.name.replace('-', "_"), bf.param_type.clone());
        }
    }

    let mut query_params: Vec<(String, String)> = Vec::new();
    let mut body_map = Map::new();

    let raw_body = if let Some(b) = parsed.get_str("body") {
        Some(parse_json_arg(b, "body")?)
    } else {
        None
    };

    let placeholder_kebabs: Vec<String> = placeholders.iter().map(|p| p.replace('_', "-")).collect();

    for (flag, values) in &parsed.flags {
        if META_FLAGS.contains(&flag.as_str()) {
            continue;
        }
        // Skip flags that are purely path parameters (unless also a query param, e.g. zones list --account-id)
        if placeholder_kebabs.contains(flag) && !query_name_map.contains_key(flag) {
            continue;
        }

        let canonical_flag = opt_meta
            .get(flag.as_str())
            .map(|o| o.name.as_str())
            .unwrap_or(flag.as_str());

        // Validate enum choices when defined on option metadata
        if let Some(meta) = opt_meta.get(canonical_flag) {
            if let Some(ref choices) = meta.enum_values {
                let allowed: Vec<String> = choices
                    .iter()
                    .map(|v| v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string()))
                    .collect();
                for v in values {
                    if !allowed.iter().any(|a| a == v) {
                        bail!(
                            "Invalid value '{v}' for --{canonical_flag}. Allowed values: {}",
                            allowed.join(", ")
                        );
                    }
                }
            }
        }

        if let Some(api_query_name) = query_name_map.get(canonical_flag) {
            for v in values {
                query_params.push((api_query_name.clone(), v.clone()));
            }
            continue;
        }

        if cmd.has_request_body || matches!(cmd.http_method.as_deref(), Some("POST" | "PUT" | "PATCH")) {
            if raw_body.is_some() {
                continue;
            }
            let expected_type = opt_meta
                .get(canonical_flag)
                .map(|o| o.opt_type.as_str())
                .or_else(|| body_field_types.get(canonical_flag).map(String::as_str))
                .unwrap_or("string");

            let field_key = canonical_flag.replace('-', "_");
            let val = if values.len() > 1 {
                let mut arr = Vec::with_capacity(values.len());
                for v in values {
                    arr.push(coerce_value(v, expected_type, canonical_flag)?);
                }
                Value::Array(arr)
            } else {
                coerce_value(&values[0], expected_type, canonical_flag)?
            };
            insert_nested_json(&mut body_map, &field_key, val);
        } else {
            // GET/DELETE fallback: send as snake_case query param
            let api_key = canonical_flag.replace('-', "_");
            for v in values {
                query_params.push((api_key.clone(), v.clone()));
            }
        }
    }

    let final_body = if let Some(b) = raw_body {
        Some(b)
    } else if !body_map.is_empty() {
        Some(Value::Object(body_map))
    } else {
        None
    };

    Ok((query_params, final_body))
}

fn extract_placeholders(path: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = path;
    while let Some(start) = rest.find('{') {
        let after = &rest[start + 1..];
        if let Some(end) = after.find('}') {
            out.push(after[..end].to_string());
            rest = &after[end + 1..];
        } else {
            break;
        }
    }
    out
}

fn urlencoding_segment(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Detect file upload flags (`--file @path`, `--file /existing/path`, `--upload @path`, `--image @path`)
/// so generated API commands automatically use `multipart/form-data`.
fn detect_multipart_files(parsed: &ParsedArgs) -> Option<Vec<(String, String)>> {
    let mut parts = Vec::new();
    for field in ["file", "upload", "image", "certificate"] {
        if let Some(raw) = parsed.get_str(field) {
            let candidate = raw.strip_prefix('@').unwrap_or(raw);
            if !candidate.is_empty() && std::path::Path::new(candidate).is_file() {
                parts.push((field.to_string(), candidate.to_string()));
            }
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts)
    }
}
