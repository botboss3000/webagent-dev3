//! A person's Stop holds the outside agent they stopped until they let it go on
//! (docs/outside-agents.md): one waiting `continue` request for each client and agent, found by
//! its `hold_key`. It waits without an end.
use anyhow::Result;
use serde_json::{json, Value};
use sqlx::SqliteConnection;
use webagent_host_core::{uuid, StoreCore};

use crate::requests::{open_in, settle_in, NewRequest, State};

/// The `kind` of a request to let a stopped outside agent go on.
pub const CONTINUE: &str = "continue";

/// A hold that stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hold {
    pub request_id: String,
    pub key: String,
    /// The chat in which the person pressed Stop.
    pub session_id: String,
}

/// Hold the client that `key` names, stopped in chat `sid`; `outside` names its connection and
/// way. A second Stop keeps the request that already waits. Returns the request's id.
pub async fn hold(store: &StoreCore, key: &str, sid: &str, outside: &Value) -> Result<String> {
    let mut tx = store.pool.begin_with("BEGIN IMMEDIATE").await?;
    if let Some(standing) = holding(&mut tx, key).await? {
        return Ok(standing);
    }
    let id = uuid();
    open_in(
        &mut tx,
        store,
        &NewRequest {
            id: &id,
            session_id: sid,
            run_id: "",
            call_id: "",
            kind: CONTINUE,
            outside,
            expires_at: None,
            tool: "",
            need: "Let the outside agent go on.",
        },
    )
    .await?;
    sqlx::query("UPDATE person_requests SET hold_key=? WHERE id=?")
        .bind(key)
        .bind(&id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(id)
}

/// The request that holds the client `key` names. A start of work asks in the transaction that
/// stores it, so no work slips in beside a Stop.
pub async fn holding(conn: &mut SqliteConnection, key: &str) -> Result<Option<String>> {
    Ok(
        sqlx::query_scalar("SELECT id FROM person_requests WHERE hold_key=? AND state='waiting'")
            .bind(key)
            .fetch_optional(conn)
            .await?,
    )
}

/// Every hold of this person that stands.
pub async fn standing(store: &StoreCore) -> Result<Vec<Hold>> {
    let rows: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT id,hold_key,session_id FROM person_requests \
         WHERE state='waiting' AND hold_key IS NOT NULL",
    )
    .fetch_all(&store.pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(request_id, key, session_id)| Hold {
            request_id,
            key,
            session_id,
        })
        .collect())
}

/// Hold `id` as it was stored, also after it ended: the hold and whether it still stands.
pub async fn stored(store: &StoreCore, id: &str) -> Result<Option<(Hold, bool)>> {
    let row: Option<(String, String, String)> = sqlx::query_as(
        "SELECT hold_key,session_id,state FROM person_requests \
         WHERE id=? AND kind=? AND hold_key IS NOT NULL",
    )
    .bind(id)
    .bind(CONTINUE)
    .fetch_optional(&store.pool)
    .await?;
    Ok(row.map(|(key, session_id, state)| {
        let hold = Hold {
            request_id: id.to_owned(),
            key,
            session_id,
        };
        (hold, state == State::Waiting.name())
    }))
}

/// The person lets the client of hold `id` go on. Pressed twice, the second changes nothing.
pub async fn release(store: &StoreCore, id: &str) -> Result<()> {
    let mut tx = store.pool.begin_with("BEGIN IMMEDIATE").await?;
    settle_in(&mut tx, store, id, State::Completed, &json!({})).await?;
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
#[path = "hold_tests.rs"]
mod tests;
