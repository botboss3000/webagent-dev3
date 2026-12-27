//! What became of an agent's reviewed messages, for those who may edit the agent
//! (docs/manager.md, "What the owner sees"). The caller has checked that right.
use super::*;
use crate::store::session::FollowupQueueStoreExt;
use crate::store::Store;
use webagent_accounts_host::AccountsStore;
use webagent_storage_host::review_outcomes::{self, Listed};

/// Refused and failed messages on one page of the list.
const PAGE: usize = 20;
/// Characters of a message the list shows; its chat has the rest.
const SHOWN: usize = 1000;

/// The counts for the days kept, and the refused and failed messages from before row `before`.
pub(crate) async fn list(app: &App, user: &str, agent: &str, before: Option<i64>) -> Result<Value> {
    let store = app.store.for_agent(agent).await?;
    let days = config::incoming(&store, agent)
        .await?
        .limits
        .applied(&webagent_manager::decision_settings::Settings::live())
        .keep_days;
    let since = review_outcomes::kept_since(days, i64::try_from(now())?);
    let counts = review_outcomes::counts(&store.agent_pool, since).await?;
    let limit = i64::try_from(PAGE + 1)?;
    let mut rows = review_outcomes::refused(&store.agent_pool, since, before, limit).await?;
    let more = rows.len() > PAGE;
    rows.truncate(PAGE);
    let next = rows.last().filter(|_| more).map(|row| row.seq);
    let mut messages = Vec::with_capacity(rows.len());
    for row in &rows {
        let mut view = json!({"id":row.seq,"at":row.decided_at,"status":row.status,
            "by":row.decided_by,"confidence":row.confidence,"failure":row.failure,
            "wrong":row.wrong,"message":null});
        match message(app, user, agent, row).await {
            Ok(message) => view["message"] = json!(message),
            Err(error) if crate::shared_chat::is_refusal(&error) => {}
            Err(error) => tracing::warn!("A reviewed message could not be read: {error}"),
        }
        messages.push(view);
    }
    Ok(json!({"days":days,"counts":counts,"messages":messages,"next":next}))
}

/// Notes that refusing the message in `row` was wrong, or takes that back.
pub(crate) async fn mark(
    app: &App,
    user: &str,
    agent: &str,
    row: i64,
    wrong: bool,
) -> Result<bool> {
    let store = app.store.for_agent(agent).await?;
    let now = i64::try_from(now())?;
    review_outcomes::mark(&store.agent_pool, row, user, wrong, now).await
}

/// The message of `row` with its chat and sender, when `user` may read that chat now: asked
/// exactly as when they open it, so a private chat refuses (its own setting, not the agent's).
async fn message(app: &App, user: &str, agent: &str, row: &Listed) -> Result<Option<Value>> {
    let access = crate::shared_chat::resolve(app, &row.session_id, user).await?;
    if access.agent_id != agent {
        return Ok(None);
    }
    let store = app.store.for_user(&access.owner_id).await?;
    let submitted = submitted(&store, row).await?;
    let sender = match submitted["author_id"].as_str() {
        Some(author) => store.user_profile(author).await?,
        None => None,
    };
    let text = submitted["content"].as_str();
    let shown = text.map(|text| text.chars().take(SHOWN).collect::<String>());
    let cut = text.is_some_and(|text| text.chars().nth(SHOWN).is_some());
    Ok(Some(
        json!({"session_id":row.session_id,"text":shown,"cut":cut,
        "sender":sender.map(|profile| profile["display_name"].clone())}),
    ))
}

/// The message as its sender submitted it, from its review record or from the chat's queue; null
/// when neither still has it.
async fn submitted(store: &Store, row: &Listed) -> Result<Value> {
    let key = format!("manager_review:{}", row.review_id);
    if let Some(review) = store.get(&key).await? {
        if review["session_id"] == row.session_id.as_str() {
            return Ok(review["message"].clone());
        }
    }
    let queue = store.followup_queue(&row.session_id).await?;
    let entry = queue["entries"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|entry| entry["id"] == row.review_id.as_str());
    Ok(entry.map_or(Value::Null, |entry| entry["review"]["message"].clone()))
}
