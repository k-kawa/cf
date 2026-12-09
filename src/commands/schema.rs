use crate::output;
use crate::parser::ParsedArgs;
use crate::registry::schemas;
use anyhow::{bail, Result};
use serde_json::json;

pub fn handle(sub: &[String], parsed: &ParsedArgs) -> Result<()> {
    let quiet = output::is_quiet(parsed.global.quiet);
    if parsed.global.help {
        println!(
            "cf schema [command..] [--list]\n\nShow API schema details for a command.\nExample: cf schema dns records create"
        );
        return Ok(());
    }

    let all_schemas = &schemas().schemas;

    if parsed.get_bool("list") {
        let items: Vec<_> = all_schemas
            .iter()
            .map(|(k, v)| {
                json!({
                    "command": format!("cf {k}"),
                    "httpMethod": v.http_method,
                    "apiPath": v.path,
                    "operationId": v.operation_id,
                })
            })
            .collect();
        output::print_json(&items, quiet);
        return Ok(());
    }

    if sub.is_empty() {
        bail!("Usage: cf schema <command...>  or  cf schema --list\nExample: cf schema dns records create");
    }

    let key = sub.join(" ");
    if let Some(entry) = all_schemas.get(&key) {
        output::print_json(entry, quiet);
        return Ok(());
    }

    let suggestions: Vec<&String> = all_schemas
        .keys()
        .filter(|k| k.contains(&key) || key.contains(k.as_str()))
        .take(10)
        .collect();
    if !suggestions.is_empty() {
        let mut msg = format!("Schema not found for \"{key}\". Did you mean:\n");
        for s in suggestions {
            msg.push_str(&format!("  cf schema {s}\n"));
        }
        bail!("{}", msg.trim_end());
    }
    bail!("Schema not found for \"{key}\". Use --list to see available schemas.")
}
