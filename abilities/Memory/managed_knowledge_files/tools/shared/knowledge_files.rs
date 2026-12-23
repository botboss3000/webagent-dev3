//! Agent-owned text knowledge files (menus, price lists, policies, FAQs).
//! The owner and appointed agent administrators save and delete; every session of the agent can
//! list, search and read.
use crate::{Call, NativeHost};
use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

#[path = "../knowledge_file_delete/knowledge_file_delete.rs"]
mod knowledge_file_delete;
#[path = "../knowledge_file_get/knowledge_file_get.rs"]
mod knowledge_file_get;
#[path = "../knowledge_file_list/knowledge_file_list.rs"]
mod knowledge_file_list;
#[path = "../knowledge_file_save/knowledge_file_save.rs"]
mod knowledge_file_save;
#[path = "../knowledge_file_search/knowledge_file_search.rs"]
mod knowledge_file_search;

#[must_use]
pub fn owns(name: &str) -> bool {
    TOOLS.contains(&name)
}
/// Tools this module executes; their schemas live in the ability's `tools/<tool>/<tool>.tool.json`.
pub const TOOLS: &[&str] = &[
    "knowledge_file_list",
    "knowledge_file_search",
    "knowledge_file_get",
    "knowledge_file_save",
    "knowledge_file_delete",
];
/// Argument types of this family's tools, checked against their tool.json by the crate test.
pub const ARGUMENT_TYPES: &[webagent_abilities::tool_arguments::ArgumentType] = &[
    webagent_abilities::argument_type!("knowledge_file_delete", knowledge_file_delete::DeleteArgs),
    webagent_abilities::argument_type!("knowledge_file_get", knowledge_file_get::GetArgs),
    webagent_abilities::argument_type!("knowledge_file_save", knowledge_file_save::SaveArgs),
    webagent_abilities::argument_type!("knowledge_file_search", knowledge_file_search::SearchArgs),
];

fn file_id(value: &str) -> Result<String> {
    Some(value)
        .filter(|v| !v.is_empty() && v.len() <= 64 && v.bytes().all(|b| b.is_ascii_hexdigit()))
        .map(str::to_owned)
        .ok_or_else(|| anyhow!("Invalid file ID"))
}
fn summary(file: &Value) -> Value {
    json!({"file_id":file["id"],"name":file["name"],"revision":file["revision"],"bytes":file["content"].as_str().map_or(0,str::len),"updated_at":file["updated_at"]})
}
/// Runs one knowledge file tool in the run's agent plane; writes need an owner or member.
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

/// Whether knowledge files may be changed at capability level `level` (`None`: unreadable):
/// only the `operator` level, held by the agent's owner and appointed agent administrators.
fn writes_allowed(level: Option<&str>) -> bool {
    level == Some("operator")
}

async fn execute_body(
    host: &dyn NativeHost,
    call: Call<'_>,
    name: &str,
    args: &Value,
    cancel: CancellationToken,
) -> Result<Value> {
    let run = host.authorize(call, name, args, &cancel).await?;
    let agent = run["agent_id"]
        .as_str()
        .unwrap_or("shared_default")
        .to_owned();
    let actor = host.actor().to_owned();
    // Writes only for the agent's owner and appointed agent administrators (capability level
    // `operator`), read when the call runs; a plain or app-login member, a visitor and an
    // unreadable level are refused. Reads stay open: the agent answers its users from these files.
    if !crate::is_read(name)
        && !writes_allowed(
            host.capability_level(call.sid, &agent)
                .await
                .ok()
                .as_deref(),
        )
    {
        return Ok(
            json!({"status":"denied","output":"This tool is not available to you in this chat."}),
        );
    }
    let store = host.agent_store(&agent).await?;
    let prefix = format!("agent:{agent}:knowledge:");
    match name {
        "knowledge_file_list" => knowledge_file_list::run(&store, &prefix).await,
        "knowledge_file_search" => knowledge_file_search::run(&store, args, &prefix).await,
        "knowledge_file_get" => knowledge_file_get::run(&store, args, &prefix).await,
        "knowledge_file_save" => {
            knowledge_file_save::run(&store, call, args, &agent, &actor, &prefix).await
        }
        "knowledge_file_delete" => knowledge_file_delete::run(&store, args, &prefix).await,
        _ => bail!("Unknown knowledge file tool"),
    }
}

#[cfg(test)]
#[path = "../../tests/knowledge_files.rs"]
mod tests;
