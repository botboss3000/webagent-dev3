//! An ask as an A2A task (docs/outside-agents/protocols.md, sections 7.2, 7.4 and 7.6).
use crate::a2a_wire::{flag, history, id, number, text, Fault};
use crate::asks::{list, question, Ask};
use crate::store::{Listing, State};
use crate::ChatPort;
use anyhow::Result;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use base64::Engine;
use chrono::{DateTime, SecondsFormat};
use serde_json::{json, Value};
use webagent_app_state::App;
use webagent_files::attachment_key;
use webagent_files_host_storage::attachments::AttachmentStoreExt;
use webagent_outside_agents::Connection;

/// Bytes of files that one answer carries at most; a larger one is only named.
const FILE_BYTES: u64 = 1024 * 1024;
const PAGE: i64 = 50;
const PAGE_MOST: i64 = 100;

/// What a task is shown with.
#[derive(Clone, Copy)]
pub(crate) struct Shown {
    /// The caller's own message; the rest of the chat is never sent.
    pub history: bool,
    pub artifacts: bool,
}

fn name(state: State) -> &'static str {
    match state {
        State::Submitted => "TASK_STATE_SUBMITTED",
        State::Working => "TASK_STATE_WORKING",
        // Never INPUT_REQUIRED: it would invite the outside agent to answer for the person.
        State::Waiting => "TASK_STATE_AUTH_REQUIRED",
        State::Completed => "TASK_STATE_COMPLETED",
        State::Failed => "TASK_STATE_FAILED",
        State::Cancelled => "TASK_STATE_CANCELED",
        State::Rejected => "TASK_STATE_REJECTED",
    }
}

/// What the state means for the caller, where its name does not say it.
fn note(ask: &Ask) -> Option<String> {
    Some(match ask.state {
        State::Submitted | State::Completed => return None,
        State::Working if ask.uncertain => "The app cannot tell whether an action took effect. \
             The person must look at the chat."
            .into(),
        State::Working => return None,
        State::Waiting => {
            let need = ask
                .waiting
                .as_ref()
                .map_or("", |waiting| waiting.need.as_str());
            format!(
                "This needs the person you are working for: {need} Ask them to open this chat in \
                 the app; you cannot do it for them. Then call GetTask with this task's id. Do \
                 not send the message again."
            )
        }
        State::Cancelled => "Stopped.".into(),
        State::Failed => match (&ask.text, ask.reason.as_deref()) {
            (Some(text), _) => text.clone(),
            (None, Some("not_started")) => {
                "The message did not reach the agent. Send it again with a new messageId.".into()
            }
            (None, Some("removed")) => "The work was removed.".into(),
            (None, Some("review" | "review_error")) => "The message was not accepted.".into(),
            (None, _) => "The work was stopped before it finished.".into(),
        },
        State::Rejected => match ask.reason.as_deref() {
            Some("agent_off") => "The person switched the agent off in this chat.".into(),
            _ => "The message was not accepted.".into(),
        },
    })
}

fn time(millis: i64) -> Option<String> {
    DateTime::from_timestamp_millis(millis)
        .map(|time| time.to_rfc3339_opts(SecondsFormat::Millis, true))
}

fn message(ask: &Ask, id: &str, role: &str, text: &str) -> Value {
    json!({"messageId":id,"taskId":ask.id,"contextId":ask.chat,"role":role,
        "parts":[{"text":text}]})
}

pub(crate) fn status(ask: &Ask) -> Value {
    let mut status = json!({"state":name(ask.state),"timestamp":time(ask.state_at)});
    if let Some(note) = note(ask) {
        let id = format!("{}:{}", ask.id, ask.state.as_str());
        status["message"] = message(ask, &id, "ROLE_AGENT", &note);
    }
    status
}

/// The answer, whole: its text, then its files while `room` has bytes left.
pub(crate) async fn artifact(app: &App, ask: &Ask, room: &mut u64) -> Result<Option<Value>> {
    if ask.state != State::Completed {
        return Ok(None);
    }
    let mut parts = vec![json!({"text":ask.text.as_deref().unwrap_or_default()})];
    for file in &ask.files {
        parts.push(file_part(app, ask, file, room).await?);
    }
    Ok(Some(json!({"artifactId":"answer","parts":parts})))
}

async fn file_part(app: &App, ask: &Ask, file: &Value, room: &mut u64) -> Result<Value> {
    let (name, media) = (&file["name"], &file["media_type"]);
    let size = file["bytes"].as_u64().unwrap_or(u64::MAX);
    let key = attachment_key(file["id"].as_str().unwrap_or_default());
    if size <= *room {
        let record = app.store.get(&key).await?;
        let own = record.filter(|record| record["session_id"].as_str() == ask.chat.as_deref());
        // A file deleted since is named like one that is too large.
        if let Some(record) = own {
            if let Ok(bytes) = app.store.attachment_bytes(&record).await {
                *room -= size;
                return Ok(json!({"raw":STANDARD.encode(bytes),"filename":name,
                    "mediaType":media}));
            }
        }
    }
    let name = name.as_str().unwrap_or("A file");
    Ok(json!({"text":format!("{name} ({size} bytes) is available in the app chat.")}))
}

/// Room for the files of one answer.
pub(crate) fn room() -> u64 {
    FILE_BYTES
}

pub(crate) async fn task(app: &App, ask: &Ask, shown: Shown, room: &mut u64) -> Result<Value> {
    let mut task = json!({"id":ask.id,"status":status(ask)});
    if let Some(chat) = &ask.chat {
        task["contextId"] = json!(chat);
    }
    if shown.artifacts {
        let answer = artifact(app, ask, room).await?;
        task["artifacts"] = answer.into_iter().collect();
    }
    if shown.history {
        if let Some(text) = question(app, ask).await? {
            // The caller's own message id is stored as a digest only.
            task["history"] = json!([message(ask, &ask.id, "ROLE_USER", &text)]);
        }
    }
    Ok(task)
}

fn state_named(text: &str) -> Result<Option<State>, Fault> {
    if text == "TASK_STATE_UNSPECIFIED" {
        return Ok(None);
    }
    State::ALL
        .into_iter()
        .find(|state| name(*state) == text)
        .map(Some)
        .ok_or_else(|| Fault::field("status", "Unknown task state"))
}

/// The place in the list after which a page begins, as the caller holds it.
fn token(after: &(i64, String)) -> String {
    URL_SAFE_NO_PAD.encode(format!("{}:{}", after.0, after.1))
}

fn place(token: &str) -> Option<(i64, String)> {
    let text = String::from_utf8(URL_SAFE_NO_PAD.decode(token).ok()?).ok()?;
    let (at, id) = text.split_once(':')?;
    Some((at.parse().ok()?, id.to_owned()))
}

/// `ListTasks`: the tasks of this line alone, the last changed first.
pub(crate) async fn tasks<P: ChatPort>(
    app: &App,
    chats: &P,
    from: &Connection,
    params: &Value,
) -> Result<Value, Fault> {
    let size = number(params, "pageSize", "pageSize")?.unwrap_or(PAGE);
    if !(1..=PAGE_MOST).contains(&size) {
        let text = format!("1 to {PAGE_MOST} is expected");
        return Err(Fault::field("pageSize", text));
    }
    let shown = Shown {
        history: history(params, "historyLength")?,
        artifacts: flag(params, "includeArtifacts", "includeArtifacts")?,
    };
    let chat = id(params, "contextId", "contextId")?;
    let state = text(params, "status", "status")?;
    let unknown = || Fault::field("pageToken", "Not a token of this list");
    let after = text(params, "pageToken", "pageToken")?
        .map(|token| place(token).ok_or_else(unknown))
        .transpose()?;
    let since = text(params, "statusTimestampAfter", "statusTimestampAfter")?
        .map(|time| {
            DateTime::parse_from_rfc3339(time)
                .map(|time| time.timestamp_millis())
                .map_err(|_| Fault::field("statusTimestampAfter", "A time is expected"))
        })
        .transpose()?;
    let (found, next, total) = match state {
        // A state no task ever has here is a filter that finds nothing.
        Some("TASK_STATE_INPUT_REQUIRED") => (Vec::new(), None, 0),
        state => {
            let listing = Listing {
                chat,
                state: state.map(state_named).transpose()?.flatten(),
                since,
                limit: size,
            };
            list(app, chats, from, &listing, after).await?
        }
    };
    let mut tasks = Vec::with_capacity(found.len());
    // One room for the whole page: a hundred answers may each have files.
    let mut room = room();
    for ask in &found {
        tasks.push(task(app, ask, shown, &mut room).await?);
    }
    let next = next.as_ref().map(token).unwrap_or_default();
    Ok(json!({"tasks":tasks,"nextPageToken":next,"pageSize":size,"totalSize":total}))
}

#[cfg(test)]
#[path = "a2a_task_tests.rs"]
pub(crate) mod tests;
