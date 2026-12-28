//! Stored requests of outside agents' runs (`docs/outside-agents.md`): one row in
//! `person_requests` for each thing only the person can do, in the chat owner's database.
//!
//! A row waits until the person answers or the question goes away, and then never changes
//! again. Approvals follow the stored run: [`sync_run_in`] is called in every transaction that
//! saves a run, so the decision and the settled row commit together. A panel, form or help
//! request is stored where it opens and settled where it ends. [`task_view`] reads from the rows
//! where the work an outside agent asked for stands, over all the runs it took.
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use sqlx::{Sqlite, Transaction};
use webagent_host_core::{digest, now, StoreCore};

/// The `kind` of a tool call that waits for Approve or Deny.
pub const APPROVAL: &str = "approval";
/// The `kind` of a form or choice in the chat.
pub const FORM: &str = "form";
/// The `kind` of a request for a team member. It never holds up the outside agent.
pub const HUMAN: &str = "human";
/// How long a panel, form or help request waits, in seconds: as long as an approval does by
/// default (`tools.approval_expiry_seconds`).
const WAITS: u64 = 86_400;
/// How long a run waits for its payer's balance before only a person continues it, in seconds
/// (`webagent_engine::balance_wait::EXPIRY`).
const BALANCE_WAIT: u64 = 86_400;
/// How a request ended that its outside agent took back.
const CANCELLED: &str = "It was cancelled before the person answered.";
/// Runs one piece of work is followed over at most.
const FOLLOWED: usize = 32;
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

    pub fn parse(name: &str) -> Option<Self> {
        [
            Self::Waiting,
            Self::Approved,
            Self::Denied,
            Self::NotNeeded,
            Self::Completed,
            Self::Dismissed,
            Self::Replaced,
            Self::Expired,
            Self::Cancelled,
        ]
        .into_iter()
        .find(|state| state.name() == name)
    }

    /// Whether the person decided it, rather than time, a newer request or the run's end.
    pub fn answered(self) -> bool {
        matches!(
            self,
            Self::Approved | Self::Denied | Self::Completed | Self::Dismissed
        )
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

pub(crate) fn seconds(value: u64) -> i64 {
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
    .bind(store.seal(&json!({"tool":request.tool,"need":request.need,"outside":request.outside}))?)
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

/// End what connection `id` still waits for, because the connection ended. A person's Stop stays:
/// it holds the client, also when it connects again. Returns chat and id of every request that
/// was taken back, earlier ones too, so a caller that was cut off closes the rest on the screen.
pub async fn end_for_connection(store: &StoreCore, id: &str) -> Result<Vec<(String, String)>> {
    let mut tx = store.pool.begin_with("BEGIN IMMEDIATE").await?;
    let waiting: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM person_requests WHERE connection_id=? AND state='waiting' AND kind<>?",
    )
    .bind(id)
    .bind(crate::hold::CONTINUE)
    .fetch_all(&mut *tx)
    .await?;
    let outcome = json!({"text":"The connection of the outside agent ended."});
    for request in waiting {
        settle_in(&mut tx, store, &request, State::Cancelled, &outcome).await?;
    }
    let taken_back = sqlx::query_as(
        "SELECT session_id,id FROM person_requests \
         WHERE connection_id=? AND state='cancelled' AND kind<>? ORDER BY session_id",
    )
    .bind(id)
    .bind(crate::hold::CONTINUE)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(taken_back)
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

/// How the agent learns how its request ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Told {
    /// No outside agent made it: a notice, as in every chat.
    NoRow,
    /// A notice, whose run is then written on the row ([`resumed_in`]).
    ByNotice,
    /// Only the row: a direct call has no model that could read a notice, and cancelled work
    /// does not go on.
    OnRow,
}

/// The `status` of the notice about a request that ended as `to`.
pub(crate) fn told_status(to: State) -> &'static str {
    match to {
        State::Completed => "answered",
        State::Replaced => "replaced",
        _ => "closed",
    }
}

async fn stored(
    tx: &mut Transaction<'_, Sqlite>,
    store: &StoreCore,
    id: &str,
) -> Result<Option<(String, Value)>> {
    let row: Option<(String, Vec<u8>)> =
        sqlx::query_as("SELECT way,value FROM person_requests WHERE id=?")
            .bind(id)
            .fetch_optional(&mut **tx)
            .await?;
    row.map(|(way, raw)| Ok((way, store.unseal(&raw)?)))
        .transpose()
}

/// End what run `run_id` still waits for because its outside agent cancelled the work. The ids
/// of the requests that waited.
pub async fn cancel_waiting(store: &StoreCore, run_id: &str) -> Result<Vec<String>> {
    let mut tx = store.pool.begin_with("BEGIN IMMEDIATE").await?;
    let ids: Vec<String> =
        sqlx::query_scalar("SELECT id FROM person_requests WHERE run_id=? AND state='waiting'")
            .bind(run_id)
            .fetch_all(&mut *tx)
            .await?;
    for id in &ids {
        let outcome = json!({"text":CANCELLED,"cancelled":true});
        settle_in(&mut tx, store, id, State::Cancelled, &outcome).await?;
    }
    tx.commit().await?;
    Ok(ids)
}

/// Whether the outside agent cancelled the work request `id` belongs to: what the person still
/// answers starts nothing for it.
async fn is_cancelled(tx: &mut Transaction<'_, Sqlite>, id: &str) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM person_requests WHERE id=? AND state='cancelled')",
    )
    .bind(id)
    .fetch_one(&mut **tx)
    .await?)
}

/// Settle stored request `id` as `to`; `text` says to the agent how it ended.
pub(crate) async fn end_in(
    tx: &mut Transaction<'_, Sqlite>,
    store: &StoreCore,
    id: &str,
    to: State,
    text: &str,
) -> Result<Told> {
    let Some((way, _)) = stored(tx, store, id).await? else {
        return Ok(Told::NoRow);
    };
    if is_cancelled(tx, id).await? {
        return Ok(Told::OnRow);
    }
    let direct = way == "mcp_tools";
    settle_in(tx, store, id, to, &json!({"text":text,"notice":!direct})).await?;
    Ok(if direct { Told::OnRow } else { Told::ByNotice })
}

/// How stored request `id` ended, in the words of a notice; `None` while it waits.
pub(crate) async fn ended_as(tx: &mut Transaction<'_, Sqlite>, id: &str) -> Result<Option<String>> {
    let state: Option<String> = sqlx::query_scalar("SELECT state FROM person_requests WHERE id=?")
        .bind(id)
        .fetch_optional(&mut **tx)
        .await?;
    Ok(match state.as_deref() {
        None | Some("waiting") => None,
        Some("completed") => Some(told_status(State::Completed).to_owned()),
        Some("replaced") => Some(told_status(State::Replaced).to_owned()),
        Some(_) => Some(told_status(State::Dismissed).to_owned()),
    })
}

async fn stored_run(
    tx: &mut Transaction<'_, Sqlite>,
    store: &StoreCore,
    run_id: &str,
) -> Result<Option<Value>> {
    let raw: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
        .bind(format!("run:{run_id}"))
        .fetch_optional(&mut **tx)
        .await?;
    raw.map(|raw| store.unseal(&raw)).transpose()
}

/// What run `run_id` asks the person for; stored only when an outside agent started the run.
struct Asked<'a> {
    id: &'a str,
    session_id: &'a str,
    run_id: &'a str,
    kind: &'a str,
    need: &'a str,
}

/// Store `asked`. `is_call` finds the tool call that asks by its pending id.
async fn asked_in(
    tx: &mut Transaction<'_, Sqlite>,
    store: &StoreCore,
    asked: Asked<'_>,
    is_call: impl Fn(&Value) -> bool,
) -> Result<()> {
    let Some(run) = stored_run(tx, store, asked.run_id).await? else {
        return Ok(());
    };
    if !run["outside"].is_object() {
        return Ok(());
    }
    let calls = run["batch"].as_array().into_iter().flatten();
    let call = std::iter::once(&run["pending"])
        .chain(calls.map(|item| &item["pending"]))
        .find(|call| call["id"].is_string() && is_call(&call["id"]))
        .unwrap_or(&Value::Null);
    open_in(
        tx,
        store,
        &NewRequest {
            id: asked.id,
            session_id: asked.session_id,
            run_id: asked.run_id,
            call_id: call["call_id"].as_str().unwrap_or_default(),
            kind: asked.kind,
            outside: &run["outside"],
            expires_at: Some(now() + WAITS),
            tool: call["name"].as_str().unwrap_or_default(),
            need: asked.need,
        },
    )
    .await?;
    Ok(())
}

/// Panel `state` was put in the slot of chat `sid`; `subject` names what it is for.
pub(crate) async fn panel_opened_in(
    tx: &mut Transaction<'_, Sqlite>,
    store: &StoreCore,
    sid: &str,
    state: &Value,
    subject: &str,
) -> Result<()> {
    // Access the person takes back in Settings has no run that asks for it.
    let (Some(id), Some(run_id)) = (state["request_id"].as_str(), state["run_id"].as_str()) else {
        return Ok(());
    };
    let (kind, need) = match state["destination"].as_str() {
        Some("credential") => ("credential", format!("Enter the {subject}.")),
        Some("site_allow") => ("site", format!("Allow or refuse the {subject}.")),
        _ => ("git_access", format!("Decide on the {subject}.")),
    };
    let asked = Asked {
        id,
        session_id: sid,
        run_id,
        kind,
        need: &need,
    };
    // The three request tools name a request after its call.
    asked_in(tx, store, asked, |pending| {
        digest(&json!([sid, run_id, pending])) == id
    })
    .await
}

/// The row of form `id` of chat `sid` as shown at `revision`.
pub fn form_row(sid: &str, id: &str, revision: u64) -> String {
    digest(&json!(["form", sid, id, revision]))
}

/// Chat panel `document` was written by call `pending_id` of run `run_id`. A form or choice waits
/// for the person; one it replaces no longer does.
pub async fn form_written_in(
    tx: &mut Transaction<'_, Sqlite>,
    store: &StoreCore,
    run_id: &str,
    pending_id: &str,
    document: &Value,
) -> Result<()> {
    let card = &document["artifact"];
    if card["authority"] != "user_reply" || !card["server_action"].is_null() {
        return Ok(());
    }
    let need = match card["type"].as_str() {
        Some("form") => "Fill in the form in the chat.",
        Some("choice") => "Choose one of the options in the chat.",
        _ => return Ok(()),
    };
    let (Some(sid), Some(id), Some(revision)) = (
        document["session_id"].as_str(),
        document["id"].as_str(),
        document["revision"].as_u64(),
    ) else {
        return Err(anyhow!("Invalid chat panel"));
    };
    if revision > 1 {
        let earlier = form_row(sid, id, revision - 1);
        settle_in(tx, store, &earlier, State::Replaced, &json!({})).await?;
    }
    if card["lifecycle"]["dismissed"] == true || card["lifecycle"]["user_state"].is_string() {
        return Ok(());
    }
    let asked = Asked {
        id: &form_row(sid, id, revision),
        session_id: sid,
        run_id,
        kind: FORM,
        need,
    };
    asked_in(tx, store, asked, |pending| pending == pending_id).await
}

/// The row of the form that `document` answers, when it is an answered chat panel.
pub fn answered_form(document: &Value) -> Option<String> {
    if document["kind"] != "component"
        || document["artifact"]["lifecycle"]["user_state"] != "answered"
    {
        return None;
    }
    // The answer raised the revision by one.
    let shown = document["revision"].as_u64()?.checked_sub(1)?;
    Some(form_row(
        document["session_id"].as_str()?,
        document["id"].as_str()?,
        shown,
    ))
}

/// The answer to form `row` is written in the caller's transaction, as the person's message.
/// True when an outside agent's run asked for it: the run that reads the message goes on for
/// that agent ([`resumed_in`]).
pub async fn form_answered_in(
    tx: &mut Transaction<'_, Sqlite>,
    store: &StoreCore,
    row: &str,
) -> Result<bool> {
    let Some((way, _)) = stored(tx, store, row).await? else {
        return Ok(false);
    };
    if is_cancelled(tx, row).await? {
        return Ok(false);
    }
    let direct = way == "mcp_tools";
    let outcome = json!({"text":"The person answered.","notice":!direct});
    settle_in(tx, store, row, State::Completed, &outcome).await?;
    Ok(!direct)
}

/// The message that answered form `row` never reached the agent and the panel is open again, shown
/// at the revision of `shown`: the request waits on under that id. One that ended stays ended.
pub async fn form_reopened_in(
    tx: &mut Transaction<'_, Sqlite>,
    row: &str,
    shown: &str,
) -> Result<()> {
    sqlx::query("UPDATE person_requests SET id=? WHERE id=? AND state='waiting'")
        .bind(shown)
        .bind(row)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// Call `pending_id` of run `run_id` asked for a team member as help request `help` of chat `sid`.
pub async fn help_asked_in(
    tx: &mut Transaction<'_, Sqlite>,
    store: &StoreCore,
    sid: &str,
    run_id: &str,
    pending_id: &str,
    help: &str,
) -> Result<()> {
    let asked = Asked {
        id: &help_row(help),
        session_id: sid,
        run_id,
        kind: HUMAN,
        need: "A team member joins the chat.",
    };
    asked_in(tx, store, asked, |pending| pending == pending_id).await
}

/// The row of help request `help`.
pub fn help_row(help: &str) -> String {
    digest(&json!(["human", help]))
}

/// The `outside` record of the run that made request `row`, for a run that goes on from it.
/// `None` for a direct call and for cancelled work: whatever starts there is not that agent's.
pub async fn outside_of(
    tx: &mut Transaction<'_, Sqlite>,
    store: &StoreCore,
    row: &str,
) -> Result<Option<Value>> {
    if is_cancelled(tx, row).await? {
        return Ok(None);
    }
    Ok(stored(tx, store, row)
        .await?
        .filter(|(way, _)| way != "mcp_tools")
        .map(|(_, value)| value["outside"].clone())
        .filter(Value::is_object))
}

/// Run `run_id` received the answer to request `row`; the first run stands.
pub async fn resumed_in(tx: &mut Transaction<'_, Sqlite>, row: &str, run_id: &str) -> Result<()> {
    sqlx::query("UPDATE person_requests SET resume_run_id=? WHERE id=? AND resume_run_id IS NULL")
        .bind(run_id)
        .bind(row)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// Where the work of one run of an outside agent stands.
#[derive(Clone, Debug, PartialEq)]
pub enum TaskView {
    /// The person has to do this first.
    NeedsPerson(Waiting),
    Working,
    /// The run was stopped or paused and goes on only when a person resumes it.
    Stopped {
        run: Value,
    },
    /// The run whose end and reply are the answer, and how the last request of a direct call
    /// ended.
    Finished {
        run: Value,
        outcome: Option<Value>,
    },
}

/// A request that waits for the person.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Waiting {
    pub id: String,
    pub kind: String,
    pub need: String,
    /// `None` for an approval, whose run holds its expiry.
    pub expires_at: Option<i64>,
}

/// One stored request and what it belongs to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stored {
    pub session_id: String,
    pub run_id: String,
    pub connection_id: String,
    pub state: State,
    pub request: Waiting,
}

async fn row(store: &StoreCore, id: &str) -> Result<Option<Stored>> {
    type Row = (String, String, String, String, String, Option<i64>, Vec<u8>);
    let row: Option<Row> = sqlx::query_as(
        "SELECT session_id,run_id,connection_id,state,kind,expires_at,value \
         FROM person_requests WHERE id=?",
    )
    .bind(id)
    .fetch_optional(&store.pool)
    .await?;
    let Some((session_id, run_id, connection_id, state, kind, expires_at, value)) = row else {
        return Ok(None);
    };
    Ok(Some(Stored {
        session_id,
        run_id,
        connection_id,
        state: State::parse(&state).ok_or_else(|| anyhow!("Unknown state of a request"))?,
        request: Waiting {
            id: id.to_owned(),
            kind,
            need: store.unseal(&value)?["need"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            expires_at,
        },
    }))
}

/// Request `id` as it stands now; `None` when there is no such request.
pub async fn look_up(store: &StoreCore, id: &str) -> Result<Option<Stored>> {
    match row(store, id).await? {
        Some(found) if found.state == State::Waiting => {
            reconcile(store, &found.run_id).await?;
            row(store, id).await
        }
        found => Ok(found),
    }
}

/// The newest request that still waits in chat `session_id`.
pub async fn waiting_in(store: &StoreCore, session_id: &str) -> Result<Option<Waiting>> {
    let ids: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM person_requests WHERE session_id=? AND state='waiting' \
         ORDER BY created_at DESC,rowid DESC",
    )
    .bind(session_id)
    .fetch_all(&store.pool)
    .await?;
    for id in ids {
        // Looking it up first settles what the run or the clock has already decided.
        if let Some(found) = look_up(store, &id).await? {
            if found.state == State::Waiting {
                return Ok(Some(found.request));
            }
        }
    }
    Ok(None)
}

/// Settle what the stored run or the clock has already decided about the waiting requests of
/// run `run_id`: an approval an older release decided, a panel nobody answered in time.
async fn reconcile(store: &StoreCore, run_id: &str) -> Result<()> {
    let mut tx = store.pool.begin_with("BEGIN IMMEDIATE").await?;
    if let Some(run) = stored_run(&mut tx, store, run_id).await? {
        sync_run_in(&mut tx, store, &run).await?;
    }
    let late: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM person_requests WHERE run_id=? AND state='waiting' AND expires_at<=?",
    )
    .bind(run_id)
    .bind(seconds(now()))
    .fetch_all(&mut *tx)
    .await?;
    for id in late {
        settle_in(&mut tx, store, &id, State::Expired, &json!({})).await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Where the work that run `run_id` started stands, followed over the runs that went on after
/// the person answered; `None` when there is no such run.
pub async fn task_view(store: &StoreCore, run_id: &str) -> Result<Option<TaskView>> {
    Ok(followed(store, run_id).await?.1)
}

/// [`task_view`] with the last run it arrived at. No view when that run is not stored: it was
/// removed, or its message still waits for its turn or its review.
pub async fn followed(store: &StoreCore, run_id: &str) -> Result<(String, Option<TaskView>)> {
    let mut run_id = run_id.to_owned();
    for _ in 0..FOLLOWED {
        match one_run(store, &run_id).await? {
            None => return Ok((run_id, None)),
            Some(Step::At(view)) => return Ok((run_id, Some(view))),
            Some(Step::Next(next)) => run_id = next,
        }
    }
    Ok((run_id, Some(TaskView::Working)))
}

/// Whether `run` was stopped or paused without a time or a cause after which it goes on by
/// itself (a usage limit that resets, an engine part that comes back, a payer's balance within
/// its 24 hours).
fn halted(run: &Value) -> bool {
    match run["status"].as_str() {
        Some("stopped") => true,
        Some("paused") => {
            let mark = &run["balance_wait"];
            let since = mark["since"].as_u64().filter(|_| mark["resumed"] != true);
            let balance = since.is_some_and(|since| now().saturating_sub(since) < BALANCE_WAIT);
            run["limit_wait"].is_null() && run["component_pause"].is_null() && !balance
        }
        _ => false,
    }
}

enum Step {
    At(TaskView),
    Next(String),
}

async fn one_run(store: &StoreCore, run_id: &str) -> Result<Option<Step>> {
    let waits: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM person_requests WHERE run_id=? AND state='waiting'",
    )
    .bind(run_id)
    .fetch_one(&store.pool)
    .await?;
    if waits > 0 {
        reconcile(store, run_id).await?;
    }
    // The run and its rows as of one moment.
    let mut tx = store.pool.begin().await?;
    let Some(run) = stored_run(&mut tx, store, run_id).await? else {
        return Ok(None);
    };
    let waiting: Option<(String, String, Option<i64>, Vec<u8>)> = sqlx::query_as(
        "SELECT id,kind,expires_at,value FROM person_requests WHERE run_id=? AND state='waiting' \
         AND kind NOT IN ('human','continue') ORDER BY rowid LIMIT 1",
    )
    .bind(run_id)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some((id, kind, expires_at, value)) = waiting {
        let need = store.unseal(&value)?["need"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        return Ok(Some(Step::At(TaskView::NeedsPerson(Waiting {
            id,
            kind,
            need,
            expires_at,
        }))));
    }
    if halted(&run) {
        return Ok(Some(Step::At(TaskView::Stopped { run })));
    }
    if !matches!(
        run["status"].as_str(),
        Some("completed" | "cancelled" | "failed")
    ) {
        return Ok(Some(Step::At(TaskView::Working)));
    }
    // An approval is decided inside its own run, and a team member's help holds nothing up.
    let last: Option<(Option<String>, i64, Vec<u8>)> = sqlx::query_as(
        "SELECT resume_run_id,settled_at,value FROM person_requests WHERE run_id=? \
         AND settled_at IS NOT NULL AND kind NOT IN ('approval','human','continue') \
         ORDER BY settled_at DESC,rowid DESC LIMIT 1",
    )
    .bind(run_id)
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;
    let mut outcome = None;
    if let Some((resumed, settled_at, value)) = last {
        match resumed {
            Some(next) if next != run_id => return Ok(Some(Step::Next(next))),
            // The person answered while this run still went on: its own reply is the answer.
            Some(_) => {}
            None => {
                let ended = store.unseal(&value)?["outcome"].clone();
                // The notice still has to start a run. One that never does (the chat was closed,
                // the queue emptied) does not keep the caller waiting for ever.
                if ended["notice"] == true && settled_at > seconds(now().saturating_sub(WAITS)) {
                    return Ok(Some(Step::At(TaskView::Working)));
                }
                outcome = ended["text"].is_string().then_some(ended);
            }
        }
    }
    Ok(Some(Step::At(TaskView::Finished { run, outcome })))
}

#[cfg(test)]
#[path = "requests_tests.rs"]
mod tests;
