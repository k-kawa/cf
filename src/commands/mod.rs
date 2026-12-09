pub mod access;
pub mod ai;
pub mod auth;
pub mod cli;
pub mod complete;
pub mod containers;
pub mod d1;
pub mod docs;
pub mod init;
pub mod migrate;
pub mod pages;
pub mod registrar;
pub mod schema;
pub mod tools;
pub mod tunnels;
pub mod workers;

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
        "access" => {
            access::handle(&pos[1..], parsed)?;
            Ok(true)
        }
        "auth" => {
            auth::handle(&pos[1..], parsed)?;
            Ok(true)
        }
        "build" => {
            workers::handle_build(parsed)?;
            Ok(true)
        }
        "cli" => {
            cli::handle(&pos[1..], parsed)?;
            Ok(true)
        }
        "complete" => {
            complete::handle(&pos[1..], parsed)?;
            Ok(true)
        }
        "containers" => containers::try_handle(&pos[1..], parsed),
        "deploy" => {
            workers::handle_deploy(parsed)?;
            Ok(true)
        }
        "dev" => {
            workers::handle_dev(parsed)?;
            Ok(true)
        }
        "docs" => {
            docs::handle(&pos[1..], parsed)?;
            Ok(true)
        }
        "init" => {
            init::handle(&pos[1..], parsed)?;
            Ok(true)
        }
        "migrate" => {
            migrate::handle(&pos[1..], parsed)?;
            Ok(true)
        }
        "schema" => {
            schema::handle(&pos[1..], parsed)?;
            Ok(true)
        }
        "tools" => {
            tools::handle(parsed)?;
            Ok(true)
        }
        "tunnels" => {
            tunnels::handle(&pos[1..], parsed)?;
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
        "pages" if pos.get(1).map(String::as_str) == Some("deploy") => {
            pages::handle_pages_deploy(&pos[2..], parsed)?;
            Ok(true)
        }
        "previews" if pos.get(1).map(String::as_str) == Some("deploy") => {
            pages::handle_previews_deploy(&pos[2..], parsed)?;
            Ok(true)
        }
        "registrar"
            if pos.get(1).map(String::as_str) == Some("registrations")
                && pos.get(2).map(String::as_str) == Some("create") =>
        {
            registrar::handle_registrations_create(&pos[3..], parsed)?;
            Ok(true)
        }
        "workers" => workers::try_handle_workers_sub(&pos[1..], parsed),
        _ => Ok(false),
    }
}
