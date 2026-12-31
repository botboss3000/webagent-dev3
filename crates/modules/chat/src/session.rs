//! Session metadata, lifecycle validation, public projection and user-plane read cursors.
use crate::RecordCodec;
use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{Sqlite, SqlitePool, Transaction};
use std::collections::HashMap;

pub const MIGRATION_KEY: &str = "storage:session_metadata_v1";
/// Session field: run ids of the messages last taken back from the queue, newest last, so pages
/// showing the chat mark them. It changes with `queue_revision`.
pub const WITHDRAWN: &str = "withdrawn_messages";
/// How many of them are kept; a page that missed more reads the marks with the messages.
const WITHDRAWN_KEPT: usize = 16;

/// Notes on `session` that the message of run `rid` was taken back.
pub fn note_withdrawn(session: &mut Value, rid: &str) {
    let mut ids = session[WITHDRAWN].as_array().cloned().unwrap_or_default();
    ids.push(json!(rid));
    let extra = ids.len().saturating_sub(WITHDRAWN_KEPT);
    session[WITHDRAWN] = Value::Array(ids.split_off(extra));
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionStatus {
    Active,
    Archived,
    Deleted,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionMetadata {
    pub title: String,
    pub pinned: bool,
    /// Manual section-mode mark: the session sits in Settled until a new run clears it.
    #[serde(default)]
    pub settled: bool,
    pub status: SessionStatus,
    pub created_at: i64,
    pub last_active_at: i64,
    pub archived_at: Option<i64>,
    pub metadata_revision: u64,
    pub metadata_schema_version: u32,
}

/// Fill missing fields only. Preserve identity, checkpoints and unknown fields.
/// Existing invalid values fail closed rather than being silently replaced.
pub fn with_session_metadata(value: &Value, activity: Option<i64>) -> Result<Value> {
    let mut value = value.clone();
    let object = value
        .as_object_mut()
        .ok_or_else(|| anyhow!("Invalid session document"))?;
    // Zero denotes unknown legacy creation time; never fabricate old activity.
    object.entry("created_at").or_insert_with(|| json!(0));
    let created = object
        .get("created_at")
        .and_then(Value::as_i64)
        .ok_or_else(|| anyhow!("Invalid session creation timestamp"))?;
    let defaults = json!({
        "title":"New chat", "pinned":false, "settled":false, "status":"active",
        "last_active_at":activity.unwrap_or(created).max(created),
        "archived_at":null, "metadata_revision":0,
        "metadata_schema_version":1
    });
    for (key, default) in defaults.as_object().unwrap() {
        object.entry(key.clone()).or_insert_with(|| default.clone());
    }
    let metadata: SessionMetadata = serde_json::from_value(value.clone())?;
    if metadata.metadata_schema_version != 1
        || metadata.created_at < 0
        || metadata.last_active_at < metadata.created_at
        || metadata.archived_at.is_some_and(|timestamp| timestamp < 0)
    {
        return Err(anyhow!("Unsupported or invalid session metadata"));
    }
    Ok(value)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionPatch {
    pub client_request_id: String,
    pub expected_revision: u64,
    pub title: Option<String>,
    pub pinned: Option<bool>,
    /// Settle (`true`) or un-settle (`false`) the session in section mode.
    pub settled: Option<bool>,
    /// Mark Dismissed (`true`) or Mark Active (`false`); names the flag's run so a stale
    /// view cannot dismiss a newer flag.
    pub flag_dismissed: Option<bool>,
    pub flag_run_id: Option<String>,
}

impl SessionPatch {
    /// Whether the patch changes only the manual settled mark; archived sessions accept this one.
    pub fn settled_only(&self) -> bool {
        self.settled.is_some()
            && self.title.is_none()
            && self.pinned.is_none()
            && self.flag_dismissed.is_none()
            && self.flag_run_id.is_none()
    }
    /// Reject empty patches and malformed retry identities or titles before entering a session transaction.
    pub fn validate(&self) -> std::result::Result<(), &'static str> {
        if self.client_request_id.is_empty()
            || self.client_request_id.len() > 128
            || self.client_request_id.trim() != self.client_request_id
            || self.client_request_id.chars().any(char::is_control)
        {
            return Err("Invalid request identifier");
        }
        if self.title.is_none()
            && self.pinned.is_none()
            && self.settled.is_none()
            && self.flag_dismissed.is_none()
        {
            return Err("Empty session patch");
        }
        let run_ok = self.flag_run_id.as_ref().is_some_and(|id| {
            !id.is_empty() && id.len() <= 128 && !id.chars().any(char::is_control)
        });
        if self.flag_dismissed.is_some() != self.flag_run_id.is_some()
            || (self.flag_run_id.is_some() && !run_ok)
        {
            return Err("Invalid session flag change");
        }
        if let Some(title) = &self.title {
            let title = title.trim();
            if title.is_empty() || title.len() > 200 || title.chars().any(char::is_control) {
                return Err("Invalid session title");
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionLifecycle {
    pub client_request_id: String,
    pub expected_revision: u64,
}

#[derive(Debug)]
pub struct ArchivedSession;
impl std::fmt::Display for ArchivedSession {
    /// Hide archived-session existence behind the same public not-found message.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Session not found")
    }
}
impl std::error::Error for ArchivedSession {}

pub enum SessionPatchOutcome {
    Saved(Value),
    NotFound,
    Conflict(&'static str),
    Invalid(&'static str),
}

/// Longest outside-agent name kept with a chat, in characters.
const OUTSIDE_NAME_MAX: usize = 60;

/// The label of a chat an outside agent starts, for the server's own creation of that chat
/// (`outside_agent` on the session record; a client's creation body is never read for it).
/// The agent gave `name` itself, so it is unverified text: control, direction and invisible
/// characters are dropped and the length is capped.
pub fn outside_agent_label(name: &str, way: &str, connection_id: &str, line_id: &str) -> Value {
    let name: String = name
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .filter(|c| {
            !c.is_control()
                && !matches!(c, '\u{00ad}' | '\u{061c}' | '\u{180e}' | '\u{200b}'..='\u{200f}'
                    | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
        })
        .collect();
    let name: String = name.trim().chars().take(OUTSIDE_NAME_MAX).collect();
    let name = match name.trim_end() {
        "" => "Outside agent",
        name => name,
    };
    json!({"name": name, "way": way, "connection_id": connection_id, "line_id": line_id})
}

/// Public projection: never return checkpoint input or other runtime documents.
pub fn public_session(value: &Value) -> Result<Value> {
    let metadata: SessionMetadata = serde_json::from_value(value.clone())?;
    let mut summary = serde_json::to_value(metadata)?;
    summary["id"] = value["id"].clone();
    summary["main_chat"] =
        json!(value["main_chat"] == true && value["main_chat_agent_id"] == value["agent_id"]);
    summary["can_delete"] =
        json!(!(value["main_chat"] == true && value["main_chat_agent_id"] == value["agent_id"]));
    summary["history_revision"] = json!(value["history_revision"].as_u64().unwrap_or(0));
    summary["agent_id"] = json!(value["agent_id"].as_str().unwrap_or("shared_default"));
    if let Some(parent) = value["parent_session_id"].as_str() {
        summary["parent_session_id"] = json!(parent);
    }
    if let Some(name) = value["outside_agent"]["name"].as_str() {
        summary["outside_agent"] = json!({"name": name, "way": value["outside_agent"]["way"]});
    }
    // The latest settled run's flag (written by the engine) and whether it was dismissed.
    for field in [
        "flag",
        "flag_source",
        "notification",
        "flag_run_id",
        "flag_set_at",
    ] {
        summary[field] = value[field].clone();
    }
    summary["flag_dismissed"] = json!(value["flag_dismissed"] == true);
    summary["settled"] = json!(value["settled"] == true);
    // The run finished and its Run status note is still being written.
    summary["notification_pending"] = json!(value["notification_pending"] == true);
    Ok(summary)
}

/// Called only after a newly inserted public chat row, in its transaction.
pub async fn touch_session_activity<C: RecordCodec>(
    codec: &C,
    tx: &mut Transaction<'_, Sqlite>,
    sid: &str,
) -> Result<()> {
    let key = format!("session:{sid}");
    let Some(mut session) = codec.session_record_in(&mut **tx, sid).await? else {
        return Ok(());
    };
    let timestamp: i64 =
        sqlx::query_scalar("SELECT COALESCE(MAX(created_at),0) FROM chat WHERE session_id=?")
            .bind(sid)
            .fetch_one(&mut **tx)
            .await?;
    session["last_active_at"] =
        json!(timestamp.max(session["last_active_at"].as_i64().unwrap_or(0)));
    sqlx::query("UPDATE docs SET value=? WHERE key=?")
        .bind(codec.encode_user_record(&session)?)
        .bind(&key)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// Check under the caller's write transaction, never a snapshot older than it: the record
/// (or a copy proven current by its write counter read in this transaction) is read after the
/// write lock is taken.
pub async fn require_active_session<C: RecordCodec>(
    codec: &C,
    tx: &mut Transaction<'_, Sqlite>,
    sid: &str,
) -> Result<()> {
    sqlx::query("UPDATE docs SET key=key WHERE key=?")
        .bind(format!("session:{sid}"))
        .execute(&mut **tx)
        .await?;
    if let Some(session) = codec.session_record_in(&mut **tx, sid).await? {
        if session["status"] != "active" {
            return Err(ArchivedSession.into());
        }
    }
    Ok(())
}

/// Merge partial writes without restoring stale lifecycle, history, queue or personal-read authorities.
pub async fn prepare_session_document<C: RecordCodec>(
    codec: &C,
    tx: &mut Transaction<'_, Sqlite>,
    key: &str,
    value: &Value,
    now: u64,
) -> Result<Value> {
    let mut next = value.clone();
    let object = next
        .as_object_mut()
        .ok_or_else(|| anyhow!("Invalid session document"))?;
    let previous = match key.strip_prefix("session:") {
        Some(sid) => codec.session_record_in(&mut **tx, sid).await?,
        None => sqlx::query_scalar::<_, Vec<u8>>("SELECT value FROM docs WHERE key=?")
            .bind(key)
            .fetch_optional(&mut **tx)
            .await?
            .map(|raw| codec.unseal(&raw))
            .transpose()?,
    };
    if let Some(previous) = previous {
        if previous["status"] == "deleted" {
            return Err(ArchivedSession.into());
        }
        // Checkpoints retain the current trusted role, including demotion.
        object.insert("main_chat".into(), json!(previous["main_chat"] == true));
        object.insert(
            "main_chat_agent_id".into(),
            previous["main_chat_agent_id"].clone(),
        );
        object.insert(
            "agent_id".into(),
            json!(previous["agent_id"].as_str().unwrap_or("shared_default")),
        );
        // Set when the chat is created, never afterwards.
        for field in ["outside_agent", "outside_origin"] {
            match previous.get(field) {
                Some(label) => object.insert(field.into(), label.clone()),
                None => object.remove(field),
            };
        }
        // A hidden Chat designer session stays hidden, private and bound to its element (docs/designer-agent.md).
        for field in ["designer_hidden", "designer_target", "designer_element"] {
            match previous.get(field) {
                Some(value) => object.insert(field.into(), value.clone()),
                None => object.remove(field),
            };
        }
        if previous["designer_hidden"] == true {
            object.insert("conversation_privacy".into(), json!("private"));
        }
        if previous["history_revision"].as_u64().unwrap_or(0)
            > object
                .get("history_revision")
                .and_then(Value::as_u64)
                .unwrap_or(0)
        {
            // A pre-Undo snapshot must not restore the discarded compaction context.
            for field in [
                "history_revision",
                "history_cuts",
                "checkpoint_input",
                "checkpoint_through",
                "tool_context_state",
            ] {
                if let Some(value) = previous.get(field) {
                    object.insert(field.into(), value.clone());
                }
            }
        }
        // The tool-result list and the mark naming its own record change only in a run save and
        // an undo, which moves the history revision: any other save keeps the stored ones, so a
        // stale snapshot can neither bring an old list back nor lose the mark (#503).
        if object
            .get("history_revision")
            .and_then(Value::as_u64)
            .unwrap_or(0)
            <= previous["history_revision"].as_u64().unwrap_or(0)
        {
            for field in ["tool_result_projection", "tool_result_projection_mark"] {
                match previous.get(field) {
                    Some(value) => object.insert(field.into(), value.clone()),
                    None => object.remove(field),
                };
            }
        }
        // Once the history moved to `session_checkpoint:{sid}`, a snapshot without
        // `checkpoint_input` keeps the stored checkpoint: only the compaction and reset
        // writers change it, so a stale snapshot cannot move the cursor off its history.
        let moved = !object.contains_key("checkpoint_input")
            && sqlx::query_scalar::<_, i64>("SELECT count(*) FROM docs WHERE key=?")
                .bind(format!(
                    "session_checkpoint:{}",
                    key.strip_prefix("session:").unwrap_or(key)
                ))
                .fetch_one(&mut **tx)
                .await?
                > 0;
        if moved {
            for field in ["checkpoint_input", "checkpoint_through"] {
                match previous.get(field) {
                    Some(value) => object.insert(field.into(), value.clone()),
                    None => object.remove(field),
                };
            }
        }
        // The queue and the request for staff are independently revisioned authorities.
        for (field, revision) in [
            ("message_queue", "queue_revision"),
            // How the chat's request for staff stands (`webagent_chat::help::show`).
            (crate::help::SHOWN, "revision"),
        ] {
            let older = if field != "message_queue" {
                previous[field][revision].as_u64().unwrap_or(0)
                    > object
                        .get(field)
                        .and_then(|v| v[revision].as_u64())
                        .unwrap_or(0)
            } else {
                previous[revision].as_u64().unwrap_or(0)
                    > object.get(revision).and_then(Value::as_u64).unwrap_or(0)
            };
            if let Some(saved) = previous.get(field) {
                if older || !object.contains_key(field) {
                    object.insert(field.into(), saved.clone());
                }
            }
            if field == "message_queue" && (older || !object.contains_key(revision)) {
                for with_it in [revision, WITHDRAWN] {
                    if let Some(saved) = previous.get(with_it) {
                        object.insert(with_it.into(), saved.clone());
                    }
                }
            }
        }
        // Who is in the chat (`webagent_access::chat_people`): a snapshot from before someone
        // joined, left or was removed must not undo that.
        if previous["people"]["revision"].as_u64().unwrap_or(0)
            > object
                .get("people")
                .and_then(|people| people["revision"].as_u64())
                .unwrap_or(0)
        {
            for field in ["people", "operator_joined", "staff_closed"] {
                match previous.get(field) {
                    Some(value) => object.insert(field.into(), value.clone()),
                    None => object.remove(field),
                };
            }
        }
        // A runner may carry a full session snapshot from before a metadata
        // edit. Preserve the newer metadata while accepting its checkpoint.
        let stale = previous["metadata_revision"].as_u64().unwrap_or(0)
            > object
                .get("metadata_revision")
                .and_then(Value::as_u64)
                .unwrap_or(0);
        for field in [
            "title",
            "created_at",
            "pinned",
            "settled",
            "settled_run_id",
            "status",
            "last_active_at",
            "archived_at",
            "metadata_revision",
            "metadata_schema_version",
            "auto_naming",
            "parent_session_id",
        ] {
            if let Some(value) = previous.get(field) {
                if stale {
                    object.insert(field.into(), value.clone());
                } else {
                    object.entry(field).or_insert_with(|| value.clone());
                }
            }
        }
    } else {
        object.entry("created_at").or_insert_with(|| json!(now));
    }
    if let Some(raw) = sqlx::query_scalar::<_, Vec<u8>>("SELECT value FROM docs WHERE key=?")
        .bind(key)
        .fetch_optional(&mut **tx)
        .await?
    {
        let previous = codec.unseal(&raw)?;
        for field in ["last_active_at", "execution_epoch", "history_revision"] {
            let maximum = previous[field]
                .as_u64()
                .unwrap_or(0)
                .max(next[field].as_u64().unwrap_or(0));
            next[field] = json!(maximum);
        }
    }
    with_session_metadata(&next, None)
}

/// The session shelf's groups: Main Chats, the six sections, and `list`, every active session that
/// is not settled (the shelf's list view).
pub const GROUPS: [&str; 8] = [
    "main",
    "needs_input",
    "open",
    "working",
    "waiting",
    "settled",
    "archived",
    "list",
];

/// The group of one list row: `main` or its section. The same rules as `sessionSection` in
/// `web/chat/session/sections.js`; both read `session-groups.cases.json`.
pub fn row_group(row: &Value) -> &'static str {
    if row["status"] == "archived" {
        return "archived";
    }
    if row["main_chat"] == true {
        return "main";
    }
    match row["run_status"].as_str() {
        Some("waiting_approval") => return "needs_input",
        Some("waiting_external") => return "waiting",
        Some("running" | "queued" | "waiting_gate" | "recovery" | "ready" | "resuming") => {
            return "working"
        }
        _ => {}
    }
    if row["settled"] == true {
        return "settled";
    }
    match row["flag"].as_str() {
        Some("needs_input" | "error" | "failed" | "incomplete") => "needs_input",
        Some("waiting") => "waiting",
        _ => "open",
    }
}

/// The newest run's status of each of `ids` that has a run, with an approval pause reported as
/// `waiting_approval`: one statement for the whole list.
async fn latest_run_statuses(
    tx: &mut Transaction<'_, Sqlite>,
    ids: &[&str],
) -> Result<HashMap<String, String>> {
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT session_id, CASE status WHEN 'parked' THEN 'waiting_approval' ELSE status END
        FROM (SELECT session_id, status, row_number() OVER (PARTITION BY session_id
                ORDER BY updated_at DESC, id DESC) AS newest
            FROM run_index WHERE session_id IN (SELECT value FROM json_each(?)))
        WHERE newest=1",
    )
    .bind(serde_json::to_string(ids)?)
    .fetch_all(&mut **tx)
    .await?;
    Ok(rows.into_iter().collect())
}

/// Project active or archived public sessions and order pins, activity and identities deterministically.
pub async fn ordered_sessions_status<C: RecordCodec>(
    pool: &SqlitePool,
    codec: &C,
    archived: bool,
) -> Result<Vec<Value>> {
    ordered_sessions_among(pool, codec, archived, None).await
}

/// The list row of one session record, or `None` for a session no list shows.
fn listed_row(session: &Value) -> Result<Option<Value>> {
    if session["module_silent"] == true || session["designer_hidden"] == true {
        return Ok(None);
    }
    if !matches!(session["status"].as_str(), Some("active" | "archived")) {
        return Ok(None);
    }
    if !session["id"].is_string() {
        return Err(anyhow!("Invalid session ID"));
    }
    public_session(session).map(Some)
}

/// [`ordered_sessions_status`] over only the session records in `ids` when given, so a caller
/// that knows the plain session facts decrypts just the records that can match. A row the codec
/// kept at the record's write counter, read in the same transaction, is not decrypted again.
pub async fn ordered_sessions_among<C: RecordCodec>(
    pool: &SqlitePool,
    codec: &C,
    archived: bool,
    ids: Option<&[String]>,
) -> Result<Vec<Value>> {
    let wanted = if archived { "archived" } else { "active" };
    let mut tx = pool.begin().await?;
    let mut summaries = Vec::new();
    let mut read = Vec::new();
    match ids {
        None => {
            // A primary-key range (';' follows ':'), not LIKE, which ignores case and so
            // cannot use the key index.
            let rows: Vec<Vec<u8>> = sqlx::query_scalar(
                "SELECT value FROM docs WHERE key>='session:' AND key<'session;' ORDER BY key",
            )
            .fetch_all(&mut *tx)
            .await?;
            for raw in rows {
                summaries.extend(listed_row(&codec.unseal(&raw)?)?);
            }
        }
        Some(ids) => {
            // Without readable counters every record is decrypted.
            let counters: HashMap<String, i64> = sqlx::query_as::<_, (String, i64)>(
                "SELECT session_id,record FROM session_revisions
                WHERE record IS NOT NULL AND session_id IN (SELECT value FROM json_each(?))",
            )
            .bind(serde_json::to_string(ids)?)
            .fetch_all(&mut *tx)
            .await
            .unwrap_or_default()
            .into_iter()
            .collect();
            let mut missing = Vec::new();
            for sid in ids {
                match counters
                    .get(sid)
                    .and_then(|counter| codec.kept_session_row(sid, *counter))
                {
                    Some(row) => summaries.push((*row).clone()),
                    None => missing.push(sid),
                }
            }
            let rows: Vec<(String, Vec<u8>)> = sqlx::query_as(
                "SELECT j.value,d.value FROM json_each(?) j JOIN docs d ON d.key='session:'||j.value",
            )
            .bind(serde_json::to_string(&missing)?)
            .fetch_all(&mut *tx)
            .await?;
            for (sid, raw) in rows {
                if let Some(row) = listed_row(&codec.unseal(&raw)?)? {
                    if let Some(counter) = counters.get(&sid) {
                        read.push((sid, *counter, row.clone()));
                    }
                    summaries.push(row);
                }
            }
        }
    }
    summaries.retain(|row| row["status"] == wanted);
    let listed: Vec<&str> = summaries.iter().filter_map(|s| s["id"].as_str()).collect();
    let statuses = latest_run_statuses(&mut tx, &listed).await?;
    for summary in &mut summaries {
        let status = summary["id"].as_str().and_then(|sid| statuses.get(sid));
        summary["run_status"] = json!(status);
    }
    tx.commit().await?;
    for (sid, counter, row) in &read {
        codec.keep_session_row(sid, *counter, row);
    }
    summaries.sort_by(|a, b| {
        b["pinned"]
            .as_bool()
            .cmp(&a["pinned"].as_bool())
            .then_with(|| {
                b["last_active_at"]
                    .as_i64()
                    .cmp(&a["last_active_at"].as_i64())
            })
            .then_with(|| a["id"].as_str().cmp(&b["id"].as_str()))
    });
    Ok(summaries)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The rules the page applies to a row it just changed are the server's.
    #[test]
    fn rows_fall_in_the_groups_the_page_puts_them_in() {
        let cases: Value = serde_json::from_str(include_str!("session-groups.cases.json")).unwrap();
        for case in cases["cases"].as_array().unwrap() {
            assert_eq!(row_group(&case["row"]), case["group"], "{}", case["row"]);
        }
    }
}
