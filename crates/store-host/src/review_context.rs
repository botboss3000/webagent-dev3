//! What the incoming-message reviewer sees of the chat before the message it judges.
use super::{anyhow, Result, Store, Value};
use crate::participation::ParticipationStoreExt;
use webagent_files_host_storage::AttachmentStoreExt;
use webagent_manager::incoming_message::{shortened, Earlier, EARLIER_EACH};

/// Rows looked at, newest first: a chat with many refused messages shows less, never costs more.
const ROWS: i64 = 40;

/// The pictures of the message `record` reviews, as data URLs. A picture that is not there, or was
/// not sent with this message in this chat, fails the review.
pub async fn pictures(store: &Store, record: &Value) -> Result<Vec<String>> {
    let mut urls = Vec::new();
    for id in record["pictures"].as_array().into_iter().flatten() {
        let unavailable = || anyhow!("Attached picture unavailable");
        let id = id.as_str().ok_or_else(unavailable)?;
        let sent = store.get(&webagent_files::attachment_key(id)).await?;
        let picture = sent
            .filter(|sent| {
                sent["run_id"] == record["id"]
                    && sent["session_id"] == record["session_id"]
                    && sent["preview"] == true
            })
            .ok_or_else(unavailable)?;
        let picture = store.attachment_with_data(picture).await?;
        let data = picture["data"].as_str().filter(|data| !data.is_empty());
        urls.push(format!(
            "data:{};base64,{}",
            picture["media_type"].as_str().ok_or_else(unavailable)?,
            data.ok_or_else(unavailable)?
        ));
    }
    Ok(urls)
}

/// The newest visitor messages of chat `sid` the agent may read (approved, or sent while review
/// did not apply) and the agent's closing replies, without message `id`, oldest first.
///
/// Only a run's published reply counts, or the words it left beside a panel it ended with; not
/// what it wrote between tool calls. A forked chat's copied replies carry no such mark and are
/// left out. Other agents' messages, notices and page events are not the visitor's words.
/// `writer` wrote message `id`; the reviewer gets only the part of the chat they see.
pub async fn earlier(store: &Store, sid: &str, id: &str, writer: &str) -> Result<Vec<Earlier>> {
    let from = crate::participation::first_seq(store, sid, writer).await?;
    let rows = sqlx::query(
        "SELECT seq,id,run_id,role,content,created_at FROM chat WHERE session_id=? AND run_id<>? AND seq>=? \
         AND (role='user' OR (role='assistant' AND (terminal_run_id IS NOT NULL OR id LIKE 'working:%:kept:%'))) \
         ORDER BY seq DESC LIMIT ?",
    )
    .bind(sid)
    .bind(id)
    .bind(from)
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
        // The rows above are already the writer's part, so only the message's own state counts.
        if !store
            .model_message_allowed(sid, run, store.current_user_id())
            .await?
        {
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
