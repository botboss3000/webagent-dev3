//! What one person wrote in a chat themselves, apart from what came in as a message of theirs by
//! another way: an automation, an agent, a notice of the app or an outside agent.
use crate::{store::StoreExt, Store};
use webagent_actions::intent::started_by_another;

/// How many of the newest messages are looked at: one person's last words are rarely far back.
const LOOKED_AT: i64 = 12;

/// The number and time (seconds) of the newest message `person` wrote in the chat `sid`, which
/// `store` keeps. A message that still waits in line counts.
///
/// # Errors
/// When a record cannot be read.
pub async fn newest_own_message(
    store: &Store,
    sid: &str,
    person: &str,
) -> anyhow::Result<Option<(i64, u64)>> {
    let rows: Vec<(i64, String, i64)> = sqlx::query_as(
        "SELECT seq,run_id,created_at FROM chat WHERE session_id=? AND role='user' ORDER BY seq DESC LIMIT ?",
    )
    .bind(sid)
    .bind(LOOKED_AT)
    .fetch_all(&store.pool)
    .await?;
    for (seq, id, at) in rows {
        let Some(meta) = store.get(&format!("message_meta:{id}")).await? else {
            continue;
        };
        let own = meta["author_id"] == person
            && meta["message_kind"].is_null()
            && !meta["agent_message"].is_object()
            && meta["answered_through"].is_null();
        if !own {
            continue;
        }
        let run = store.get(&format!("run:{id}")).await?;
        if !run.as_ref().is_some_and(started_by_another) {
            return Ok(Some((seq, u64::try_from(at).unwrap_or(0))));
        }
    }
    Ok(None)
}
