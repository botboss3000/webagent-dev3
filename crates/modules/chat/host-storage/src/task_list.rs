//! Session task list storage: the current list under `base_tasks:{sid}` and every revision
//! under `base_tasks:{sid}:r{revision}`, each an encrypted, compressed user record carrying
//! its `session_id`, so the session's deletion erases them. Writes, the agent's and the
//! user's, are revision-fenced and a retried request returns its first result through its
//! receipt. The user's changes wait in the current document until the agent receives them.
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use sqlx::Row;
use webagent_storage_host::StorageStore;

/// Encoded size limit of one list revision.
const MAX_LIST_BYTES: usize = 64 * 1024;
/// The user's changes the current document keeps for the agent; older ones drop first.
const MAX_USER_CHANGES: usize = 20;
/// Revisions one history read returns, newest first.
const HISTORY_LIMIT: i64 = 100;

fn list_key(sid: &str) -> Result<String> {
    if sid.is_empty()
        || sid.len() > 128
        || !sid.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    {
        return Err(anyhow!("Invalid task list session"));
    }
    Ok(format!("base_tasks:{sid}"))
}

/// Session `sid`'s counted user requests (`u1`, `u2`, ...), the task gate's input. Not
/// revisioned with the list, so a new message never makes the agent's write stale.
fn requests_key(sid: &str) -> Result<String> {
    Ok(format!("{}:labels", list_key(sid)?))
}

/// The requests record in `tx`, or an empty one.
async fn requests_in(
    store: &StorageStore,
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    sid: &str,
) -> Result<webagent_chat::task_list::Requests> {
    let raw = sqlx::query_scalar::<_, Vec<u8>>("SELECT value FROM docs WHERE key=?")
        .bind(requests_key(sid)?)
        .fetch_optional(&mut **tx)
        .await?;
    match raw.map(|raw| store.unseal(&raw)).transpose()? {
        Some(document) if document["session_id"] == sid => {
            Ok(serde_json::from_value(document["requests"].clone())?)
        }
        _ => Ok(webagent_chat::task_list::Requests::default()),
    }
}

/// The current task list in `tx`: its document (null before the first write) and list.
async fn list_in(
    store: &StorageStore,
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    sid: &str,
) -> Result<(Value, webagent_chat::task_list::List)> {
    let document = sqlx::query_scalar::<_, Vec<u8>>("SELECT value FROM docs WHERE key=?")
        .bind(list_key(sid)?)
        .fetch_optional(&mut **tx)
        .await?
        .map(|raw| store.unseal(&raw))
        .transpose()?
        .filter(|document| document["session_id"] == sid)
        .unwrap_or(Value::Null);
    let list = if document.is_null() {
        webagent_chat::task_list::List::default()
    } else {
        serde_json::from_value(document["list"].clone())?
    };
    Ok((document, list))
}

/// `list` as the unrun list writes of the same model step leave it; one that would be refused
/// counts as not made.
fn judged_list(
    list: &webagent_chat::task_list::List,
    requests: &webagent_chat::task_list::Requests,
    batch_writes: &[Value],
) -> webagent_chat::task_list::List {
    let mut judged = list.clone();
    for arguments in batch_writes {
        let mut write = arguments.clone();
        if let Some(fields) = write.as_object_mut() {
            for key in ["expected_revision", "fold_earlier", "fold_focus"] {
                fields.remove(key);
            }
        }
        let applied = serde_json::from_value::<webagent_chat::task_list::Write>(write)
            .ok()
            .and_then(|write| {
                webagent_chat::task_list::apply(&judged, write, webagent_host_core::now()).ok()
            })
            .filter(|(next, _)| {
                webagent_chat::task_list::unknown_requests(&judged, next, requests).is_empty()
            });
        if let Some((next, _)) = applied {
            judged = next;
        }
    }
    judged
}

/// The write that files `list`'s unfiled requests, or `None` when there are none.
fn filing(
    list: &webagent_chat::task_list::List,
    requests: &webagent_chat::task_list::Requests,
    every_tool: bool,
) -> Option<webagent_chat::task_list::Write> {
    match webagent_chat::task_list::gate(list, requests, every_tool) {
        webagent_chat::task_list::Gate::Pass => None,
        webagent_chat::task_list::Gate::File(write) => Some(write),
    }
}

/// The revision the task gate already filed under receipt `key`, for a retried call.
async fn gate_receipt(
    store: &StorageStore,
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    key: &str,
) -> Result<Option<u64>> {
    let raw = sqlx::query_scalar::<_, Vec<u8>>("SELECT value FROM docs WHERE key=?")
        .bind(key)
        .fetch_optional(&mut **tx)
        .await?;
    let receipt = raw.map(|raw| store.unseal(&raw)).transpose()?;
    Ok(receipt.map(|receipt| receipt["revision"].as_u64().unwrap_or(0)))
}

/// What the task gate did with one call.
pub enum TaskGate {
    Pass,
    /// It filed the unfiled requests (this revision) and the call goes ahead.
    Filed(u64),
}

/// The call the task gate judges.
struct Gated<'a> {
    sid: &'a str,
    rid: &'a str,
    generation: &'a str,
    receipt_key: &'a str,
}

/// Files the session's unfiled requests for the task gate. A run that lost its authority
/// (`base_run_fence`) is reported in `refused`; every other error is bookkeeping.
async fn file_unfiled(
    store: &StorageStore,
    gated: Gated<'_>,
    batch_writes: &[Value],
    every_tool: bool,
    refused: &mut Option<anyhow::Error>,
) -> Result<TaskGate> {
    let Gated {
        sid,
        rid,
        generation,
        receipt_key,
    } = gated;
    // Usually there is nothing to file: an ordinary read finds that out without the
    // account's write lock. What it finds is judged again under the lock.
    let mut read = store.pool.begin().await?;
    if let Some(revision) = gate_receipt(store, &mut read, receipt_key).await? {
        return Ok(TaskGate::Filed(revision));
    }
    let (_, list) = list_in(store, &mut read, sid).await?;
    let requests = requests_in(store, &mut read, sid).await?;
    read.commit().await?;
    let judged = judged_list(&list, &requests, batch_writes);
    if filing(&judged, &requests, every_tool).is_none() {
        return Ok(TaskGate::Pass);
    }
    let _guard = store.context_gate.write().await;
    // Read-then-write: take the write lock first, so a concurrent writer makes this wait
    // (busy_timeout) instead of failing with 'database is locked'.
    let mut tx = store.pool.begin_with("BEGIN IMMEDIATE").await?;
    if let Some(revision) = gate_receipt(store, &mut tx, receipt_key).await? {
        return Ok(TaskGate::Filed(revision));
    }
    let (_, list) = list_in(store, &mut tx, sid).await?;
    let requests = requests_in(store, &mut tx, sid).await?;
    let judged = judged_list(&list, &requests, batch_writes);
    // The filing is judged on the list as this step's unrun writes leave it, but saved on
    // the stored list. When the filing does not fit the stored list, it is judged on that
    // list alone. Filing is bookkeeping: a filing the rules still refuse is skipped and the
    // call runs.
    let now = webagent_host_core::now();
    let filed = filing(&judged, &requests, every_tool);
    // A filing into a section this step's own write is about to open waits for it: the
    // next covered call files the request there once the section exists (session
    // b380d1b6), rather than on an older section of the stored list.
    if filed
        .as_ref()
        .and_then(|write| write.section.id.as_deref())
        .is_some_and(|id| webagent_chat::task_list::section(&list, id).is_none())
    {
        tx.commit().await?;
        return Ok(TaskGate::Pass);
    }
    let applied = filed.map(|write| {
        webagent_chat::task_list::apply(&list, write, now).or_else(|first| {
            match filing(&list, &requests, every_tool) {
                Some(write) => webagent_chat::task_list::apply(&list, write, now),
                None => Err(first),
            }
        })
    });
    let (next, changes) = match applied {
        None => {
            tx.commit().await?;
            return Ok(TaskGate::Pass);
        }
        Some(Ok(applied)) => applied,
        Some(Err(error)) => {
            tracing::warn!(session = sid, run = rid, %error, "task gate filing skipped");
            tx.commit().await?;
            return Ok(TaskGate::Pass);
        }
    };
    if let Err(error) = store
        .base_run_fence(&mut tx, sid, rid, None, Some(generation))
        .await
    {
        *refused = Some(error);
        return Ok(TaskGate::Pass);
    }
    let marks = webagent_chat::task_list::marks(&list, &next);
    let output = task_list_commit(
        store,
        &mut tx,
        sid,
        list.revision,
        json!({"gate":rid}),
        &serde_json::to_value(&next)?,
        &json!(changes),
        &marks,
    )
    .await?;
    let revision = output["revision"].as_u64().unwrap_or(0);
    sqlx::query("INSERT INTO docs(key,value) VALUES(?,?)")
        .bind(receipt_key)
        .bind(store.encode_user_record(&json!({"revision":revision}))?)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(TaskGate::Filed(revision))
}

/// Whether stored user messages become task gate requests: on in the app. Runtime test
/// fixtures switch it off because most tests count list revisions exactly, and an unfiled
/// request makes the gate or the turn end write one.
pub static RECORD_MESSAGE_REQUESTS: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(true);

/// Write the next revision inside `tx`: the current document and its history copy, the
/// user's waiting changes carried forward (with this one when `by` is the user), and an
/// event so open chats re-read the session.
#[allow(clippy::too_many_arguments)] // One transaction's inputs, passed as the callers hold them.
async fn task_list_commit(
    store: &StorageStore,
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    sid: &str,
    expected_revision: u64,
    by: Value,
    list: &Value,
    changes: &Value,
    marks: &Value,
) -> Result<Value> {
    let key = list_key(sid)?;
    let revision = expected_revision
        .checked_add(1)
        .filter(|next| list["revision"] == json!(next))
        .ok_or_else(|| anyhow!("Task list revision does not follow the expected one"))?;
    let stored = sqlx::query_scalar::<_, Vec<u8>>("SELECT value FROM docs WHERE key=?")
        .bind(&key)
        .fetch_optional(&mut **tx)
        .await?
        .map(|raw| store.unseal(&raw))
        .transpose()?
        .unwrap_or(Value::Null);
    let current = stored["revision"].as_u64().unwrap_or(0);
    if current != expected_revision {
        return Err(anyhow!(
            "The task list changed (now revision {current}); read it and write again"
        ));
    }
    // A cited or set-aside label must name a counted request.
    let before: webagent_chat::task_list::List = if stored.is_null() {
        webagent_chat::task_list::List::default()
    } else {
        serde_json::from_value(stored["list"].clone())?
    };
    let mut after: webagent_chat::task_list::List = serde_json::from_value(list.clone())?;
    let requests = requests_in(store, tx, sid).await?;
    let unknown = webagent_chat::task_list::unknown_requests(&before, &after, &requests);
    if !unknown.is_empty() {
        return Err(anyhow!(
            "No request {}: cite only the u-labels the task list names",
            unknown.join(", ")
        ));
    }
    let mut waiting = stored["user_changes"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    // The user's changes, and a section the task gate opened, reach the agent once each.
    if by == "user" {
        waiting.push(json!({"revision":revision,"changes":changes}));
    } else if by["gate"].is_string() {
        waiting.push(json!({"revision":revision,"changes":changes,"by":"gate"}));
    }
    let skip = waiting.len().saturating_sub(MAX_USER_CHANGES);
    let waiting: Vec<Value> = waiting.into_iter().skip(skip).collect();
    let updated_at = webagent_host_core::now();
    // The chat position the revision was made at: Fork and Undo take the list as it stood
    // at their point (see `task_list_rewind`).
    let at_seq: i64 =
        sqlx::query_scalar("SELECT COALESCE(MAX(seq),0) FROM chat WHERE session_id=?")
            .bind(sid)
            .fetch_one(&mut **tx)
            .await?;
    let mut history = json!({"schema_version":1,"session_id":sid,"revision":revision,
            "updated_by":by,"updated_at":updated_at,"at_seq":at_seq,"changes":changes,
            "marks":marks,"list":list});
    // A list over its size limit gives up its oldest closed sections; open ones always stay.
    let current = loop {
        let mut document = history.clone();
        document["user_changes"] = json!(waiting);
        let sealed = store.encode_user_record(&document)?;
        if sealed.len() <= MAX_LIST_BYTES {
            break sealed;
        }
        let Some(line) = webagent_chat::task_list::drop_oldest_closed(&mut after) else {
            return Err(anyhow!("The task list would exceed 64 KiB"));
        };
        history["list"] = serde_json::to_value(&after)?;
        if let Some(lines) = history["changes"].as_array_mut() {
            lines.push(json!(line));
        }
    };
    let copy = store.encode_user_record(&history)?;
    for (key, sealed) in [
        (key.clone(), current),
        (format!("{key}:r{revision:010}"), copy),
    ] {
        sqlx::query("INSERT INTO docs(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value")
                .bind(key)
                .bind(sealed)
                .execute(&mut **tx)
                .await?;
    }
    // Open chats re-read the session when its component revision moves.
    sqlx::query("INSERT INTO events(session_id,kind,payload) VALUES(?,'base_task_artifact',?)")
        .bind(sid)
        .bind(store.encode_user_record(&json!({"kind":"tasks","revision":revision}))?)
        .execute(&mut **tx)
        .await?;
    // The sections this write created, started or closed travel with its result, so
    // compaction finds task boundaries in the history itself.
    let mut output = json!({"revision":revision,"changes":history["changes"]});
    for (key, ids) in marks.as_object().into_iter().flatten() {
        output[key] = ids.clone();
    }
    Ok(output)
}

/// Count a message as the next request of `sid` (see [`TaskListStore::record_task_request`]).
async fn record_request(
    store: &StorageStore,
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    sid: &str,
    message_id: &str,
    text: &str,
    automated: bool,
) -> Result<()> {
    if webagent_chat::is_auditor_note(text) {
        return Ok(());
    }
    let mut requests = requests_in(store, tx, sid).await?;
    if !requests.add(message_id, text, webagent_host_core::now()) {
        return Ok(());
    }
    if let Some(added) = requests.items.last_mut() {
        added.automated = automated;
    }
    store_requests(store, tx, sid, &requests).await
}

async fn store_requests(
    store: &StorageStore,
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    sid: &str,
    requests: &webagent_chat::task_list::Requests,
) -> Result<()> {
    let document = json!({"schema_version":1,"session_id":sid,"requests":requests});
    sqlx::query("INSERT INTO docs(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value")
        .bind(requests_key(sid)?)
        .bind(store.encode_user_record(&document)?)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// Session task lists, their revisions and the task gate. Methods on the storage handle; import the trait to call them on `Store`.
pub trait TaskListStore {
    /// [`Store::record_task_request`] for a user message as it is stored (see
    /// [`RECORD_MESSAGE_REQUESTS`]); `automated` when no person typed it.
    async fn record_message_request(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        sid: &str,
        message_id: &str,
        text: &str,
        automated: bool,
    ) -> Result<()>;
    /// Count message `message_id` of session `sid` as the next user request, inside the
    /// transaction that stores the message; a message already counted is left alone, and a
    /// build audit message is never counted.
    async fn record_task_request(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        sid: &str,
        message_id: &str,
        text: &str,
    ) -> Result<()>;
    /// Takes message `message_id` out of session `sid`'s requests: the agent may not read it.
    async fn forget_task_request(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        sid: &str,
        message_id: &str,
    ) -> Result<()>;
    /// Session `sid`'s counted user requests.
    fn task_requests<'a>(
        &'a self,
        sid: &'a str,
    ) -> impl std::future::Future<Output = Result<webagent_chat::task_list::Requests>> + Send + 'a;
    /// The task gate for tool call `pending_id` of run `rid` (see
    /// [`webagent_chat::task_list::gate`]). `batch_writes` are the arguments of the
    /// `task_list_write` calls made in the same model step: the gate judges the list as
    /// those writes leave it (one that would be refused counts as not made), so a batch
    /// can file its work and make its change in parallel. Filing commits a revision
    /// attributed to the gate, which the agent receives with its next model call; a retried
    /// call returns its first answer through its receipt.
    fn task_list_gate<'a>(
        &'a self,
        sid: &'a str,
        rid: &'a str,
        pending_id: &'a str,
        generation: &'a str,
        batch_writes: &'a [Value],
        every_tool: bool,
    ) -> impl std::future::Future<Output = Result<TaskGate>> + Send + 'a;
    /// Session `sid`'s task list document at `revision` (the current one when `None`), read
    /// for run `rid` of that session; `None` before the first write or for an unknown revision.
    fn task_list<'a>(
        &'a self,
        sid: &'a str,
        rid: &'a str,
        revision: Option<u64>,
    ) -> impl std::future::Future<Output = Result<Option<Value>>> + Send + 'a;
    /// Save `list` (already at the next revision) as session `sid`'s task list for the
    /// executing tool call `pending_id` of run `rid`, with `changes` naming what the write did.
    /// Fails unless the stored revision is `expected_revision`; `receipt` separates writes of
    /// different tools under one call.
    #[allow(clippy::too_many_arguments)]
    fn task_list_write<'a>(
        &'a self,
        sid: &'a str,
        rid: &'a str,
        pending_id: &'a str,
        generation: &'a str,
        receipt: &'a str,
        expected_revision: u64,
        list: &'a Value,
        changes: &'a Value,
        marks: &'a Value,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a;
    /// Save `list` (already at the next revision) as session `sid`'s task list for the user's
    /// edit `request_id`, which the agent receives with its next model call. Fails unless the
    /// stored revision is `expected_revision`; a retried request returns its first result.
    fn task_list_user_write<'a>(
        &'a self,
        sid: &'a str,
        request_id: &'a str,
        expected_revision: u64,
        list: &'a Value,
        changes: &'a Value,
        marks: &'a Value,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a;
    // doc: message-policy#task-list
    /// Fork and Undo, inside their transaction: session `to` gets the task list session `from`
    /// had at chat seq `seq` (a revision made before the at_seq stamp counts by its time, at or
    /// before `at`). Requests keep only the messages `messages` maps (renamed for a fork), or
    /// ones counted by then; the list drops labels that went with them, and open work is noted
    /// as carried over. On an undo (`from == to`) steps done after the point are noted too.
    async fn task_list_rewind(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        from: &str,
        to: &str,
        messages: &std::collections::HashMap<String, String>,
        _: (i64, i64),
        _: (Value, &str),
    ) -> Result<()>;
    /// Session `sid`'s current task list document, or `None` before the first write.
    fn task_list_current<'a>(
        &'a self,
        sid: &'a str,
    ) -> impl std::future::Future<Output = Result<Option<Value>>> + Send + 'a;
    /// Session `sid`'s task list revisions, newest first: each one's number, time, writer
    /// (`"user"` or the agent's run) and changes.
    fn task_list_history<'a>(
        &'a self,
        sid: &'a str,
    ) -> impl std::future::Future<Output = Result<Vec<Value>>> + Send + 'a;
    /// Task list context for one model call in session `sid` at history
    /// `basis`: the snapshot definition `(id, body)`, frozen until `basis` changes at a rewind
    /// or block merge (later changes reach the history as tool results), and the line for
    /// the step's guidance message: the current one-line task state. The list is the
    /// session's, so every participant's runs get it.
    fn task_list_context<'a>(
        &'a self,
        sid: &'a str,
        basis: &'a str,
    ) -> impl std::future::Future<
        Output = Result<(Vec<(String, String)>, Vec<String>, Vec<(u64, String)>)>,
    > + Send
           + 'a;
    /// Settle session `sid`'s list when a turn of run `rid` ends (see
    /// [`webagent_chat::task_list::settle`]): unfiled requests are set aside and, given the
    /// final `reply`, finished open sections close with it as summary. This revision does
    /// not reach the agent; nothing is written when nothing changes.
    fn task_list_settle<'a>(
        &'a self,
        sid: &'a str,
        rid: &'a str,
        reply: Option<&'a str>,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a;
    /// What a final reply would leave undone in session `sid`'s list (see
    /// [`webagent_chat::task_list::left_at_turn_end`]; `worked` counts open sections with no
    /// steps): `None` when nothing is left, else turn-end nudge `n` of `of` and the run status
    /// line for work left after the last nudge.
    fn task_list_left<'a>(
        &'a self,
        sid: &'a str,
        worked: bool,
        n: u64,
        of: u64,
    ) -> impl std::future::Future<Output = Result<Option<(String, String)>>> + Send + 'a;
}

impl TaskListStore for StorageStore {
    async fn record_message_request(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        sid: &str,
        message_id: &str,
        text: &str,
        automated: bool,
    ) -> Result<()> {
        if !RECORD_MESSAGE_REQUESTS.load(std::sync::atomic::Ordering::Relaxed) {
            return Ok(());
        }
        record_request(self, tx, sid, message_id, text, automated).await
    }
    async fn record_task_request(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        sid: &str,
        message_id: &str,
        text: &str,
    ) -> Result<()> {
        record_request(self, tx, sid, message_id, text, false).await
    }
    async fn forget_task_request(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        sid: &str,
        message_id: &str,
    ) -> Result<()> {
        let mut requests = requests_in(self, tx, sid).await?;
        let before = requests.items.len();
        requests.items.retain(|item| item.message != message_id);
        if requests.items.len() == before {
            return Ok(());
        }
        store_requests(self, tx, sid, &requests).await
    }
    fn task_requests<'a>(
        &'a self,
        sid: &'a str,
    ) -> impl std::future::Future<Output = Result<webagent_chat::task_list::Requests>> + Send + 'a
    {
        webagent_boundary::future(async move {
            let mut tx = self.pool.begin().await?;
            let requests = requests_in(self, &mut tx, sid).await?;
            tx.commit().await?;
            Ok(requests)
        })
    }
    fn task_list_gate<'a>(
        &'a self,
        sid: &'a str,
        rid: &'a str,
        pending_id: &'a str,
        generation: &'a str,
        batch_writes: &'a [Value],
        every_tool: bool,
    ) -> impl std::future::Future<Output = Result<TaskGate>> + Send + 'a {
        webagent_boundary::future(async move {
            let receipt_key = format!("receipt:base:{sid}:{rid}:{pending_id}:gate_tasks");
            let gated = Gated {
                sid,
                rid,
                generation,
                receipt_key: &receipt_key,
            };
            let mut refused = None;
            let gate = file_unfiled(self, gated, batch_writes, every_tool, &mut refused).await;
            // The fence is the run's authority check. Everything else is bookkeeping: whatever
            // keeps it from being read or saved is logged and the call runs.
            if let Some(error) = refused {
                return Err(error);
            }
            Ok(gate.unwrap_or_else(|error| {
                tracing::warn!(session = sid, run = rid, %error, "task gate filing not saved");
                TaskGate::Pass
            }))
        })
    }
    fn task_list<'a>(
        &'a self,
        sid: &'a str,
        rid: &'a str,
        revision: Option<u64>,
    ) -> impl std::future::Future<Output = Result<Option<Value>>> + Send + 'a {
        webagent_boundary::future(async move {
            let key = list_key(sid)?;
            let key = match revision {
                Some(revision) => format!("{key}:r{revision:010}"),
                None => key,
            };
            let mut tx = self.pool.begin().await?;
            self.base_run_fence(&mut tx, sid, rid, None, None).await?;
            let raw = sqlx::query_scalar::<_, Vec<u8>>("SELECT value FROM docs WHERE key=?")
                .bind(key)
                .fetch_optional(&mut *tx)
                .await?;
            let document = raw.map(|raw| self.unseal(&raw)).transpose()?;
            tx.commit().await?;
            Ok(document)
        })
    }
    fn task_list_write<'a>(
        &'a self,
        sid: &'a str,
        rid: &'a str,
        pending_id: &'a str,
        generation: &'a str,
        receipt: &'a str,
        expected_revision: u64,
        list: &'a Value,
        changes: &'a Value,
        marks: &'a Value,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a {
        webagent_boundary::future(async move {
            list_key(sid)?;
            if generation.is_empty()
                || generation.len() > 128
                || rid.is_empty()
                || rid.len() > 128
                || !rid.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                || pending_id.is_empty()
                || pending_id.len() > 128
                || !pending_id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                || !matches!(receipt, "tasks" | "plan_tasks" | "docs")
            {
                return Err(anyhow!("Invalid task list write"));
            }
            let receipt_key = format!("receipt:base:{sid}:{rid}:{pending_id}:{receipt}");
            let fingerprint =
                webagent_configuration::digest(&json!([expected_revision, list, changes, marks]));
            let _guard = self.context_gate.write().await;
            // Read-then-write: take the write lock first, so a concurrent writer makes this wait
            // (busy_timeout) instead of failing with 'database is locked'.
            let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
            if let Some(raw) =
                sqlx::query_scalar::<_, Vec<u8>>("SELECT value FROM docs WHERE key=?")
                    .bind(&receipt_key)
                    .fetch_optional(&mut *tx)
                    .await?
            {
                let receipt = self.unseal(&raw)?;
                if receipt["fingerprint"] != fingerprint {
                    return Err(anyhow!("Task list call ID reused with different input"));
                }
                let output = receipt["output"].clone();
                tx.commit().await?;
                return Ok(output);
            }
            self.base_run_fence(&mut tx, sid, rid, Some(pending_id), Some(generation))
                .await?;
            let output = task_list_commit(
                self,
                &mut tx,
                sid,
                expected_revision,
                json!({"run":rid}),
                list,
                changes,
                marks,
            )
            .await?;
            sqlx::query("INSERT INTO docs(key,value) VALUES(?,?)")
                .bind(&receipt_key)
                .bind(self.encode_user_record(&json!({"fingerprint":fingerprint,"output":output}))?)
                .execute(&mut *tx)
                .await?;
            tx.commit().await?;
            Ok(output)
        })
    }
    fn task_list_user_write<'a>(
        &'a self,
        sid: &'a str,
        request_id: &'a str,
        expected_revision: u64,
        list: &'a Value,
        changes: &'a Value,
        marks: &'a Value,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a {
        webagent_boundary::future(async move {
            list_key(sid)?;
            if request_id.is_empty()
                || request_id.len() > 64
                || !request_id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            {
                return Err(anyhow!("Invalid task list request"));
            }
            let receipt_key = format!("receipt:base:{sid}:user:{request_id}:tasks");
            let fingerprint =
                webagent_configuration::digest(&json!([expected_revision, list, changes, marks]));
            let _guard = self.context_gate.write().await;
            // Read-then-write: take the write lock first, so a concurrent writer makes this wait
            // (busy_timeout) instead of failing with 'database is locked'.
            let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
            if let Some(raw) =
                sqlx::query_scalar::<_, Vec<u8>>("SELECT value FROM docs WHERE key=?")
                    .bind(&receipt_key)
                    .fetch_optional(&mut *tx)
                    .await?
            {
                let receipt = self.unseal(&raw)?;
                if receipt["fingerprint"] != fingerprint {
                    return Err(anyhow!("Task list request ID reused with different input"));
                }
                let output = receipt["output"].clone();
                tx.commit().await?;
                return Ok(output);
            }
            let session = sqlx::query_scalar::<_, Vec<u8>>("SELECT value FROM docs WHERE key=?")
                .bind(format!("session:{sid}"))
                .fetch_optional(&mut *tx)
                .await?
                .map(|raw| self.unseal(&raw))
                .transpose()?;
            if session.is_none_or(|session| session["id"] != sid) {
                return Err(anyhow!("Session unavailable"));
            }
            let output = task_list_commit(
                self,
                &mut tx,
                sid,
                expected_revision,
                json!("user"),
                list,
                changes,
                marks,
            )
            .await?;
            sqlx::query("INSERT INTO docs(key,value) VALUES(?,?)")
                .bind(&receipt_key)
                .bind(self.encode_user_record(&json!({"fingerprint":fingerprint,"output":output}))?)
                .execute(&mut *tx)
                .await?;
            tx.commit().await?;
            Ok(output)
        })
    }
    async fn task_list_rewind(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        from: &str,
        to: &str,
        messages: &std::collections::HashMap<String, String>,
        (seq, at): (i64, i64),
        (by, note): (Value, &str),
    ) -> Result<()> {
        let mut requests = requests_in(self, tx, from).await?;
        let before = requests.items.len();
        requests
            .items
            .retain_mut(|item| match messages.get(&item.message) {
                Some(renamed) => {
                    item.message = renamed.clone();
                    true
                }
                None => i64::try_from(item.at).is_ok_and(|counted| counted <= at),
            });
        if from != to || requests.items.len() != before {
            let document = json!({"schema_version":1,"session_id":to,"requests":requests});
            sqlx::query("INSERT INTO docs(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value")
                .bind(requests_key(to)?)
                .bind(self.encode_user_record(&document)?)
                .execute(&mut **tx)
                .await?;
        }
        let key = list_key(from)?;
        let rows = sqlx::query("SELECT value FROM docs WHERE key>? AND key<? ORDER BY key DESC")
            .bind(format!("{key}:r"))
            .bind(format!("{key}:s"))
            .fetch_all(&mut **tx)
            .await?;
        let mut restored = None;
        for row in rows {
            let document = self.unseal(&row.get::<Vec<u8>, _>("value"))?;
            let made = match document["at_seq"].as_i64() {
                Some(made) => made <= seq,
                None => document["updated_at"]
                    .as_i64()
                    .is_some_and(|time| time <= at),
            };
            if document["session_id"] == from && made {
                restored = Some(serde_json::from_value::<webagent_chat::task_list::List>(
                    document["list"].clone(),
                )?);
                break;
            }
        }
        let (stored, current) = list_in(self, tx, to).await?;
        let Some(restored) = restored.or_else(|| (!stored.is_null()).then(Default::default)) else {
            return Ok(());
        };
        // Nothing changed since the point: the list stays as it is.
        if from == to && restored.revision == current.revision {
            return Ok(());
        }
        // A fork (another session) keeps the parent's sections as that chat's history (#390).
        let parent = (from != to).then_some(from);
        let mut list = webagent_chat::task_list::carry_over(&restored, note, &requests, parent);
        if from == to {
            webagent_chat::task_list::note_undone_completions(&mut list, &current);
        }
        list.revision = current.revision + 1;
        let changes = json!([note]);
        task_list_commit(
            self,
            tx,
            to,
            current.revision,
            by,
            &serde_json::to_value(&list)?,
            &changes,
            &json!({}),
        )
        .await?;
        Ok(())
    }
    fn task_list_current<'a>(
        &'a self,
        sid: &'a str,
    ) -> impl std::future::Future<Output = Result<Option<Value>>> + Send + 'a {
        webagent_boundary::future(async move {
            Ok(self
                .get(&list_key(sid)?)
                .await?
                .filter(|document| document["session_id"] == sid))
        })
    }
    fn task_list_history<'a>(
        &'a self,
        sid: &'a str,
    ) -> impl std::future::Future<Output = Result<Vec<Value>>> + Send + 'a {
        webagent_boundary::future(async move {
            let key = list_key(sid)?;
            let rows = sqlx::query(
                "SELECT value FROM docs WHERE key>? AND key<? ORDER BY key DESC LIMIT ?",
            )
            .bind(format!("{key}:r"))
            .bind(format!("{key}:s"))
            .bind(HISTORY_LIMIT)
            .fetch_all(&self.pool)
            .await?;
            let mut history = Vec::with_capacity(rows.len());
            for row in rows {
                let document = self.unseal(&row.get::<Vec<u8>, _>("value"))?;
                if document["session_id"] != sid {
                    continue;
                }
                history.push(json!({"revision":document["revision"],
                "updated_at":document["updated_at"],
                "by":if document["updated_by"] == "user" {"user"} else {"agent"},
                "changes":document["changes"]}));
            }
            Ok(history)
        })
    }
    fn task_list_context<'a>(
        &'a self,
        sid: &'a str,
        basis: &'a str,
    ) -> impl std::future::Future<
        Output = Result<(Vec<(String, String)>, Vec<String>, Vec<(u64, String)>)>,
    > + Send
           + 'a {
        webagent_boundary::future(async move {
            let key = list_key(sid)?;
            let document = self.task_list_current(sid).await?.unwrap_or(Value::Null);
            let list: webagent_chat::task_list::List = if document.is_null() {
                webagent_chat::task_list::List::default()
            } else {
                serde_json::from_value(document["list"].clone())?
            };
            let texts = webagent_chat::task_list::texts();
            let view_key = format!("{key}:view");
            let saved = self.get(&view_key).await?;
            let mut view = match saved.clone() {
                Some(view) if view["session_id"] == sid && view["history_basis"] == basis => view,
                _ => json!({"session_id":sid,"history_basis":basis,"revision":list.revision,
                "delivered":list.revision,
                "snapshot":webagent_chat::task_list::render_snapshot(&list, &texts)}),
            };
            // The user's changes after the snapshot reach the history once each, in order.
            let delivered = view["delivered"].as_u64().unwrap_or(0);
            let mut updates = Vec::new();
            for change in document["user_changes"].as_array().into_iter().flatten() {
                let revision = change["revision"].as_u64().unwrap_or(0);
                if revision <= delivered {
                    continue;
                }
                let lines = change["changes"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join("\n");
                let heading_key = if change["by"] == "gate" {
                    "gate_change_heading"
                } else {
                    "user_change_heading"
                };
                let heading = texts[heading_key].as_str().unwrap_or("");
                updates.push((
                    revision,
                    format!(
                        "{}\n{lines}",
                        heading.replace("{revision}", &revision.to_string())
                    ),
                ));
                view["delivered"] = json!(revision);
            }
            if saved.as_ref() != Some(&view) {
                self.put(&view_key, &view).await?;
            }
            let id = format!("session-tasks-{}", view["revision"].as_u64().unwrap_or(0));
            let snapshot = view["snapshot"].as_str().unwrap_or("").to_owned();
            let lines = webagent_chat::task_list::step_line(&list, &texts);
            Ok((vec![(id, snapshot)], lines.into_iter().collect(), updates))
        })
    }
    fn task_list_settle<'a>(
        &'a self,
        sid: &'a str,
        rid: &'a str,
        reply: Option<&'a str>,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a {
        webagent_boundary::future(async move {
            let _guard = self.context_gate.write().await;
            // Read-then-write: take the write lock first, so a concurrent writer makes this wait
            // (busy_timeout) instead of failing with 'database is locked'.
            let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
            let (_, list) = list_in(self, &mut tx, sid).await?;
            let requests = requests_in(self, &mut tx, sid).await?;
            let Some((next, changes)) = webagent_chat::task_list::settle(
                &list,
                &requests,
                reply,
                webagent_host_core::now(),
            )?
            else {
                tx.commit().await?;
                return Ok(());
            };
            let marks = webagent_chat::task_list::marks(&list, &next);
            task_list_commit(
                self,
                &mut tx,
                sid,
                list.revision,
                json!({"turn_end":rid}),
                &serde_json::to_value(&next)?,
                &json!(changes),
                &marks,
            )
            .await?;
            tx.commit().await?;
            Ok(())
        })
    }
    fn task_list_left<'a>(
        &'a self,
        sid: &'a str,
        worked: bool,
        n: u64,
        of: u64,
    ) -> impl std::future::Future<Output = Result<Option<(String, String)>>> + Send + 'a {
        webagent_boundary::future(async move {
            let mut tx = self.pool.begin().await?;
            let (_, list) = list_in(self, &mut tx, sid).await?;
            tx.commit().await?;
            let texts = webagent_chat::task_list::texts();
            Ok(
                webagent_chat::task_list::left_at_turn_end(&list, worked).map(|left| {
                    (
                        webagent_chat::task_list::nudge_text(&texts, &left, n, of),
                        webagent_chat::task_list::left_after_nudges_text(&texts, &left, of),
                    )
                }),
            )
        })
    }
}
