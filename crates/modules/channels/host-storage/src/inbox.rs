//! `channel_inbox`: one row per delivery from the messaging app, keyed by the app's own id, so a
//! repeat finds the row that is there and adds nothing.
use anyhow::Result;
use serde_json::Value;
use sqlx::Row;
use webagent_host_core::StoreCore;

#[derive(Clone, Debug)]
pub struct Inbox {
    pub id: String,
    pub connection_id: String,
    /// `received` or `admitted` for live rows.
    pub state: String,
    pub person_id: Option<String>,
    pub run_id: Option<String>,
    pub received_at: i64,
    /// What the update said, as the worker needs it.
    pub detail: Value,
}

/// Keep delivery `provider_id` of `connection`; false when it was kept before (a repeat).
pub async fn receive(
    store: &StoreCore,
    id: &str,
    connection: &str,
    provider_id: &str,
    detail: &Value,
    now: i64,
) -> Result<bool> {
    let added = sqlx::query(
        "INSERT OR IGNORE INTO channel_inbox(id,connection_id,provider_id,state,received_at,\
         state_at,value) VALUES(?,?,?,'received',?,?,?)",
    )
    .bind(id)
    .bind(connection)
    .bind(provider_id)
    .bind(now)
    .bind(now)
    .bind(store.seal(detail)?)
    .execute(&store.app_pool)
    .await?;
    Ok(added.rows_affected() == 1)
}

/// The oldest live rows, at most `most`.
pub async fn live(store: &StoreCore, most: i64) -> Result<Vec<Inbox>> {
    let rows = sqlx::query(
        "SELECT id,connection_id,state,person_id,run_id,received_at,value FROM channel_inbox \
         WHERE state IN ('received','admitted') ORDER BY received_at,id LIMIT ?",
    )
    .bind(most)
    .fetch_all(&store.app_pool)
    .await?;
    rows.iter()
        .map(|row| {
            Ok(Inbox {
                id: row.get("id"),
                connection_id: row.get("connection_id"),
                state: row.get("state"),
                person_id: row.get("person_id"),
                run_id: row.get("run_id"),
                received_at: row.get("received_at"),
                detail: store.unseal(&row.get::<Vec<u8>, _>("value"))?,
            })
        })
        .collect()
}

/// Row `id`, still `received`, was admitted as run `run` of sender `person`; false when
/// another worker moved it first.
pub async fn admitted(
    store: &StoreCore,
    id: &str,
    person: &str,
    run: &str,
    now: i64,
) -> Result<bool> {
    let changed = sqlx::query(
        "UPDATE channel_inbox SET state='admitted',person_id=?,run_id=?,state_at=? \
         WHERE id=? AND state='received'",
    )
    .bind(person)
    .bind(run)
    .bind(now)
    .bind(id)
    .execute(&store.app_pool)
    .await?;
    Ok(changed.rows_affected() == 1)
}

/// Row `id` needs nothing more and sends nothing (dropped, refused in silence); false when it
/// was not in `from` any more.
pub async fn finish(store: &StoreCore, id: &str, from: &str, now: i64) -> Result<bool> {
    let changed =
        sqlx::query("UPDATE channel_inbox SET state='done',state_at=? WHERE id=? AND state=?")
            .bind(now)
            .bind(id)
            .bind(from)
            .execute(&store.app_pool)
            .await?;
    Ok(changed.rows_affected() == 1)
}
