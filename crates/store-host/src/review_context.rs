//! What the incoming-message reviewer sees of the chat before the message it judges.
use super::{anyhow, Result, Store, Value};
use crate::message_admission::ManagerStoreExt;
use crate::participation::ParticipationStoreExt;
use webagent_access::{authority::LiveAccess, Relationship};
use webagent_access_host_storage::{AccessPolicyStore, AccessRepositoryStore};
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

/// Whether a stored membership was added by hand by the owner or an agent administrator (origin `explicit`, or none on
/// records from before origins were kept), not by an app login, a visitor path or leaving.
fn added_by_hand(membership: &Value) -> bool {
    membership["relationship"] == "member"
        && matches!(membership["origin"].as_str(), None | Some("explicit"))
}

/// Whether `access` is the agent's owner or a member added by hand; false when the membership
/// cannot be read.
pub async fn is_staff(store: &Store, agent: &str, access: &LiveAccess) -> bool {
    match access.relationship {
        Relationship::Owner => true,
        Relationship::Member => store
            .agent_membership(&access.principal.user_id, agent)
            .await
            .ok()
            .flatten()
            .is_some_and(|membership| added_by_hand(&membership)),
        _ => false,
    }
}

/// Whether what `person` sends to `agent` is reviewed now: review is on, and they are not staff it
/// leaves out. Somebody whose access cannot be read is reviewed.
pub async fn reviewed(store: &Store, agent: &str, person: &str) -> Result<bool> {
    let settings = webagent_manager::settings::incoming(&store.manager_repository(), agent).await?;
    if !settings.enabled || settings.review_staff {
        return Ok(settings.enabled);
    }
    Ok(match store.live_access(person, agent).await {
        Ok(access) => !is_staff(store, agent, &access).await,
        Err(_) => true,
    })
}

/// Whether the message or run `run` with record `meta` was approved by a review.
pub(crate) async fn approved(store: &Store, run: &str, meta: &Value) -> Result<bool> {
    if meta["reviewed"] == true {
        return Ok(true);
    }
    let review = store.get(&format!("manager_review:{run}")).await?;
    Ok(review
        .is_some_and(|review| review["status"] == "acceptable" && review["not_reviewed"] != true))
}

/// The newest approved visitor messages of chat `sid` and the agent's closing replies, without
/// message `id`, oldest first. What staff wrote counts as approved. What a visitor wrote while
/// review was off does not, nor does the reply to it: nobody checked it.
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
    let session = store.get(&format!("session:{sid}")).await?;
    let agent_id = session
        .as_ref()
        .and_then(|session| session["agent_id"].as_str())
        .unwrap_or("shared_default");
    let mut staff: std::collections::HashMap<String, bool> = std::collections::HashMap::new();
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
        let meta = store
            .get(&format!("message_meta:{run}"))
            .await?
            .unwrap_or_default();
        // Another agent's message or a notice: not the visitor's words, though the reply to it is
        // the agent's.
        let notice = !meta["message_kind"].is_null();
        if (notice && !agent) || meta["not_reviewed"] == true {
            continue;
        }
        if !notice && !approved(store, run, &meta).await? {
            let author = meta["author_id"]
                .as_str()
                .unwrap_or_else(|| store.current_user_id());
            let by_staff = match staff.get(author) {
                Some(known) => *known,
                None => {
                    let known = match store.live_access(author, agent_id).await {
                        Ok(access) => is_staff(store, agent_id, &access).await,
                        Err(_) => false,
                    };
                    staff.insert(author.to_owned(), known);
                    known
                }
            };
            // Passed on although its review failed, staff or not.
            let review = store.get(&format!("manager_review:{run}")).await?;
            if !by_staff || review.is_some_and(|review| review["not_reviewed"] == true) {
                continue;
            }
        }
        if agent {
            // It also answered a queued message that was passed on without a review.
            let run = store.get(&format!("run:{run}")).await?;
            if run.is_some_and(|run| run["read_unreviewed"] == true) {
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

#[cfg(test)]
mod review_skip_tests {
    use super::added_by_hand;
    use serde_json::json;

    #[test]
    /// Only a member the owner added by hand skips review; an app-login member, a visitor
    /// membership, one that left or was removed, and an unknown origin are reviewed.
    fn only_members_added_by_hand_skip_review() {
        assert!(added_by_hand(
            &json!({"relationship":"member","origin":"explicit"})
        ));
        assert!(added_by_hand(&json!({"relationship":"member"})));
        for origin in ["app_login", "visitor", "left", "removed", "share_link"] {
            assert!(
                !added_by_hand(&json!({"relationship":"member","origin":origin})),
                "{origin}"
            );
        }
        assert!(!added_by_hand(
            &json!({"relationship":"caller","origin":"explicit"})
        ));
    }
}
