//! The tables of messaging app connections, in the application database (docs/channels.md,
//! section "Records"). Plain columns hold ids, states, digests and times only; every text, name
//! and address is sealed in `value`. Each table is written only here, and every state change is
//! one `UPDATE … WHERE state=…`, so two workers never both move the same row.
//!
//! A message goes `received` → `admitted` (its run known) → `answered` (its answer parts are in
//! the outbox, in the same transaction) or `done` (a command, a refusal). An outbox part goes
//! `due` → `sending` → `sent`, back to `due` only when the messaging app clearly did not take it,
//! else `unknown` and never again. A restart turns every `sending` part into `unknown`.
mod connections;
mod inbox;
mod outbox;
mod people;
#[cfg(test)]
mod tests;

pub use connections::{
    add_connection, connection, connections_of, remove_connection, set_state, Connection,
    NewConnection,
};
pub use inbox::{admitted, finish, live, receive, Inbox};
pub use outbox::{answer, due, sending_after_restart, settle, take, Outbox, Part, Settled};
pub use people::{block, person, tell_once, touch, Person};

use anyhow::Result;
use sqlx::SqlitePool;

/// Rows one clean-up statement deletes at most.
const PASS_ROWS: i64 = 500;

/// Create the tables.
pub async fn schema(pool: &SqlitePool) -> Result<()> {
    sqlx::raw_sql(
        "CREATE TABLE IF NOT EXISTS channel_connections(
            id TEXT PRIMARY KEY,agent_id TEXT NOT NULL,app TEXT NOT NULL,state TEXT NOT NULL,
            account_digest BLOB NOT NULL UNIQUE,hook_digest BLOB NOT NULL,
            revision INTEGER NOT NULL,created_at INTEGER NOT NULL,updated_at INTEGER NOT NULL,
            removed_at INTEGER,value BLOB NOT NULL);
        CREATE INDEX IF NOT EXISTS channel_connections_agent ON channel_connections(agent_id,state);
        CREATE TABLE IF NOT EXISTS channel_people(
            id TEXT PRIMARY KEY,connection_id TEXT NOT NULL,sender_digest BLOB NOT NULL,
            user_id TEXT NOT NULL,state TEXT NOT NULL,created_at INTEGER NOT NULL,
            last_in_at INTEGER NOT NULL,told_at INTEGER,value BLOB NOT NULL,
            UNIQUE(connection_id,sender_digest));
        CREATE INDEX IF NOT EXISTS channel_people_user ON channel_people(user_id);
        CREATE INDEX IF NOT EXISTS channel_people_quiet ON channel_people(last_in_at);
        CREATE TABLE IF NOT EXISTS channel_inbox(
            id TEXT PRIMARY KEY,connection_id TEXT NOT NULL,provider_id TEXT NOT NULL,
            state TEXT NOT NULL,person_id TEXT,run_id TEXT,received_at INTEGER NOT NULL,
            state_at INTEGER NOT NULL,value BLOB NOT NULL,UNIQUE(connection_id,provider_id));
        CREATE INDEX IF NOT EXISTS channel_inbox_live ON channel_inbox(state,received_at)
            WHERE state IN ('received','admitted');
        CREATE INDEX IF NOT EXISTS channel_inbox_end ON channel_inbox(state_at)
            WHERE state IN ('answered','done');
        CREATE TABLE IF NOT EXISTS channel_outbox(
            id TEXT PRIMARY KEY,inbox_id TEXT NOT NULL,connection_id TEXT NOT NULL,
            kind TEXT NOT NULL,part INTEGER NOT NULL,state TEXT NOT NULL,due_at INTEGER NOT NULL,
            tries INTEGER NOT NULL DEFAULT 0,state_at INTEGER NOT NULL,value BLOB NOT NULL,
            UNIQUE(inbox_id,kind,part));
        CREATE INDEX IF NOT EXISTS channel_outbox_due ON channel_outbox(state,due_at)
            WHERE state IN ('due','sending');
        CREATE INDEX IF NOT EXISTS channel_outbox_end ON channel_outbox(state_at)
            WHERE state IN ('sent','failed','unknown');",
    )
    .execute(pool)
    .await?;
    Ok(())
}

/// Delete finished rows older than `days` and forget senders silent for `quiet_days`, at most
/// [`PASS_ROWS`] each; whether more may be left. A forgotten sender's guest account is left to
/// the guest clean-up, which removes it by its own rules.
pub async fn clean(pool: &SqlitePool, now: i64, days: i64, quiet_days: i64) -> Result<bool> {
    let before = now - days * 86_400;
    let quiet = now - quiet_days * 86_400;
    let mut more = false;
    for statement in [
        "DELETE FROM channel_inbox WHERE id IN (SELECT id FROM channel_inbox \
         WHERE state IN ('answered','done') AND state_at<? LIMIT ?)",
        "DELETE FROM channel_outbox WHERE id IN (SELECT id FROM channel_outbox \
         WHERE state IN ('sent','failed','unknown') AND state_at<? LIMIT ?)",
    ] {
        let gone = sqlx::query(statement)
            .bind(before)
            .bind(PASS_ROWS)
            .execute(pool)
            .await?
            .rows_affected();
        more |= gone >= u64::try_from(PASS_ROWS)?;
    }
    let gone = sqlx::query(
        "DELETE FROM channel_people WHERE id IN (SELECT id FROM channel_people \
         WHERE state='visitor' AND last_in_at<? LIMIT ?)",
    )
    .bind(quiet)
    .bind(PASS_ROWS)
    .execute(pool)
    .await?
    .rows_affected();
    Ok(more || gone >= u64::try_from(PASS_ROWS)?)
}
