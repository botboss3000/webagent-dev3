//! What waits in a direct chat (docs/outside-agents.md) for the outside agent's next answer: no
//! model reads the chat, so a row in `outside_messages` names each such message. The text stays
//! in the chat.
use anyhow::Result;
use serde_json::Value;
use sqlx::{Sqlite, Transaction};
use webagent_host_core::now;

use crate::requests::seconds;

/// Whether chat record `session` belongs to an outside agent that uses the tools itself.
pub fn direct(session: &Value) -> bool {
    session["outside_agent"]["way"] == "mcp_tools"
}

/// Message `id`, stored in the caller's transaction, waits for the outside agent of chat `sid`.
pub async fn typed_in(tx: &mut Transaction<'_, Sqlite>, sid: &str, id: &str) -> Result<()> {
    sqlx::query("INSERT INTO outside_messages(message_id,session_id,created_at) VALUES(?,?,?)")
        .bind(id)
        .bind(sid)
        .bind(seconds(now()))
        .execute(&mut **tx)
        .await?;
    Ok(())
}
