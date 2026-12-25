//! Whether a run of an outside agent may go on.
use crate::still_open;
use anyhow::Result;
use serde_json::Value;
use webagent_outside_agents::{Standing, Way};
use webagent_storage_host::StorageStore;

/// Whether the outside agent behind `run` may still have it done for `user`. The connection
/// answers for the account, both switches, its own agent and the level; what it was made for
/// must also be what the run is: an ask or a direct call stays on the agent, the way and the
/// line of chat `session`. Work caused elsewhere (`child`) may run on another agent and in
/// another chat of the same person.
pub async fn allowed(
    store: &StorageStore,
    user: &str,
    run: &Value,
    session: &Value,
    now: i64,
) -> Result<bool> {
    let outside = &run["outside"];
    let Some(id) = outside["connection_id"].as_str() else {
        return Ok(false);
    };
    let Standing::Open(connection) = still_open(store, id, now).await? else {
        return Ok(false);
    };
    let way = connection.way;
    if connection.user_id != user || outside["way"] != way.as_str() {
        return Ok(false);
    }
    let kind = outside["kind"].as_str();
    let fits = match kind {
        Some("child") => return Ok(true),
        Some("ask") => way != Way::McpTools,
        Some("call") => way == Way::McpTools,
        _ => false,
    };
    let label = &session["outside_agent"];
    Ok(fits
        && run["agent_id"].as_str().unwrap_or("shared_default") == connection.agent_id
        && label["way"] == way.as_str()
        && label["line_id"] == connection.line_id.as_str())
}
