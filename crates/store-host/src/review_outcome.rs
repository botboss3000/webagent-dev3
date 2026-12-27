//! What a reviewed message used up when it was sent, settled in the transaction of its verdict.
//!
//! Sending a message can answer a chat panel, carry the outcomes of panels closed without a
//! message, and carry the one reminder that work was stopped. With incoming-message review on,
//! the agent may never read that message, so its review record keeps `restores` and a refusal
//! gives them back: `panel` (`key`, the `lifecycle` before the answer), `form` (the request row
//! the answer settles), `notes` (panel notes it carried) and `stop` (it carried the reminder).
//! What an accepted message means to others (the task-list request, the outside agent's form)
//! waits for the acceptance.
use super::{anyhow, json, Result, Store, Value};
use sqlx::{Sqlite, Transaction};
use webagent_chat_host_storage::TaskListStore;
use webagent_person_requests::requests;

async fn document(
    store: &Store,
    tx: &mut Transaction<'_, Sqlite>,
    key: &str,
) -> Result<Option<Value>> {
    sqlx::query_scalar::<_, Vec<u8>>("SELECT value FROM docs WHERE key=?")
        .bind(key)
        .fetch_optional(&mut **tx)
        .await?
        .map(|raw| store.unseal(&raw))
        .transpose()
}

/// Whether the review `record` still waits for its verdict.
pub fn undecided(record: &Value) -> bool {
    matches!(
        record["status"].as_str(),
        Some("pending_review" | "reviewing")
    )
}

/// The message of review `record` was accepted and goes to the agent as message `id` of chat
/// `sid`: its text is a request of the task list, and a form it answers is settled. `automated` says that it is not the person's own words. Returns that
/// form's request row when an outside agent's run asked for it.
pub async fn accepted_in(
    store: &Store,
    tx: &mut Transaction<'_, Sqlite>,
    sid: &str,
    id: &str,
    text: &Value,
    automated: bool,
    record: &Value,
) -> Result<Option<String>> {
    let text = text
        .as_str()
        .map_or_else(|| text.to_string(), str::to_owned);
    store
        .record_message_request(tx, sid, &format!("user:{id}"), &text, automated)
        .await?;
    let Some(row) = record["restores"]["form"].as_str() else {
        return Ok(None);
    };
    let goes_on = requests::form_answered_in(tx, store, row).await?;
    Ok(goes_on.then(|| row.to_owned()))
}

/// Key prefix of the messages one account sent to `agent`, in that account's own records.
pub fn turn_prefix(agent: &str) -> String {
    format!("turn:{agent}:")
}

/// A review that failed through no fault of the message does not use up one of its sender's
/// messages. An answer the model gave but nobody could read stays counted (`answered`): the
/// message itself can cause that, and could otherwise be sent without limit. For the same reason
/// only the agent's `failed_per_day` failures of a person are given back on one day.
pub async fn uncount(store: &Store, record: &Value) -> Result<()> {
    let (Some(id), Some(agent)) = (record["id"].as_str(), record["agent_id"].as_str()) else {
        return Ok(());
    };
    if record["answered"] == true {
        return Ok(());
    }
    let sender = record["run"]["requester_user_id"]
        .as_str()
        .unwrap_or(store.current_user_id());
    let most = webagent_manager::limits::of(record).failed_per_day;
    let sender = store.for_user(sender).await?;
    let prefix = turn_prefix(agent);
    let mut tx = sender.pool.begin().await?;
    // A queued follow-up is counted as `user:<id>`; both forms end the same.
    let removed = sqlx::query("DELETE FROM docs WHERE substr(key,1,?)=? AND substr(key,-?)=?")
        .bind(prefix.len() as i64)
        .bind(&prefix)
        .bind(id.len() as i64 + 1)
        .bind(format!(":{id}"))
        .execute(&mut *tx)
        .await?;
    if removed.rows_affected() == 0 {
        return Ok(());
    }
    let key = format!("turn_failed:{agent}");
    let today = webagent_host_core::now() / 86_400;
    let before = document(&sender, &mut tx, &key).await?.unwrap_or_default();
    let given = match before["day"].as_u64() {
        Some(day) if day == today => before["count"].as_u64().unwrap_or(0),
        _ => 0,
    };
    // Dropped without a commit, the message stays counted.
    if given < u64::from(most) {
        let now = json!({"day":today,"count":given + 1});
        sender.write_document(&mut tx, &key, &now).await?;
        tx.commit().await?;
    }
    Ok(())
}

/// Adds one answered review call to the usage of `agent`
/// (`webagent_storage_host::review_usage`). A failure is only logged: the verdict matters more.
pub async fn used(store: &Store, agent: &str, call: &webagent_manager::ReviewCall<'_>) {
    if let Err(error) = try_used(store, agent, call).await {
        tracing::warn!("A review call is missing from the agent's usage: {error}");
    }
}

async fn try_used(
    store: &Store,
    agent: &str,
    call: &webagent_manager::ReviewCall<'_>,
) -> Result<()> {
    let reported = webagent_usage::reported(call.response);
    let count = |name: &str| reported.as_ref().and_then(|usage| usage[name].as_u64());
    // As `webagent_usage::catalog_calls` estimates what a provider leaves out.
    let sent = (call.sent / 4) as u64;
    let used = webagent_storage_host::review_usage::Used {
        entry: call.entry,
        model: call.model,
        input: count("input_tokens").unwrap_or(sent),
        output: count("output_tokens").unwrap_or(0),
        cost: reported
            .as_ref()
            .and_then(|usage| usage["cost_usd"].as_f64()),
    };
    let agent = store.for_agent(agent).await?;
    let now = i64::try_from(webagent_host_core::now())?;
    webagent_storage_host::review_usage::add(&agent.agent_pool, &used, now).await
}

/// Notes what became of the finished review `record` of a chat in this account, for the agent's
/// owner (`webagent_storage_host::review_outcomes`). The verdict is already saved, so a failure
/// here is only logged.
pub async fn record(store: &Store, record: &Value) {
    if let Err(error) = try_record(store, record).await {
        tracing::warn!("A reviewed message is missing from the owner's list: {error}");
    }
}

async fn try_record(store: &Store, record: &Value) -> Result<()> {
    use webagent_storage_host::review_outcomes::{self, Outcome};
    let text = |name: &str| {
        record[name]
            .as_str()
            .ok_or_else(|| anyhow!("Review without {name}"))
    };
    let status = text("status")?;
    // A verdict without `by` came from the text model: the job has no decision model.
    let not_reviewed = record["not_reviewed"] == true;
    let decided_by = (status != "review_error" && !not_reviewed)
        .then(|| record["by"].as_str().unwrap_or("text"));
    let outcome = Outcome {
        review_id: text("id")?,
        session_id: text("session_id")?,
        owner_id: store.current_user_id(),
        status,
        decided_by,
        confidence: (decided_by == Some("decision"))
            .then(|| record["decision"]["confidence"].as_f64())
            .flatten(),
        failure: record["failure"].as_str(),
        not_reviewed,
    };
    let agent = store.for_agent(text("agent_id")?).await?;
    let keep_days = webagent_manager::limits::of(record).keep_days;
    let now = i64::try_from(webagent_host_core::now())?;
    review_outcomes::record(&agent.agent_pool, &outcome, keep_days, now).await
}

/// The message `id` of review `record` never reaches the agent: gives back what it used up.
pub async fn refused_in(
    store: &Store,
    tx: &mut Transaction<'_, Sqlite>,
    sid: &str,
    id: &str,
    record: &Value,
) -> Result<()> {
    let restores = &record["restores"];
    let form = restores["form"].as_str();
    if let Some(key) = restores["panel"]["key"].as_str() {
        let mut reopened = false;
        if let Some(mut panel) = document(store, tx, key).await? {
            let lifecycle = &panel["artifact"]["lifecycle"];
            // Redrawn by the agent meanwhile, it is a different question and stays as it is.
            if lifecycle["user_state"] == "answered" && lifecycle["message_run_id"] == id {
                let answered = panel["revision"]
                    .as_u64()
                    .ok_or_else(|| anyhow!("Invalid chat panel"))?;
                // Open chats redraw a panel only for a higher revision.
                panel["revision"] = json!(answered + 1);
                panel["artifact"]["lifecycle"] = restores["panel"]["lifecycle"].clone();
                store.write_document(tx, key, &panel).await?;
                sqlx::query(
                    "INSERT INTO events(session_id,kind,payload) VALUES(?,'base_task_artifact',?)",
                )
                .bind(sid)
                .bind(store.encode_user_record(
                    &json!({"kind":"component","id":panel["id"],"revision":answered + 1}),
                )?)
                .execute(&mut **tx)
                .await?;
                if let (Some(row), Some(panel_id)) = (form, panel["id"].as_str()) {
                    let next = requests::form_row(sid, panel_id, answered + 1);
                    requests::form_reopened_in(tx, row, &next).await?;
                }
                reopened = true;
            }
        }
        if let Some(row) = form.filter(|_| !reopened) {
            requests::settle_in(tx, store, row, requests::State::Replaced, &json!({})).await?;
        }
    }
    if let Some(notes) = restores["notes"].as_array().filter(|n| !n.is_empty()) {
        let key = format!("panel_notes:{sid}");
        let mut all = notes.clone();
        if let Some(later) = document(store, tx, &key).await? {
            all.extend(later["notes"].as_array().into_iter().flatten().cloned());
        }
        let skip = all
            .len()
            .saturating_sub(webagent_storage_host::base_task::MAX_PANEL_NOTES);
        store
            .write_document(tx, &key, &json!({"notes":all[skip..]}))
            .await?;
    }
    if restores["stop"] == true {
        let key = format!("session_stopped:{sid}");
        if let Some(mut stop) = document(store, tx, &key).await? {
            stop["delivered"] = json!(false);
            store.write_document(tx, &key, &stop).await?;
        }
    }
    Ok(())
}
