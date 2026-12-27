//! What became of the messages an agent's review looked at, for the agent's owner
//! (docs/manager.md, "What the owner sees"). One row per verdict in the agent's own database,
//! never the message: its text stays in the sender's chat and is read there each time.
use anyhow::Result;
use serde_json::{json, Value};
use sqlx::{Row, SqlitePool};

/// The table, created with the other tables of an agent's database.
pub const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS review_outcomes(
    seq INTEGER PRIMARY KEY AUTOINCREMENT, review_id TEXT NOT NULL UNIQUE,
    session_id TEXT NOT NULL, owner_id TEXT NOT NULL, decided_at INTEGER NOT NULL,
    status TEXT NOT NULL CHECK(status IN ('acceptable','unacceptable','review_error')),
    decided_by TEXT, confidence REAL, failure TEXT,
    not_reviewed INTEGER NOT NULL DEFAULT 0 CHECK(not_reviewed IN (0,1)),
    wrong_by TEXT, wrong_at INTEGER);
    CREATE INDEX IF NOT EXISTS review_outcomes_time ON review_outcomes(decided_at);";

/// One finished review, as it is saved.
#[derive(Debug, Clone, Copy)]
pub struct Outcome<'a> {
    pub review_id: &'a str,
    pub session_id: &'a str,
    /// Whose account holds the chat.
    pub owner_id: &'a str,
    /// `acceptable`, `unacceptable` or `review_error`.
    pub status: &'a str,
    /// Which model of the job decided: `decision` or `text`.
    pub decided_by: Option<&'a str>,
    /// How sure the decision model was, when it decided.
    pub confidence: Option<f64>,
    /// Why the review failed, in fixed words.
    pub failure: Option<&'a str>,
    /// It reached the agent without a review.
    pub not_reviewed: bool,
}

/// A refused or failed message on the owner's list.
#[derive(Debug, Clone)]
pub struct Listed {
    pub seq: i64,
    pub review_id: String,
    pub session_id: String,
    pub decided_at: i64,
    pub status: String,
    pub decided_by: Option<String>,
    pub confidence: Option<f64>,
    pub failure: Option<String>,
    /// Someone who edits the agent said that refusing it was wrong.
    pub wrong: bool,
}

/// The first second still kept at `now`.
pub fn kept_since(keep_days: u32, now: i64) -> i64 {
    now - i64::from(keep_days) * 86_400
}

/// Saves `outcome` once and removes the rows older than `keep_days`.
pub async fn record(
    pool: &SqlitePool,
    outcome: &Outcome<'_>,
    keep_days: u32,
    now: i64,
) -> Result<()> {
    let mut tx = pool.begin().await?;
    sqlx::query(
        "INSERT INTO review_outcomes(review_id,session_id,owner_id,decided_at,status,decided_by,
         confidence,failure,not_reviewed) VALUES(?,?,?,?,?,?,?,?,?) ON CONFLICT(review_id) DO NOTHING",
    )
    .bind(outcome.review_id)
    .bind(outcome.session_id)
    .bind(outcome.owner_id)
    .bind(now)
    .bind(outcome.status)
    .bind(outcome.decided_by)
    .bind(outcome.confidence)
    .bind(outcome.failure)
    .bind(outcome.not_reviewed)
    .execute(&mut *tx)
    .await?;
    sqlx::query("DELETE FROM review_outcomes WHERE decided_at<?")
        .bind(kept_since(keep_days, now))
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

/// How many messages since `since` were accepted, refused, failed, passed on without a review
/// and refused by mistake.
pub async fn counts(pool: &SqlitePool, since: i64) -> Result<Value> {
    let (accepted, refused, failed, not_reviewed, wrong): (i64, i64, i64, i64, i64) =
        sqlx::query_as(
            "SELECT COUNT(CASE WHEN status='acceptable' AND not_reviewed=0 THEN 1 END),
             COUNT(CASE WHEN status='unacceptable' THEN 1 END),
             COUNT(CASE WHEN status='review_error' THEN 1 END),
             COUNT(CASE WHEN not_reviewed=1 THEN 1 END),
             COUNT(wrong_at) FROM review_outcomes WHERE decided_at>=?",
        )
        .bind(since)
        .fetch_one(pool)
        .await?;
    Ok(
        json!({"accepted":accepted,"refused":refused,"failed":failed,"not_reviewed":not_reviewed,
        "wrong":wrong}),
    )
}

/// At most `limit` refused and failed messages since `since`, newest first, from before row
/// `before`.
pub async fn refused(
    pool: &SqlitePool,
    since: i64,
    before: Option<i64>,
    limit: i64,
) -> Result<Vec<Listed>> {
    let rows = sqlx::query(
        "SELECT seq,review_id,session_id,decided_at,status,decided_by,confidence,failure,
         wrong_at IS NOT NULL AS wrong FROM review_outcomes
         WHERE status<>'acceptable' AND decided_at>=? AND seq<? ORDER BY seq DESC LIMIT ?",
    )
    .bind(since)
    .bind(before.unwrap_or(i64::MAX))
    .bind(limit)
    .fetch_all(pool)
    .await?;
    rows.iter()
        .map(|row| {
            Ok(Listed {
                seq: row.try_get("seq")?,
                review_id: row.try_get("review_id")?,
                session_id: row.try_get("session_id")?,
                decided_at: row.try_get("decided_at")?,
                status: row.try_get("status")?,
                decided_by: row.try_get("decided_by")?,
                confidence: row.try_get("confidence")?,
                failure: row.try_get("failure")?,
                wrong: row.try_get("wrong")?,
            })
        })
        .collect()
}

/// Notes that `user` finds the refusal in row `seq` wrong, or takes that back. False when there
/// is no such refused message.
pub async fn mark(pool: &SqlitePool, seq: i64, user: &str, wrong: bool, now: i64) -> Result<bool> {
    let changed = sqlx::query(
        "UPDATE review_outcomes SET wrong_by=?,wrong_at=? WHERE seq=? AND status='unacceptable'",
    )
    .bind(wrong.then_some(user))
    .bind(wrong.then_some(now))
    .bind(seq)
    .execute(pool)
    .await?;
    Ok(changed.rows_affected() == 1)
}
