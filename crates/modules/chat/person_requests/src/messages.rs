//! What waits in a direct chat (docs/outside-agents.md) for the outside agent's next answer: what
//! the person types, and notices of work that ended. No model reads the chat, so a row in
//! `outside_messages` names each such message. The text stays in the chat.
use anyhow::Result;
use serde_json::{json, Value};
use sqlx::{Sqlite, SqliteConnection, Transaction};
use webagent_host_core::{now, StoreCore};

use crate::requests::seconds;

/// Messages one answer carries at most; the rest go with the next.
const PER_ANSWER: usize = 20;
/// Characters one answer carries at most. A longer single message still goes, alone.
const CHARACTERS: usize = 8_000;
/// Seconds within which an answer given again carries its messages again. Later, the same name
/// means another question: clients may count their requests from 1 in every session.
const REPEATED: i64 = 120;

/// A message on its way to the outside agent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    pub id: String,
    pub text: String,
    /// Names of the files sent with it.
    pub files: Vec<String>,
    /// A notice of this app, never the person's words.
    pub notice: bool,
    /// The answer to a form that the person filled in inside the outside agent.
    pub through: bool,
}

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

/// Ids of the messages of chat `sid` that no answer carried yet.
pub async fn unread(store: &StoreCore, sid: &str) -> Result<Vec<String>> {
    Ok(sqlx::query_scalar(
        "SELECT message_id FROM outside_messages WHERE session_id=? AND delivered_to IS NULL \
         ORDER BY created_at,rowid",
    )
    .bind(sid)
    .fetch_all(&store.pool)
    .await?)
}

/// The messages that go to the outside agent of chat `sid` with answer `answer` (the digest of
/// its call or status read), oldest first. Each goes with one answer; asked again for the same
/// answer within [`REPEATED`], the same ones come back, and any new ones after them.
pub async fn take(store: &StoreCore, sid: &str, answer: &str) -> Result<Vec<Message>> {
    // Nearly every answer carries none, and then this read is all it costs.
    let any: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM outside_messages WHERE session_id=? \
         AND (delivered_to IS NULL OR (delivered_to=? AND delivered_at>=?)))",
    )
    .bind(sid)
    .bind(answer)
    .bind(seconds(now()) - REPEATED)
    .fetch_one(&store.pool)
    .await?;
    if !any {
        return Ok(Vec::new());
    }
    let mut tx = store.pool.begin_with("BEGIN IMMEDIATE").await?;
    let mut carried = rows(&mut tx, store, sid, Some(answer)).await?;
    let mut taken = Vec::new();
    let mut characters = 0;
    for message in rows(&mut tx, store, sid, None).await? {
        characters += message.text.chars().count();
        if !taken.is_empty() && characters > CHARACTERS {
            break;
        }
        sqlx::query("UPDATE outside_messages SET delivered_to=?,delivered_at=? WHERE message_id=?")
            .bind(answer)
            .bind(seconds(now()))
            .bind(&message.id)
            .execute(&mut *tx)
            .await?;
        taken.push(message);
    }
    tx.commit().await?;
    carried.append(&mut taken);
    Ok(carried)
}

/// The messages of chat `sid` that `answer` carried a moment ago, or with `None` the oldest that wait. The
/// join leaves out a message the person has taken back since.
async fn rows(
    conn: &mut SqliteConnection,
    store: &StoreCore,
    sid: &str,
    answer: Option<&str>,
) -> Result<Vec<Message>> {
    let found: Vec<(String, Vec<u8>, Option<Vec<u8>>, Option<Vec<u8>>)> = sqlx::query_as(
        "SELECT m.message_id,c.content,d.value,n.value FROM outside_messages m \
         JOIN chat c ON c.id='user:'||m.message_id \
         LEFT JOIN docs d ON d.key='message_attachments:'||m.message_id \
         LEFT JOIN docs n ON n.key='message_meta:'||m.message_id \
         WHERE m.session_id=? AND m.delivered_to IS ? \
         AND (m.delivered_to IS NULL OR m.delivered_at>=?) ORDER BY m.created_at,m.rowid LIMIT ?",
    )
    .bind(sid)
    .bind(answer)
    .bind(seconds(now()) - REPEATED)
    .bind(i64::try_from(PER_ANSWER)?)
    .fetch_all(conn)
    .await?;
    found
        .into_iter()
        .map(|(id, content, files, meta)| {
            let files = match files {
                Some(raw) => store.unseal(&raw)?,
                None => json!([]),
            };
            let text = match store.unseal(&content)? {
                Value::String(text) => text,
                other => other.to_string(),
            };
            let meta = meta.map(|raw| store.unseal(&raw)).transpose()?;
            let names = files.as_array().into_iter().flatten();
            Ok(Message {
                id,
                text,
                files: names
                    .filter_map(|file| file["name"].as_str().map(str::to_owned))
                    .collect(),
                notice: meta
                    .as_ref()
                    .is_some_and(|meta| meta["platform_notice"].is_object()),
                through: meta.is_some_and(|meta| meta["answered_through"].is_string()),
            })
        })
        .collect()
}

#[cfg(test)]
#[path = "messages_tests.rs"]
mod tests;
