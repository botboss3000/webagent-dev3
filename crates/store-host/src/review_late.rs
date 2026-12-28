//! Messages that waited in a chat's queue while their agent's message review was switched on.
//! They were admitted unreviewed, so they are withheld when their turn comes and the person is
//! asked to send them again (docs/manager.md "Lifecycle").
use super::{json, Result, Store, Value};
use crate::followup_queue::FollowupQueueStoreExt;
use crate::session::SessionMessagingStoreExt;
use crate::{review_context, review_outcome};
use std::collections::HashSet;
use webagent_chat_host_storage::TaskListStore;

/// On the run of a message that would have been reviewed had review been on.
pub const MARK: &str = "review_was_off";
const NOTICE: &str =
    "This assistant now checks messages before it reads them. Send this message again.";

/// Whether the message that starts `run` has to be withheld now.
async fn due(store: &Store, run: &Value) -> Result<bool> {
    if run[MARK] != true {
        return Ok(false);
    }
    let (Some(agent), Some(person)) = (run["agent_id"].as_str(), run["requester_user_id"].as_str())
    else {
        return Ok(true);
    };
    review_context::reviewed(store, agent, person).await
}

/// The review record of a withheld message: a review that failed.
pub(crate) fn record(id: &str, sid: &str, run: &Value) -> Value {
    json!({"id":id,"session_id":sid,"agent_id":run["agent_id"],"status":"review_error",
        "verdict":null,"error":NOTICE,"run":{"requester_user_id":run["requester_user_id"]},
        "created_at":webagent_host_core::now()})
}

/// Withholds the waiting follow-ups of chat `sid` that have to be. Returns the ids of the marked
/// ones that may go on; one that is not among them was not looked at.
pub(crate) async fn withhold_followups(store: &Store, sid: &str) -> Result<HashSet<String>> {
    let queue = store.followup_queue(sid).await?;
    let mut cleared = HashSet::new();
    for entry in queue["entries"].as_array().into_iter().flatten() {
        let Some(id) = entry["id"].as_str().filter(|_| waits(entry)) else {
            continue;
        };
        if due(store, &entry["template"]).await? {
            withhold_followup(store, sid, id, entry).await?;
        } else {
            cleared.insert(id.to_owned());
        }
    }
    Ok(cleared)
}

/// Whether `entry` waits unreviewed for its delivery.
pub(crate) fn waits(entry: &Value) -> bool {
    entry["template"][MARK] == true && matches!(entry["status"].as_str(), Some("pending" | "held"))
}

async fn withhold_followup(store: &Store, sid: &str, id: &str, seen: &Value) -> Result<()> {
    let review = record(id, sid, &seen["template"]);
    let mut tx = store.pool.begin().await?;
    store.queue_reserve(&mut tx, sid).await?;
    let mut queue = store.queue_read_tx(&mut tx, sid).await?;
    let Some(entry) = queue["entries"]
        .as_array_mut()
        .into_iter()
        .flatten()
        .find(|entry| entry["id"] == id && entry["revision"] == seen["revision"] && waits(entry))
    else {
        return Ok(());
    };
    entry["revision"] = json!(entry["revision"].as_u64().unwrap_or(0) + 1);
    entry["status"] = json!("rejected");
    entry["review_status"] = json!("review_error");
    entry["review"] = review.clone();
    store.legacy_message_meta(&mut tx, entry, false).await?;
    store.stage_refused_notice(&mut tx, sid, entry).await?;
    store
        .forget_task_request(&mut tx, sid, &format!("user:{id}"))
        .await?;
    store.queue_write_tx(&mut tx, &mut queue).await?;
    tx.commit().await?;
    uncount(store, &review).await;
    Ok(())
}

/// Gives the withheld message back to its sender's message limit.
pub(crate) async fn uncount(store: &Store, review: &Value) {
    if let Err(error) = review_outcome::uncount(store, review).await {
        tracing::warn!("A withheld message still counts toward its sender's limit: {error}");
    }
}

/// The run an item of a shared chat's queue starts, when it is marked.
pub(crate) fn marked_run(item: &Value) -> Option<&Value> {
    item["docs"]
        .as_array()?
        .iter()
        .filter(|pair| pair[0].as_str().is_some_and(|key| key.starts_with("run:")))
        .map(|pair| &pair[1])
        .find(|run| run[MARK] == true)
}

/// The marked run at the head of shared chat `sid`'s queue, and whether it is withheld.
pub(crate) async fn head(store: &Store, sid: &str) -> Result<Option<(Value, bool)>> {
    let session = store.get(&format!("session:{sid}")).await?;
    let session = session.unwrap_or_default();
    let Some(run) = marked_run(&session["message_queue"][0]) else {
        return Ok(None);
    };
    Ok(Some((run["id"].clone(), due(store, run).await?)))
}
