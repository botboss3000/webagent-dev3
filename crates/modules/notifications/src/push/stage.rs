//! Writing a push event in the transaction that saves its run (`docs/push-notifications.md`,
//! "From the run to the queue"). The staged row holds ids and times and the recipient only;
//! the relay turns it into one job per device instead of an event-list row
//! ([`super::jobs::enqueue`]). A push never makes a run's save fail: a full staging table, a
//! setting that is off or any error here skips the push.
use super::events::run_event;
use super::settings::{Audience, Settings};
use crate::outbox::Source;
use anyhow::Result;
use serde_json::{json, Value};
use sqlx::{Sqlite, Transaction};

/// Staged rows at or above which pushes are skipped (today's event refuses the save at 10,000).
const MAX_STAGED: i64 = 9_000;

/// Stage the push event the saved `run` gives, if any, under the live audience setting.
pub async fn stage(tx: &mut Transaction<'_, Sqlite>, source: &Source<'_>, run: &Value) {
    // The JSON check first: most saves give no event and cost no SQL and no file read.
    if run_event(run, source.user_id).is_none() {
        return;
    }
    let _ = stage_with(tx, source, run, Settings::live().audience).await;
}

/// [`stage`] with the audience given. Returns whether a row was staged.
pub async fn stage_with(
    tx: &mut Transaction<'_, Sqlite>,
    source: &Source<'_>,
    run: &Value,
    audience: Audience,
) -> Result<bool> {
    let Some(event) = run_event(run, source.user_id) else {
        return Ok(false);
    };
    let (Some(session), Some(run_id)) = (run["session_id"].as_str(), run["id"].as_str()) else {
        return Ok(false);
    };
    if audience == Audience::Off {
        return Ok(false);
    }
    let staged: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM notification_stage")
        .fetch_one(&mut **tx)
        .await?;
    if staged >= MAX_STAGED {
        return Ok(false);
    }
    let event_id = crate::staging::event_id(source.user_id, &event.key);
    let new = sqlx::query("INSERT OR IGNORE INTO notification_emitted(event_id) VALUES(?)")
        .bind(&event_id)
        .execute(&mut **tx)
        .await?
        .rows_affected()
        == 1;
    if !new {
        return Ok(false);
    }
    let agent = run["agent_id"].as_str().unwrap_or(source.agent_id);
    sqlx::query(
        "INSERT INTO notification_stage(event_id,type,session_id,run_id,agent_id,actor,payload,\
         created_at) VALUES(?,?,?,?,?,'runtime',?,?)",
    )
    .bind(&event_id)
    .bind(event.kind.as_str())
    .bind(session)
    .bind(run_id)
    .bind(agent)
    .bind(json!({"v": 1, "person": event.person}).to_string())
    .bind(i64::try_from(crate::now()).unwrap_or(i64::MAX))
    .execute(&mut **tx)
    .await?;
    Ok(true)
}
