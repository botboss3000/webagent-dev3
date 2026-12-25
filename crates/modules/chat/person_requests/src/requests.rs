//! Stored requests of outside agents' runs (`docs/outside-agents.md`): one row in
//! `person_requests` for each thing only the person can do, in the chat owner's database.
//!
//! A row waits until the person answers or the question goes away, and then never changes
//! again. Approvals follow the stored run: [`sync_run_in`] is called in every transaction that
//! saves a run, so the decision and the settled row commit together.
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use sqlx::{Sqlite, Transaction};
use webagent_host_core::{digest, now, StoreCore};

/// The `kind` of a tool call that waits for Approve or Deny.
pub const APPROVAL: &str = "approval";
/// How long a settled row is kept, in seconds.
const KEPT: u64 = 30 * 86_400;
/// Settled rows past [`KEPT`] deleted by one insert at most.
const CLEANED: i64 = 200;

/// Where a request stands. Every state but [`State::Waiting`] is final.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Waiting,
    Approved,
    Denied,
    /// The call no longer needs an answer (the person switched the chat to Auto).
    NotNeeded,
    Completed,
    Dismissed,
    /// Another panel took the chat's one slot.
    Replaced,
    Expired,
    /// The run stopped or ended, or its connection ended.
    Cancelled,
}

impl State {
    pub fn name(self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::Approved => "approved",
            Self::Denied => "denied",
            Self::NotNeeded => "not_needed",
            Self::Completed => "completed",
            Self::Dismissed => "dismissed",
            Self::Replaced => "replaced",
            Self::Expired => "expired",
            Self::Cancelled => "cancelled",
        }
    }
}

/// A request to store. `need` is the server's sentence, never the agent's own text.
#[derive(Clone, Copy, Debug)]
pub struct NewRequest<'a> {
    pub id: &'a str,
    pub session_id: &'a str,
    pub run_id: &'a str,
    pub call_id: &'a str,
    pub kind: &'a str,
    /// The run's `outside` record: which connection asked, and in which way.
    pub outside: &'a Value,
    /// When it expires by itself; `None` for approvals, whose run holds their expiry.
    pub expires_at: Option<u64>,
    pub tool: &'a str,
    pub need: &'a str,
}

fn seconds(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

/// Store `request` as waiting, in the caller's transaction; false when its id is already
/// stored (a repeated call), which changes nothing. Old settled rows are cleaned here.
pub async fn open_in(
    tx: &mut Transaction<'_, Sqlite>,
    store: &StoreCore,
    request: &NewRequest<'_>,
) -> Result<bool> {
    let at = now();
    sqlx::query(
        "DELETE FROM person_requests WHERE id IN \
         (SELECT id FROM person_requests WHERE settled_at<? LIMIT ?)",
    )
    .bind(seconds(at.saturating_sub(KEPT)))
    .bind(CLEANED)
    .execute(&mut **tx)
    .await?;
    let text = |field: &str| request.outside[field].as_str().unwrap_or_default();
    let written = sqlx::query(
        "INSERT INTO person_requests(id,session_id,run_id,call_id,connection_id,way,kind,state,\
         created_at,expires_at,value) VALUES(?,?,?,?,?,?,?,'waiting',?,?,?) \
         ON CONFLICT(id) DO NOTHING",
    )
    .bind(request.id)
    .bind(request.session_id)
    .bind(request.run_id)
    .bind(request.call_id)
    .bind(text("connection_id"))
    .bind(text("way"))
    .bind(request.kind)
    .bind(seconds(at))
    .bind(request.expires_at.map(seconds))
    .bind(store.seal(&json!({"tool":request.tool,"need":request.need}))?)
    .execute(&mut **tx)
    .await?;
    Ok(written.rows_affected() == 1)
}

/// End waiting request `id` as `to`, in the caller's transaction. False when it does not wait
/// (any more): someone else was first. `outcome` never holds a secret value.
pub async fn settle_in(
    tx: &mut Transaction<'_, Sqlite>,
    store: &StoreCore,
    id: &str,
    to: State,
    outcome: &Value,
) -> Result<bool> {
    if to == State::Waiting {
        return Err(anyhow!("A request cannot be settled as waiting"));
    }
    let raw: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT value FROM person_requests WHERE id=? AND state='waiting'")
            .bind(id)
            .fetch_optional(&mut **tx)
            .await?;
    let Some(raw) = raw else { return Ok(false) };
    let mut value = store.unseal(&raw)?;
    value["outcome"] = outcome.clone();
    let settled = sqlx::query(
        "UPDATE person_requests SET state=?,settled_at=?,value=? WHERE id=? AND state='waiting'",
    )
    .bind(to.name())
    .bind(seconds(now()))
    .bind(store.seal(&value)?)
    .bind(id)
    .execute(&mut **tx)
    .await?;
    Ok(settled.rows_affected() == 1)
}

fn batch_item<'a>(run: &'a Value, call_id: &str) -> Option<&'a Value> {
    run["batch"]
        .as_array()?
        .iter()
        .find(|item| item["pending"]["call_id"] == call_id)
}

/// How the question about call `call_id` of `run` ended, or `None` while it still waits (also
/// while a changed setting has it checked again).
pub fn approval_outcome(run: &Value, call_id: &str) -> Option<State> {
    // Of several waiting calls one is shown in `pending`, where its decision is written first.
    let shown = Some(&run["pending"]).filter(|pending| pending["call_id"] == call_id);
    if let Some(pending) = shown {
        match pending["decision"].as_str() {
            Some("approve") => return Some(State::Approved),
            Some("deny") if pending["expired"] == true => return Some(State::Expired),
            Some("deny") => return Some(State::Denied),
            _ => {}
        }
    }
    let item = batch_item(run, call_id);
    let call = item.map(|item| &item["pending"]).or(shown);
    if call.is_some_and(|call| call["human_approved"] == true) {
        return Some(State::Approved);
    }
    // A decision an older release took leaves only the refused call's result.
    match item.and_then(|item| item["result"]["error_kind"].as_str()) {
        Some("user_denied" | "repeat_declined") => return Some(State::Denied),
        Some("approval_expired") => return Some(State::Expired),
        _ => {}
    }
    if matches!(
        run["status"].as_str(),
        Some("completed" | "cancelled" | "failed" | "stopped")
    ) {
        return Some(State::Cancelled);
    }
    let state = match item {
        Some(item) => item["state"].as_str(),
        None => shown.and_then(|pending| pending["state"].as_str()),
    };
    match state {
        Some("waiting" | "requested") => None,
        _ => Some(State::NotNeeded),
    }
}

/// The calls of `run` that wait for Approve or Deny.
fn waiting_calls(run: &Value) -> Vec<&Value> {
    if run["status"] != "waiting_approval" {
        return Vec::new();
    }
    match run["batch"].as_array() {
        Some(batch) => batch
            .iter()
            .filter(|item| item["state"] == "waiting")
            .map(|item| &item["pending"])
            .collect(),
        None => vec![&run["pending"]],
    }
}

/// Bring the approval rows of `run` in line with it, in the transaction that saves it. A run
/// that no outside agent started costs one field lookup and no statement.
pub async fn sync_run_in(
    tx: &mut Transaction<'_, Sqlite>,
    store: &StoreCore,
    run: &Value,
) -> Result<()> {
    if !run["outside"].is_object() {
        return Ok(());
    }
    let run_id = run["id"].as_str().ok_or_else(|| anyhow!("Invalid run"))?;
    let rows: Vec<(String, String, String)> =
        sqlx::query_as("SELECT id,call_id,state FROM person_requests WHERE run_id=? AND kind=?")
            .bind(run_id)
            .bind(APPROVAL)
            .fetch_all(&mut **tx)
            .await?;
    let mut waiting = Vec::new();
    for (id, call_id, _) in rows.iter().filter(|row| row.2 == State::Waiting.name()) {
        match approval_outcome(run, call_id) {
            Some(to) => {
                settle_in(tx, store, id, to, &json!({"call":to.name()})).await?;
            }
            None => waiting.push(call_id.as_str()),
        }
    }
    for call in waiting_calls(run) {
        let (Some(call_id), Some(name)) = (call["call_id"].as_str(), call["name"].as_str()) else {
            continue;
        };
        if waiting.contains(&call_id) || approval_outcome(run, call_id).is_some() {
            continue;
        }
        // A call asked about again gets a row of its own beside its settled ones.
        let earlier = rows.iter().filter(|row| row.1 == call_id).count();
        open_in(
            tx,
            store,
            &NewRequest {
                id: &digest(&json!([run_id, call["id"], earlier])),
                session_id: run["session_id"].as_str().unwrap_or_default(),
                run_id,
                call_id,
                kind: APPROVAL,
                outside: &run["outside"],
                expires_at: None,
                tool: name,
                need: &format!("Allow or refuse the use of {name}."),
            },
        )
        .await?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "requests_tests.rs"]
mod tests;
