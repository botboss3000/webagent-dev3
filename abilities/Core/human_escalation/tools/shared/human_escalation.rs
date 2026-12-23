//! Human escalation: hand a conversation to the agent's staff or leave them a
//! message. Messages live in the agent plane so staff see every visitor's message.
use crate::{Call, NativeHost};
use anyhow::{bail, Result};
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

#[path = "../request_human/request_human.rs"]
mod request_human;
#[path = "../staff_message_list/staff_message_list.rs"]
mod staff_message_list;
#[path = "../staff_message_send/staff_message_send.rs"]
mod staff_message_send;
#[path = "../staff_message_update/staff_message_update.rs"]
mod staff_message_update;

/// Whether this family executes tool `name`.
#[must_use]
pub fn owns(name: &str) -> bool {
    TOOLS.contains(&name)
}
/// Tools this adapter executes; their schemas live in the ability's `tools/<tool>/<tool>.tool.json`.
pub const TOOLS: &[&str] = &[
    "request_human",
    "staff_message_send",
    "staff_message_list",
    "staff_message_update",
];
/// Argument types of this family's tools, checked against their tool.json by the crate test.
pub const ARGUMENT_TYPES: &[webagent_abilities::tool_arguments::ArgumentType] = &[
    webagent_abilities::argument_type!("request_human", request_human::HelpArgs),
    webagent_abilities::argument_type!("staff_message_list", staff_message_list::ListArgs),
    webagent_abilities::argument_type!("staff_message_send", staff_message_send::SendArgs),
    webagent_abilities::argument_type!("staff_message_update", staff_message_update::UpdateArgs),
];

pub(crate) fn text(value: &str, limit: usize) -> Result<String> {
    let value = value.trim();
    if value.len() > limit
        || value
            .chars()
            .any(|c| c.is_control() && c != '\n' && c != '\t')
    {
        bail!("Text exceeds {limit} bytes or contains control characters");
    }
    Ok(value.to_owned())
}
/// Run human escalation tool `name` under fresh run authority at `call`'s position.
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

/// What a refused caller is told; it does not say whether any messages exist.
const REFUSED: &str = "This tool is not available to you in this chat.";

/// Whether the staff tools may run at capability level `level` (`None`: unreadable). Only the
/// `operator` level, held by the agent's owner and appointed agent administrators, may.
fn staff_allowed(level: Option<&str>) -> bool {
    level == Some("operator")
}

async fn execute_body(
    host: &dyn NativeHost,
    call: Call<'_>,
    name: &str,
    args: &Value,
    cancel: CancellationToken,
) -> Result<Value> {
    let (sid, rid, pending) = (call.sid, call.run_id, call.pending_id);
    let run = host.authorize(call, name, args, &cancel).await?;
    let agent = run["agent_id"]
        .as_str()
        .unwrap_or("shared_default")
        .to_owned();
    let actor = host.actor().to_owned();
    // Staff tools are checked here, when the call runs (after any approval wait), as well as by
    // the capability ladder: only the owner and appointed agent administrators (capability
    // level `operator`) may read or change visitor messages. A saved member or visitor grant
    // never opens them, and an unreadable level refuses.
    if matches!(name, "staff_message_list" | "staff_message_update")
        && !staff_allowed(host.capability_level(sid, &agent).await.ok().as_deref())
    {
        return Ok(json!({"status":"denied","output":REFUSED}));
    }
    let store = host.agent_store(&agent).await?;
    match name {
        "staff_message_send" => {
            staff_message_send::run(&store, args, &agent, &actor, sid, rid, pending).await
        }
        "staff_message_list" => staff_message_list::run(&store, args, &agent).await,
        "staff_message_update" => {
            staff_message_update::run(&store, args, &agent, &actor, pending).await
        }
        "request_human" => request_human::run(host, args, &agent, &actor, sid, pending).await,
        _ => bail!("Unknown human escalation tool"),
    }
}

#[cfg(test)]
#[path = "../../tests/human_escalation.rs"]
mod tests;
