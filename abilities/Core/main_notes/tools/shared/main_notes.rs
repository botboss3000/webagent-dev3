//! Main Notes tools: this agent's private notes across its sessions. The host checks that
//! the caller owns the session and has live access to its agent, and keeps the notes'
//! storage and wake-ups; these handlers read the arguments and shape the results.
use crate::{Call, NativeHost};
use anyhow::{bail, Result};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

#[path = "../main_notes_read/main_notes_read.rs"]
mod main_notes_read;
#[path = "../main_notes_write/main_notes_write.rs"]
mod main_notes_write;

/// Tools this module executes; their schemas live in their `tools/<tool>/<tool>.tool.json`.
pub const TOOLS: &[&str] = &["main_notes_read", "main_notes_write"];
/// Whether this module executes tool `name`.
#[must_use]
pub fn owns(name: &str) -> bool {
    TOOLS.contains(&name)
}
/// Argument types of this family's tools, checked against their tool.json by the crate test.
pub const ARGUMENT_TYPES: &[webagent_abilities::tool_arguments::ArgumentType] = &[
    webagent_abilities::argument_type!("main_notes_read", main_notes_read::ReadArgs),
    webagent_abilities::argument_type!("main_notes_write", main_notes_write::WriteArgs),
];

/// Run one Main Notes tool for the session at `call`.
///
/// # Errors
/// When the call is cancelled, the caller may not use the notes, or the arguments or the
/// write are refused.
///
/// A build-time boundary (`webagent_boundary::future`): with `dev-boundaries` on, the body is
/// compiled once, here, not again in every crate that awaits it; off (stable), it is the
/// plain future and inlines as before.
pub fn execute<'a>(
    host: &'a dyn NativeHost,
    call: Call<'a>,
    name: &'a str,
    args: &'a Value,
    cancel: CancellationToken,
) -> impl std::future::Future<Output = Result<Value>> + Send + 'a {
    webagent_boundary::future(execute_body(host, call, name, args, cancel))
}

async fn execute_body(
    host: &dyn NativeHost,
    call: Call<'_>,
    name: &str,
    args: &Value,
    cancel: CancellationToken,
) -> Result<Value> {
    if cancel.is_cancelled() {
        bail!("tool execution cancelled");
    }
    match name {
        "main_notes_read" => main_notes_read::run(host, call, args).await,
        "main_notes_write" => main_notes_write::run(host, call, args).await,
        _ => bail!("Unknown Main Notes tool"),
    }
}
