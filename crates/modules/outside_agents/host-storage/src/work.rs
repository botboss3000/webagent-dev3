//! Whether a run of an outside agent may go on, and whose work a chat holds.
use crate::still_open;
use anyhow::Result;
use serde_json::{json, Value};
use sqlx::{Sqlite, Transaction};
use webagent_outside_agents::{Connection, Standing, Way};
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

/// The label of chat `chat` names the connection of its newest ask or call, so that what follows
/// after a renewal goes on for the connection in use. False when it did already. An ordinary
/// write of the chat never changes the label, so the row is written directly; after the commit
/// the caller drops the chat from its context cache.
pub async fn move_label(
    store: &StorageStore,
    tx: &mut Transaction<'_, Sqlite>,
    chat: &str,
    connection: &Connection,
) -> Result<bool> {
    let key = format!("session:{chat}");
    let raw: Vec<u8> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
        .bind(&key)
        .fetch_one(&mut **tx)
        .await?;
    let mut session = store.unseal(&raw)?;
    let label = &mut session["outside_agent"];
    if label["connection_id"] == connection.id.as_str() {
        return Ok(false);
    }
    label["connection_id"] = json!(connection.id);
    sqlx::query("UPDATE docs SET value=? WHERE key=?")
        .bind(store.encode_user_record(&session)?)
        .bind(&key)
        .execute(&mut **tx)
        .await?;
    Ok(true)
}
