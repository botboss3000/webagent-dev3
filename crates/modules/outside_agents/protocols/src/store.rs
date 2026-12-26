//! The stored asks (`outside_ask` in `app.db`). No message, answer or name is kept here: they
//! stay in the person's own chat. Times are Unix milliseconds.
use crate::callbacks_store;
use anyhow::{anyhow, Result};
use sqlx::sqlite::SqliteRow;
use sqlx::{Row as _, SqlitePool};
use std::time::{SystemTime, UNIX_EPOCH};

/// Where an ask stands.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum State {
    /// Admitted or on its way there; no run has started.
    Submitted,
    Working,
    /// The person has to do something first.
    Waiting,
    Completed,
    Failed,
    Cancelled,
    /// The message never reached the agent.
    Rejected,
}

impl State {
    pub(crate) const ALL: [Self; 7] = [
        Self::Submitted,
        Self::Working,
        Self::Waiting,
        Self::Completed,
        Self::Failed,
        Self::Cancelled,
        Self::Rejected,
    ];

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Submitted => "submitted",
            Self::Working => "working",
            Self::Waiting => "waiting",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::Rejected => "rejected",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|state| state.as_str() == value)
    }

    /// An ended state never changes, even if the person resumes the run in the app.
    #[must_use]
    pub fn ended(self) -> bool {
        !matches!(self, Self::Submitted | Self::Working | Self::Waiting)
    }
}

/// One stored ask.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Row {
    pub id: String,
    /// `None` until the chat of a first message is made.
    pub chat: Option<String>,
    /// The first run; `None` until the message is admitted.
    pub run: Option<String>,
    pub body_digest: String,
    pub state: State,
    /// Why it failed or was rejected: a fixed word, never chat text.
    pub reason: Option<String>,
    pub created_at: i64,
    pub state_at: i64,
}

pub(crate) fn millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|time| i64::try_from(time.as_millis()).ok())
        .unwrap_or_default()
}

/// Make the table. An ask whose chat leaves the app's directory goes with it; an ordinary
/// deletion keeps the directory row, so a read removes those ([`crate::read`]). Nobody can read
/// an ask once the last connection of its line is gone, so it goes with that one.
pub async fn schema(pool: &SqlitePool) -> Result<()> {
    webagent_outside_agents_host_storage::store::schema(pool).await?;
    sqlx::raw_sql(
        "CREATE TABLE IF NOT EXISTS outside_ask(
            id TEXT PRIMARY KEY,
            line_id TEXT NOT NULL,
            user_id TEXT NOT NULL,
            session_id TEXT,
            run_id TEXT,
            dedupe_key TEXT,
            body_digest TEXT NOT NULL,
            state TEXT NOT NULL CHECK(state IN ('submitted','working','waiting','completed','failed','cancelled','rejected')),
            reason TEXT,
            created_at INTEGER NOT NULL,
            state_at INTEGER NOT NULL,
            UNIQUE(line_id,dedupe_key)
        );
        CREATE INDEX IF NOT EXISTS outside_ask_list ON outside_ask(line_id,state_at DESC,id);
        CREATE INDEX IF NOT EXISTS outside_ask_chat ON outside_ask(session_id);
        CREATE INDEX IF NOT EXISTS outside_ask_live ON outside_ask(state_at)
            WHERE state IN ('submitted','working','waiting');
        CREATE TRIGGER IF NOT EXISTS outside_ask_line_gone
        AFTER DELETE ON outside_connections
        WHEN NOT EXISTS(SELECT 1 FROM outside_connections WHERE line_id=OLD.line_id)
        BEGIN
            DELETE FROM outside_ask WHERE line_id=OLD.line_id;
        END;",
    )
    .execute(pool)
    .await?;
    let has_directory: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='shared_sessions')",
    )
    .fetch_one(pool)
    .await?;
    if has_directory {
        sqlx::raw_sql(
            "CREATE TRIGGER IF NOT EXISTS outside_ask_session_deleted
             AFTER DELETE ON shared_sessions
             BEGIN
                 DELETE FROM outside_ask WHERE session_id=OLD.session_id;
             END;",
        )
        .execute(pool)
        .await?;
    }
    crate::mcp::schema(pool).await?;
    callbacks_store::schema(pool).await
}

/// A new ask; false when the line already has one under `dedupe_key`.
pub(crate) async fn insert(
    pool: &SqlitePool,
    (line, user): (&str, &str),
    dedupe_key: Option<&str>,
    row: &Row,
) -> Result<bool> {
    let made = sqlx::query(
        "INSERT INTO outside_ask(id,line_id,user_id,session_id,dedupe_key,body_digest,state,\
         created_at,state_at) VALUES(?,?,?,?,?,?,?,?,?) ON CONFLICT(line_id,dedupe_key) DO NOTHING",
    )
    .bind(&row.id)
    .bind(line)
    .bind(user)
    .bind(&row.chat)
    .bind(dedupe_key)
    .bind(&row.body_digest)
    .bind(row.state.as_str())
    .bind(row.created_at)
    .bind(row.state_at)
    .execute(pool)
    .await?;
    Ok(made.rows_affected() == 1)
}

fn row_of(row: &SqliteRow) -> Result<Row> {
    Ok(Row {
        id: row.try_get("id")?,
        chat: row.try_get("session_id")?,
        run: row.try_get("run_id")?,
        body_digest: row.try_get("body_digest")?,
        state: State::parse(row.try_get("state")?)
            .ok_or_else(|| anyhow!("Unknown state of an ask"))?,
        reason: row.try_get("reason")?,
        created_at: row.try_get("created_at")?,
        state_at: row.try_get("state_at")?,
    })
}

/// Ask `id` of `line`; one of another line is as unknown as one that never was.
pub(crate) async fn find(pool: &SqlitePool, line: &str, id: &str) -> Result<Option<Row>> {
    let row = sqlx::query("SELECT * FROM outside_ask WHERE id=? AND line_id=?")
        .bind(id)
        .bind(line)
        .fetch_optional(pool)
        .await?;
    row.as_ref().map(row_of).transpose()
}

pub(crate) async fn find_repeat(pool: &SqlitePool, line: &str, key: &str) -> Result<Option<Row>> {
    let row = sqlx::query("SELECT * FROM outside_ask WHERE line_id=? AND dedupe_key=?")
        .bind(line)
        .bind(key)
        .fetch_optional(pool)
        .await?;
    row.as_ref().map(row_of).transpose()
}

/// The asks of `line` in `chat` that were live when last looked at, newest first.
pub(crate) async fn live_in(pool: &SqlitePool, line: &str, chat: &str) -> Result<Vec<Row>> {
    let rows = sqlx::query(
        "SELECT * FROM outside_ask WHERE session_id=? AND line_id=? \
         AND state IN ('submitted','working','waiting') ORDER BY created_at DESC,rowid DESC",
    )
    .bind(chat)
    .bind(line)
    .fetch_all(pool)
    .await?;
    rows.iter().map(row_of).collect()
}

/// Which asks of a line a list shows.
#[derive(Clone, Copy)]
pub(crate) struct Listing<'a> {
    pub chat: Option<&'a str>,
    pub state: Option<State>,
    /// Changed at this time or later.
    pub since: Option<i64>,
    /// Rows of one page.
    pub limit: i64,
}

/// The conditions of a [`Listing`]; bound in this order.
const LISTED: &str = "line_id=?1 AND (?2 IS NULL OR session_id=?2) \
     AND (?3 IS NULL OR state=?3) AND (?4 IS NULL OR state_at>=?4)";

/// Up to `limit` asks of `line`, the last changed first, that stand behind `after`.
pub(crate) async fn page(
    pool: &SqlitePool,
    line: &str,
    listing: &Listing<'_>,
    after: Option<&(i64, String)>,
    limit: i64,
) -> Result<Vec<Row>> {
    let rows = sqlx::query(&format!(
        "SELECT * FROM outside_ask WHERE {LISTED} \
         AND (?5 IS NULL OR state_at<?5 OR (state_at=?5 AND id>?6)) \
         ORDER BY state_at DESC,id LIMIT ?7"
    ))
    .bind(line)
    .bind(listing.chat)
    .bind(listing.state.map(State::as_str))
    .bind(listing.since)
    .bind(after.map(|after| after.0))
    .bind(after.map(|after| after.1.as_str()))
    .bind(limit)
    .fetch_all(pool)
    .await?;
    rows.iter().map(row_of).collect()
}

pub(crate) async fn count(pool: &SqlitePool, line: &str, listing: &Listing<'_>) -> Result<i64> {
    Ok(
        sqlx::query_scalar(&format!("SELECT COUNT(*) FROM outside_ask WHERE {LISTED}"))
            .bind(line)
            .bind(listing.chat)
            .bind(listing.state.map(State::as_str))
            .bind(listing.since)
            .fetch_one(pool)
            .await?,
    )
}

/// The newest `limit` asks of `line` that were live when last looked at.
pub(crate) async fn live(pool: &SqlitePool, line: &str, limit: i64) -> Result<Vec<Row>> {
    let rows = sqlx::query(
        "SELECT * FROM outside_ask WHERE line_id=? AND state IN ('submitted','working','waiting') \
         ORDER BY state_at DESC,id LIMIT ?",
    )
    .bind(line)
    .bind(limit)
    .fetch_all(pool)
    .await?;
    rows.iter().map(row_of).collect()
}

/// Let the same words be a new question in their chat now that ask `id` has ended.
pub(crate) async fn forget_repeat(pool: &SqlitePool, id: &str) -> Result<()> {
    sqlx::query("UPDATE outside_ask SET dedupe_key=NULL WHERE id=?")
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

pub(crate) async fn set_chat(pool: &SqlitePool, id: &str, chat: &str) -> Result<()> {
    sqlx::query("UPDATE outside_ask SET session_id=? WHERE id=?")
        .bind(chat)
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

/// Keep the first run; it never changes. An admission slower than [`crate::asks::NOT_STARTED`]
/// takes back the failure that a read wrote meanwhile.
pub(crate) async fn set_run(pool: &SqlitePool, id: &str, run: &str) -> Result<()> {
    sqlx::query(
        "UPDATE outside_ask SET run_id=?,\
         state=CASE WHEN reason='not_started' THEN 'submitted' ELSE state END,\
         reason=CASE WHEN reason='not_started' THEN NULL ELSE reason END \
         WHERE id=? AND run_id IS NULL",
    )
    .bind(run)
    .bind(id)
    .execute(pool)
    .await?;
    Ok(())
}

/// Move `row` on, and note what its call-backs are to be told in the same transaction. False when
/// somebody else did so first.
pub(crate) async fn set_state(
    pool: &SqlitePool,
    row: &Row,
    state: State,
    reason: Option<&str>,
) -> Result<bool> {
    let at = millis();
    let mut tx = pool.begin().await?;
    let moved = sqlx::query(
        "UPDATE outside_ask SET state=?,reason=?,state_at=? WHERE id=? AND state=? AND run_id IS ?",
    )
    .bind(state.as_str())
    .bind(reason)
    .bind(at)
    .bind(&row.id)
    .bind(row.state.as_str())
    .bind(&row.run)
    .execute(&mut *tx)
    .await?
    .rows_affected()
        == 1;
    // What waits for the person is told by request, not by state (`callbacks_sender`).
    if moved && state != State::Waiting {
        let event = format!("{}:{at}", state.as_str());
        callbacks_store::stage(&mut tx, &row.id, &event, at / 1000).await?;
    }
    tx.commit().await?;
    Ok(moved)
}

pub(crate) async fn delete(pool: &SqlitePool, id: &str) -> Result<()> {
    sqlx::query("DELETE FROM outside_ask WHERE id=?")
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;
