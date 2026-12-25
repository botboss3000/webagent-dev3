//! Requests an agent puts to the person of a chat, and how their answer reaches the agent.
//!
//! A chat has one panel slot (`module_state:core_ui:{sid}`). A request in it that waits for the
//! person (a credential, Git access, a website) ends exactly once: answered, closed, or replaced
//! by a newer request. The transaction that ends it also stages a background notice, so the agent
//! goes on by itself as it does after a finished background call. The person never has to write.
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use sqlx::{Sqlite, Transaction};
use webagent_chat::messaging::NOTICE_PREFIX;
use webagent_host_core::{now, StoreCore};

use requests::{State, Told};

pub mod hold;
pub mod messages;
pub mod requests;

/// The `source` of a notice that carries the person's answer to a request of the agent.
pub const SOURCE: &str = "request";

/// What [`open_panel`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Opened {
    /// The panel is in the slot.
    Opened,
    /// A request that waits for the person was left in place; nothing was written.
    Kept,
    /// This very request has already ended (a repeated call); nothing was written.
    Ended,
}

/// How the person ended a request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// They answered; the text says what they decided, never a secret value.
    Answered(String),
    /// They closed the panel without an answer.
    Closed,
}

/// The person's answer as the agent will read it.
#[derive(Clone, Copy, Debug)]
pub struct Notice<'a> {
    /// Names the request once in the person's store; a second notice with it is not delivered.
    pub event: &'a str,
    /// The run that asked: the run that goes on starts with its step count.
    pub run_id: Option<&'a str>,
    pub title: &'a str,
    pub status: &'a str,
    pub reply: &'a str,
}

fn slot(sid: &str) -> String {
    format!("module_state:core_ui:{sid}")
}

/// Whether the panel `state` is a request that waits for the person. Page requests and the
/// hand-over card of a delegation are not.
pub fn waits(state: &Value) -> bool {
    matches!(
        state["destination"].as_str(),
        Some("credential" | "access_grant" | "site_allow")
    ) && state["request_id"].is_string()
}

/// The request in a few words, from its checked fields only (never the agent's free text).
fn subject(state: &Value) -> String {
    let text = |field: &str| state[field].as_str().unwrap_or_default();
    match text("destination") {
        "credential" => format!("credential {}", text("credential_name")),
        "site_allow" => format!("website {}", text("host")),
        _ => {
            let provider = if text("provider") == "gitlab" {
                "GitLab"
            } else {
                "GitHub"
            };
            if text("mode") == "revoke" {
                format!("removal of {provider} access")
            } else {
                format!("{provider} access")
            }
        }
    }
}

async fn read_slot(
    tx: &mut Transaction<'_, Sqlite>,
    store: &StoreCore,
    sid: &str,
) -> Result<Value> {
    let raw: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
        .bind(slot(sid))
        .fetch_optional(&mut **tx)
        .await?;
    Ok(raw
        .map(|raw| store.unseal(&raw))
        .transpose()?
        .unwrap_or_else(|| json!({"revision":0,"state":{}})))
}

/// Sealed like every module state, also where records are stored as plain text.
async fn write_slot(
    tx: &mut Transaction<'_, Sqlite>,
    store: &StoreCore,
    sid: &str,
    mut saved: Value,
    state: Value,
) -> Result<()> {
    saved["state"] = state;
    saved["revision"] = json!(saved["revision"].as_u64().unwrap_or(0) + 1);
    sqlx::query(
        "INSERT INTO docs(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
    )
    .bind(slot(sid))
    .bind(store.seal(&saved)?)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Stage `notice` for chat `sid` in the caller's transaction. The dispatcher delivers it once;
/// wake it after the commit.
pub async fn stage_notice(
    tx: &mut Transaction<'_, Sqlite>,
    store: &StoreCore,
    sid: &str,
    notice: Notice<'_>,
) -> Result<()> {
    stage(tx, store, sid, notice, None).await
}

/// End stored request `row` as `to`, if an outside agent's run made it, and stage `notice`, in
/// the caller's transaction. A direct call has no model to read a notice: there the outcome
/// stays on the row only.
pub async fn end_request(
    tx: &mut Transaction<'_, Sqlite>,
    store: &StoreCore,
    sid: &str,
    row: &str,
    to: State,
    notice: Notice<'_>,
) -> Result<()> {
    match requests::end_in(tx, store, row, to, notice.reply).await? {
        Told::NoRow => stage(tx, store, sid, notice, None).await,
        Told::ByNotice => stage(tx, store, sid, notice, Some(row)).await,
        Told::OnRow => Ok(()),
    }
}

async fn stage(
    tx: &mut Transaction<'_, Sqlite>,
    store: &StoreCore,
    sid: &str,
    notice: Notice<'_>,
    row: Option<&str>,
) -> Result<()> {
    let event = notice.event;
    let key = format!("{NOTICE_PREFIX}{sid}:{event}");
    let document = json!({"source":SOURCE,"title":notice.title,"status":notice.status,
        "reply":notice.reply,"asked_by_run":notice.run_id,"request_row":row,"key":key,"event_key":event,
        "session_id":sid,"created_at":now()});
    store.write_document(tx, &key, &document).await
}

/// How request `request_id` of chat `sid` ended (`answered`, `closed` or `replaced`), from its
/// notice or, once that was delivered, from the receipt; `None` while it has not ended.
pub async fn ended_as(
    tx: &mut Transaction<'_, Sqlite>,
    store: &StoreCore,
    sid: &str,
    request_id: &str,
) -> Result<Option<String>> {
    let raw: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT value FROM docs WHERE key IN (?,?) LIMIT 1")
            .bind(format!("{NOTICE_PREFIX}{sid}:request:{request_id}"))
            .bind(format!("receipt:background_notice:request:{request_id}"))
            .fetch_optional(&mut **tx)
            .await?;
    let Some(raw) = raw else {
        // A direct call's request ends without a notice.
        return requests::ended_as(tx, request_id).await;
    };
    let status = store.unseal(&raw)?["status"].as_str().map(str::to_owned);
    Ok(Some(status.unwrap_or_default()))
}

async fn end(
    tx: &mut Transaction<'_, Sqlite>,
    store: &StoreCore,
    sid: &str,
    state: &Value,
    to: State,
    reply: &str,
) -> Result<()> {
    let request = state["request_id"]
        .as_str()
        .ok_or_else(|| anyhow!("Request identity missing"))?;
    end_request(
        tx,
        store,
        sid,
        request,
        to,
        Notice {
            event: &format!("request:{request}"),
            run_id: state["run_id"].as_str(),
            title: &format!("Request: {}", subject(state)),
            status: requests::told_status(to),
            reply,
        },
    )
    .await
}

/// Put the panel `state` in the slot of chat `sid`, in the caller's transaction. A request that
/// waits for the person is only replaced by another one, and the agent is told; any other panel
/// leaves it in place. Opening the same request again changes nothing, also after it ended.
pub async fn open_panel_in(
    tx: &mut Transaction<'_, Sqlite>,
    store: &StoreCore,
    sid: &str,
    state: &Value,
) -> Result<Opened> {
    let saved = read_slot(tx, store, sid).await?;
    let held = &saved["state"];
    if held["request_id"].is_string() && held["request_id"] == state["request_id"] {
        return Ok(Opened::Opened);
    }
    if waits(state) {
        let request_id = state["request_id"].as_str().unwrap_or_default();
        if ended_as(tx, store, sid, request_id).await?.is_some() {
            return Ok(Opened::Ended);
        }
    }
    if waits(held) {
        if !waits(state) {
            return Ok(Opened::Kept);
        }
        let reply = format!(
            "Another request took the place of the one for {}. Ask again after that one is \
             answered, if you still need it.",
            subject(held)
        );
        end(tx, store, sid, held, State::Replaced, &reply).await?;
    }
    write_slot(tx, store, sid, saved, state.clone()).await?;
    if waits(state) {
        requests::panel_opened_in(tx, store, sid, state, &subject(state)).await?;
    }
    Ok(Opened::Opened)
}

/// [`open_panel_in`] in a transaction of its own.
pub async fn open_panel(store: &StoreCore, sid: &str, state: &Value) -> Result<Opened> {
    let mut tx = store.pool.begin_with("BEGIN IMMEDIATE").await?;
    let opened = open_panel_in(&mut tx, store, sid, state).await?;
    tx.commit().await?;
    Ok(opened)
}

/// End request `request_id` of chat `sid` in the caller's transaction: empty the slot on every
/// device and stage the outcome for the agent. False when the slot no longer holds it.
pub async fn close_panel_in(
    tx: &mut Transaction<'_, Sqlite>,
    store: &StoreCore,
    sid: &str,
    request_id: &str,
    outcome: &Outcome,
) -> Result<bool> {
    let saved = read_slot(tx, store, sid).await?;
    let state = saved["state"].clone();
    if !waits(&state) || state["request_id"] != request_id {
        return Ok(false);
    }
    let closed;
    let (to, reply) = match outcome {
        Outcome::Answered(text) => (State::Completed, text.as_str()),
        Outcome::Closed => {
            closed = format!(
                "The person closed the request for {} without answering. Do not ask again \
                 unless they bring it up.",
                subject(&state)
            );
            (State::Dismissed, closed.as_str())
        }
    };
    end(tx, store, sid, &state, to, reply).await?;
    write_slot(tx, store, sid, saved, json!({})).await?;
    Ok(true)
}

/// [`close_panel_in`] in a transaction of its own.
pub async fn close_panel(
    store: &StoreCore,
    sid: &str,
    request_id: &str,
    outcome: &Outcome,
) -> Result<bool> {
    let mut tx = store.pool.begin_with("BEGIN IMMEDIATE").await?;
    let closed = close_panel_in(&mut tx, store, sid, request_id, outcome).await?;
    tx.commit().await?;
    Ok(closed)
}

#[cfg(test)]
mod tests;
