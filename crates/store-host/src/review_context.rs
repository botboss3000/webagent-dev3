//! What the incoming-message reviewer sees of the chat before the message it judges.
use super::{Result, Store};
use crate::participation::ParticipationStoreExt;
use webagent_manager::incoming_message::{shortened, Earlier, EARLIER_EACH};

/// Rows looked at, newest first: a chat with many refused messages shows less, never costs more.
const ROWS: i64 = 40;

/// The newest visitor messages of chat `sid` the agent may read (approved, or sent while review
/// did not apply) and the agent's closing replies, without message `id`, oldest first.
///
/// Only a run's published reply counts, or the words it left beside a panel it ended with; not
/// what it wrote between tool calls. A forked chat's copied replies carry no such mark and are
/// left out. Other agents' messages, notices and page events are not the visitor's words.
pub async fn earlier(store: &Store, sid: &str, id: &str) -> Result<Vec<Earlier>> {
    let rows = sqlx::query(
        "SELECT seq,id,run_id,role,content,created_at FROM chat WHERE session_id=? AND run_id<>? \
         AND (role='user' OR (role='assistant' AND (terminal_run_id IS NOT NULL OR id LIKE 'working:%:kept:%'))) \
         ORDER BY seq DESC LIMIT ?",
    )
    .bind(sid)
    .bind(id)
    .bind(ROWS)
    .fetch_all(&store.pool)
    .await?;
    let (mut said, mut replies) = (0, 0);
    let mut found = Vec::new();
    for row in &rows {
        if said == EARLIER_EACH {
            break;
        }
        let row = store.chat_rows(std::slice::from_ref(row))?.remove(0);
        let agent = row["role"] == "assistant";
        let text = row["content"].as_str().unwrap_or("");
        if text.trim().is_empty()
            || (agent && replies == EARLIER_EACH)
            || (!agent && webagent_chat::is_page_event(text))
        {
            continue;
        }
        let run = row["run_id"].as_str().unwrap_or("");
        if !store.model_message_allowed(sid, run).await? {
            continue;
        }
        // Passed on without a review, so neither it nor its reply was approved.
        let review = store.get(&format!("manager_review:{run}")).await?;
        if review.is_some_and(|review| review["not_reviewed"] == true) {
            continue;
        }
        if agent {
            // It also answered a queued message that was passed on without a review.
            let run = store.get(&format!("run:{run}")).await?;
            if run.is_some_and(|run| run["read_unreviewed"] == true) {
                continue;
            }
        } else {
            let meta = store.get(&format!("message_meta:{run}")).await?;
            if meta
                .is_some_and(|meta| !meta["message_kind"].is_null() || meta["not_reviewed"] == true)
            {
                continue;
            }
        }
        if agent {
            replies += 1;
        } else {
            said += 1;
        }
        found.push(Earlier {
            agent,
            text: shortened(agent, text),
        });
    }
    found.reverse();
    Ok(found)
}
