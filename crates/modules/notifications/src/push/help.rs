//! Alerts about a chat's request for staff (docs/push-notifications.md, "When somebody asks for a
//! person"): one staged row for each staff member, written in the transaction that makes the
//! request. The relay turns a row into the person's in-app alert ([`crate::help_alerts`]) and
//! into one job for each of their devices. Ids and times only: no name, reason or chat text.
use super::events::Kind;
use super::jobs::{self, Staged};
use crate::help_alerts::{self, HelpAlert};
use crate::staging::event_id;
use anyhow::Result;
use serde_json::{json, Value};
use sqlx::{Sqlite, SqliteConnection, SqlitePool, Transaction};

/// A request for staff as its alerts carry it.
#[derive(Clone, Copy, Debug)]
pub struct Request<'a> {
    pub session_id: &'a str,
    pub agent_id: &'a str,
    /// The chat's owner, whose database holds the request.
    pub owner_id: &'a str,
    pub request_id: &'a str,
    pub requested_at: i64,
    pub expires_at: i64,
}

/// What the ids of every push event of a request start with.
#[must_use]
pub fn event_prefix(owner: &str, request: &str) -> String {
    event_id(owner, &format!("help:{request}:push:"))
}

/// The deduplication key of the event that tells of the end `status` (or of `taken`) of a request:
/// what clears its alerts reads the request from it.
#[must_use]
pub fn end_key(request: &str, status: &str) -> String {
    format!("help:{request}:{status}")
}

/// The request a `help:…` event id of a chat of `owner` is about.
#[must_use]
pub fn request_of<'a>(owner: &str, event_id: &'a str) -> Option<&'a str> {
    let key = event_id.strip_prefix(owner)?.strip_prefix(":help:")?;
    key.split(':').next().filter(|request| !request.is_empty())
}

/// What the event of a request of a chat of `owner` is, after its [`event_prefix`]: `ask`, the one
/// reminder everybody gets (`remind`) or the one a person asked for (`later`).
fn step_of<'a>(owner: &str, event_id: &'a str) -> Option<&'a str> {
    let prefix = event_prefix(owner, request_of(owner, event_id)?);
    event_id.strip_prefix(prefix.as_str())?.split(':').next()
}

/// Whether `event_id` reminds of a request of a chat of `owner`.
#[must_use]
pub fn is_reminder(owner: &str, event_id: &str) -> bool {
    matches!(step_of(owner, event_id), Some("remind" | "later"))
}

/// Whether the person asked for this reminder themselves ([`bring_back`]).
#[must_use]
pub fn is_asked_for(owner: &str, event_id: &str) -> bool {
    step_of(owner, event_id) == Some("later")
}

/// Stage one alert for each of `recipients` in the chat owner's transaction. Written also while
/// push is off for everybody, because the in-app alert is made from it, and never left out for a
/// long queue: an error fails the request instead (the request's own event, staged beside it,
/// refuses a full table).
pub async fn stage(
    tx: &mut Transaction<'_, Sqlite>,
    request: &Request<'_>,
    recipients: &[String],
) -> Result<()> {
    for person in recipients {
        let id = format!(
            "{}ask:{person}",
            event_prefix(request.owner_id, request.request_id)
        );
        let new = sqlx::query("INSERT OR IGNORE INTO notification_emitted(event_id) VALUES(?)")
            .bind(&id)
            .execute(&mut **tx)
            .await?
            .rows_affected()
            == 1;
        if !new {
            continue;
        }
        sqlx::query(
            "INSERT INTO notification_stage(event_id,type,session_id,run_id,agent_id,actor,\
             payload,created_at) VALUES(?,?,?,NULL,?,'runtime',?,?)",
        )
        .bind(&id)
        .bind(Kind::Help.as_str())
        .bind(request.session_id)
        .bind(request.agent_id)
        .bind(
            json!({"v": 1, "person": person, "request": request.request_id,
                "requested_at": request.requested_at, "expires_at": request.expires_at})
            .to_string(),
        )
        .bind(i64::try_from(crate::now()).unwrap_or(i64::MAX))
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

/// One staged row as the relay hands it over.
#[derive(Clone, Copy, Debug)]
pub struct Row<'a> {
    pub event_id: &'a str,
    pub owner: &'a str,
    pub session_id: &'a str,
    pub agent_id: &'a str,
    pub event_at: i64,
    pub payload: &'a Value,
}

/// Turn a staged row into the person's in-app alert and their devices' jobs, inside the relay's
/// transaction. Returns how many jobs were queued.
pub async fn relay(conn: &mut SqliteConnection, row: Row<'_>, now: i64) -> Result<u64> {
    let (Some(person), Some(request), Some(requested_at)) = (
        row.payload["person"].as_str(),
        row.payload["request"].as_str(),
        row.payload["requested_at"].as_i64(),
    ) else {
        return Ok(0);
    };
    help_alerts::put(
        &mut *conn,
        row.session_id,
        person,
        request,
        row.agent_id,
        row.owner,
        requested_at,
    )
    .await?;
    let staged = Staged {
        event_id: row.event_id,
        kind: Kind::Help,
        person,
        owner: row.owner,
        session_id: row.session_id,
        run_id: None,
        event_at: row.event_at,
        expires_at: row.payload["expires_at"].as_i64(),
    };
    jobs::enqueue(conn, staged, now).await
}

/// Somebody took the request, or it ended: everybody's alert goes and waiting notifications are
/// dropped. A newer request of the chat keeps its own.
pub async fn clear(
    conn: &mut SqliteConnection,
    owner: &str,
    session: &str,
    request: &str,
    now: i64,
) -> Result<()> {
    help_alerts::clear_request(&mut *conn, session, request).await?;
    jobs::drop_help(conn, owner, session, request, now).await
}

/// Queue the one reminder of `request` for each of `people`. False when it went out before or the
/// request is gone: nothing is queued then.
pub async fn remind(
    conn: &mut SqliteConnection,
    request: &Request<'_>,
    people: &[String],
    now: i64,
) -> Result<bool> {
    if !help_alerts::mark_reminded(&mut *conn, request.session_id, request.request_id, now).await? {
        return Ok(false);
    }
    let prefix = event_prefix(request.owner_id, request.request_id);
    for person in people {
        let staged = Staged {
            event_id: &format!("{prefix}remind:{person}"),
            kind: Kind::Help,
            person,
            owner: request.owner_id,
            session_id: request.session_id,
            run_id: None,
            event_at: now,
            expires_at: Some(request.expires_at),
        };
        jobs::enqueue(&mut *conn, staged, now).await?;
    }
    Ok(true)
}

/// The chat whose request the device event `event_id` tells `person` of.
pub async fn chat_of(pool: &SqlitePool, person: &str, event_id: &str) -> Result<Option<String>> {
    let alerts = help_alerts::for_user(pool, person, i64::MAX).await?;
    Ok(alerts
        .into_iter()
        .find(|alert| request_of(&alert.owner_id, event_id) == Some(alert.request_id.as_str()))
        .map(|alert| alert.session_id))
}

/// Brings back a request its person put away: new in the open app, and on their devices. Whether
/// it still waits is read when it is shown or sent.
pub async fn bring_back(pool: &SqlitePool, alert: &HelpAlert, now: i64) -> Result<()> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    if help_alerts::bring_back(&mut tx, alert, now).await? {
        let prefix = event_prefix(&alert.owner_id, &alert.request_id);
        let staged = Staged {
            event_id: &format!("{prefix}later:{}:{now}", alert.user_id),
            kind: Kind::Help,
            person: &alert.user_id,
            owner: &alert.owner_id,
            session_id: &alert.session_id,
            run_id: None,
            event_at: now,
            expires_at: None,
        };
        jobs::enqueue(&mut tx, staged, now).await?;
    }
    tx.commit().await?;
    jobs::wake();
    Ok(())
}

/// The request whose alerts the event-list row `event_type`/`event_id` of `owner` ends, if any.
#[must_use]
pub fn ended<'a>(owner: &str, event_type: &str, event_id: &'a str) -> Option<&'a str> {
    let ends = matches!(
        event_type,
        "session.help_taken" | "session.help_resolved" | "session.help_cancelled"
    );
    ends.then(|| request_of(owner, event_id)).flatten()
}

#[cfg(test)]
#[path = "help_tests.rs"]
mod tests;
