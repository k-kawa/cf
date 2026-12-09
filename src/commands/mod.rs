pub mod ai;
pub mod auth;
pub mod cli;
pub mod complete;
pub mod d1;
pub mod docs;
pub mod init;
pub mod schema;

use crate::parser::ParsedArgs;
use anyhow::Result;

/// Try to dispatch to a built-in (hand-written) command.
/// Returns `Ok(true)` if handled, `Ok(false)` to fall through to the generated API command registry.
pub fn try_handle_builtin(parsed: &ParsedArgs) -> Result<bool> {
    let pos = &parsed.positionals;
    if pos.is_empty() {
        return Ok(false);
    }

    match pos[0].as_str() {
        "__complete" => {
            complete::handle_dynamic_complete(&pos[1..]);
            Ok(true)
        }
        "auth" => {
            auth::handle(&pos[1..], parsed)?;
            Ok(true)
        }
        "cli" => {
            cli::handle(&pos[1..], parsed)?;
            Ok(true)
        }
        "schema" => {
            schema::handle(&pos[1..], parsed)?;
            Ok(true)
        }
        "docs" => {
            docs::handle(&pos[1..], parsed)?;
            Ok(true)
        }
        "complete" => {
            complete::handle(&pos[1..], parsed)?;
            Ok(true)
        }
        "init" => {
            init::handle(&pos[1..], parsed)?;
            Ok(true)
        }
        "d1" if pos.get(1).map(String::as_str) == Some("migrations") => {
            d1::handle_migrations(&pos[2..], parsed)?;
            Ok(true)
        }
        "ai" if pos.get(1).map(String::as_str) == Some("run") => {
            ai::handle_run(&pos[2..], parsed)?;
            Ok(true)
        }
        _ => Ok(false),
    }
}
