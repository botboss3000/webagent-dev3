//! The one writer of `mail_outbox`: queueing (with the durable caps), the sender's claim and
//! outcome, counts for the administrator, and retention.
//!
//! Plain columns hold ids, kinds, times, counts, statuses and a keyed lookup value of the
//! address (no content); the address, subject and body are one sealed `content` value, deleted
//! as soon as the mail is sent, given up or dropped. Finished rows (counts only) are deleted
//! 7 days later, in bounded batches whenever mail is queued or the sender runs.
use anyhow::{bail, Result};
use serde_json::{json, Value};
use sqlx::{Row, SqliteConnection, SqlitePool};

use super::Limits;

/// Kinds of account mail; anything else is refused at queue time.
pub const KINDS: [&str; 8] = [
    "test",
    "verify_email",
    "address_in_use",
    "address_changed",
    "password_reset",
    "password_changed",
    "recovery_code_used",
    "push_device_added",
];
/// How long finished rows (counts only) are kept.
pub const RETENTION_SECONDS: i64 = 7 * 24 * 60 * 60;
/// Most rows one retention pass changes.
const PRUNE_ROWS: i64 = 500;

/// Create the outbox table and its indexes in the application database.
pub async fn schema(pool: &SqlitePool) -> Result<()> {
    sqlx::raw_sql(
        "CREATE TABLE IF NOT EXISTS mail_outbox(id INTEGER PRIMARY KEY AUTOINCREMENT,
            user_id TEXT NOT NULL,kind TEXT NOT NULL,to_lookup BLOB NOT NULL,
            created_at INTEGER NOT NULL,next_try_at INTEGER NOT NULL,expires_at INTEGER NOT NULL,
            attempts INTEGER NOT NULL DEFAULT 0,status TEXT NOT NULL,finished_at INTEGER,
            last_error TEXT,content BLOB);
        CREATE INDEX IF NOT EXISTS mail_outbox_due ON mail_outbox(status,next_try_at);
        CREATE INDEX IF NOT EXISTS mail_outbox_created ON mail_outbox(created_at);
        CREATE INDEX IF NOT EXISTS mail_outbox_to ON mail_outbox(to_lookup,created_at);
        CREATE INDEX IF NOT EXISTS mail_outbox_finished ON mail_outbox(finished_at)
            WHERE finished_at IS NOT NULL;",
    )
    .execute(pool)
    .await?;
    Ok(())
}

/// One mail to queue. `content` is the sealed [`super::Message`]; `to_lookup` the keyed
/// lookup value of its address (the caps count by it without decrypting anything).
pub struct NewMail<'a> {
    pub user_id: &'a str,
    pub kind: &'static str,
    pub to_lookup: &'a [u8],
    /// After this Unix time the mail is dropped instead of sent (its link no longer works).
    pub expires_at: i64,
    pub content: Vec<u8>,
}

/// Whether a mail was queued or held back by a cap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Queued {
    Queued,
    /// A cap was reached: a content-free row is kept so the administrator sees the count.
    Held,
}

async fn count(
    conn: &mut SqliteConnection,
    sql: &str,
    lookup: Option<&[u8]>,
    since: i64,
) -> Result<i64> {
    let mut query = sqlx::query_scalar::<sqlx::Sqlite, i64>(sql);
    if let Some(lookup) = lookup {
        query = query.bind(lookup);
    }
    Ok(query.bind(since).fetch_one(conn).await?)
}

/// Queue `mail` inside the caller's write transaction, unless a cap in `limits` is reached.
/// Held mails count toward nothing.
pub async fn queue(
    conn: &mut SqliteConnection,
    limits: &Limits,
    mail: NewMail<'_>,
    now: i64,
) -> Result<Queued> {
    if !KINDS.contains(&mail.kind) || mail.to_lookup.is_empty() {
        bail!("Unsupported mail");
    }
    prune(conn, now).await?;
    const ALL: &str = "SELECT COUNT(*) FROM mail_outbox WHERE created_at>? AND status!='held'";
    const TO: &str =
        "SELECT COUNT(*) FROM mail_outbox WHERE to_lookup=? AND created_at>? AND status!='held'";
    let lookup = Some(mail.to_lookup);
    let held = count(conn, ALL, None, now - 60).await? >= limits.per_minute
        || count(conn, ALL, None, now - 86_400).await? >= limits.per_day
        || count(conn, TO, lookup, now - 3_600).await? >= limits.per_address_per_hour
        || count(conn, TO, lookup, now - 86_400).await? >= limits.per_address_per_day;
    let (status, content, finished) = if held {
        ("held", None, Some(now))
    } else {
        ("queued", Some(mail.content), None)
    };
    sqlx::query(
        "INSERT INTO mail_outbox(user_id,kind,to_lookup,created_at,next_try_at,expires_at,\
         status,finished_at,content) VALUES(?,?,?,?,?,?,?,?,?)",
    )
    .bind(mail.user_id)
    .bind(mail.kind)
    .bind(mail.to_lookup)
    .bind(now)
    .bind(now)
    .bind(mail.expires_at)
    .bind(status)
    .bind(finished)
    .bind(content)
    .execute(conn)
    .await?;
    Ok(if held { Queued::Held } else { Queued::Queued })
}

/// A mail the sender took: it is `sending` until [`finish`] records the outcome.
#[derive(Debug)]
pub struct Claimed {
    pub id: i64,
    pub attempts: i64,
    pub expires_at: i64,
    pub content: Vec<u8>,
}

/// Take the next due mail (one indexed read and write), or `None`.
pub async fn claim(pool: &SqlitePool, now: i64) -> Result<Option<Claimed>> {
    let row = sqlx::query(
        "UPDATE mail_outbox SET status='sending',attempts=attempts+1 WHERE id=(SELECT id FROM \
         mail_outbox WHERE status='queued' AND next_try_at<=? ORDER BY next_try_at,id LIMIT 1) \
         RETURNING id,attempts,expires_at,content",
    )
    .bind(now)
    .fetch_optional(pool)
    .await?;
    Ok(row.map(|row| Claimed {
        id: row.get("id"),
        attempts: row.get("attempts"),
        expires_at: row.get("expires_at"),
        content: row.get::<Option<Vec<u8>>, _>("content").unwrap_or_default(),
    }))
}

/// What happened to one claimed mail.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Sent,
    /// Worth trying again (a 4xx reply, a network or TLS failure): `class` is a fixed word or
    /// the SMTP reply code, never server text.
    Temporary(String),
    /// Never worth retrying (a 5xx reply, a refused setting).
    Permanent(String),
    /// Not sent because its link expired first.
    Dropped,
}

/// Record `outcome` for claimed mail `id`. A temporary failure waits the next of
/// `retry_minutes` and is given up after the last; every final state deletes the content.
pub async fn finish(
    pool: &SqlitePool,
    claimed: &Claimed,
    outcome: &Outcome,
    retry_minutes: &[i64],
    now: i64,
) -> Result<()> {
    let retry = match outcome {
        Outcome::Temporary(_) => usize::try_from(claimed.attempts - 1)
            .ok()
            .and_then(|index| retry_minutes.get(index))
            .map(|minutes| now + minutes * 60)
            .filter(|at| *at < claimed.expires_at),
        _ => None,
    };
    let (status, error) = match outcome {
        Outcome::Sent => ("sent", None),
        Outcome::Dropped => ("dropped", None),
        Outcome::Temporary(class) if retry.is_some() => ("queued", Some(class.as_str())),
        Outcome::Temporary(class) | Outcome::Permanent(class) => ("failed", Some(class.as_str())),
    };
    if let Some(at) = retry {
        sqlx::query("UPDATE mail_outbox SET status='queued',next_try_at=?,last_error=? WHERE id=?")
            .bind(at)
            .bind(error)
            .bind(claimed.id)
            .execute(pool)
            .await?;
    } else {
        sqlx::query(
            "UPDATE mail_outbox SET status=?,finished_at=?,last_error=?,content=NULL WHERE id=?",
        )
        .bind(status)
        .bind(now)
        .bind(error)
        .bind(claimed.id)
        .execute(pool)
        .await?;
    }
    Ok(())
}

/// After a restart: mail a stopped process was sending goes back to the queue (it may be
/// delivered twice, never lost).
pub async fn recover(pool: &SqlitePool) -> Result<u64> {
    Ok(
        sqlx::query("UPDATE mail_outbox SET status='queued' WHERE status='sending'")
            .execute(pool)
            .await?
            .rows_affected(),
    )
}

/// When the next queued mail is due (Unix seconds), from the due index.
pub async fn next_due(pool: &SqlitePool) -> Result<Option<i64>> {
    Ok(
        sqlx::query_scalar("SELECT MIN(next_try_at) FROM mail_outbox WHERE status='queued'")
            .fetch_one(pool)
            .await?,
    )
}

/// Retention: queued mail past its expiry is dropped (content deleted) and finished rows older
/// than [`RETENTION_SECONDS`] are deleted; at most [`PRUNE_ROWS`] rows each.
pub async fn prune(conn: &mut SqliteConnection, now: i64) -> Result<()> {
    sqlx::query(
        "UPDATE mail_outbox SET status='dropped',finished_at=?,content=NULL WHERE id IN \
         (SELECT id FROM mail_outbox WHERE status='queued' AND expires_at<=? LIMIT ?)",
    )
    .bind(now)
    .bind(now)
    .bind(PRUNE_ROWS)
    .execute(&mut *conn)
    .await?;
    sqlx::query(
        "DELETE FROM mail_outbox WHERE id IN (SELECT id FROM mail_outbox \
         WHERE finished_at IS NOT NULL AND finished_at<? LIMIT ?)",
    )
    .bind(now - RETENTION_SECONDS)
    .bind(PRUNE_ROWS)
    .execute(conn)
    .await?;
    Ok(())
}

/// Content-free counts for the administrator: mail waiting now, and over the last 24 hours
/// how many were sent, failed, dropped and held back; the newest error class and send time.
pub async fn counts(pool: &SqlitePool, now: i64) -> Result<Value> {
    let waiting: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM mail_outbox WHERE status IN ('queued','sending')")
            .fetch_one(pool)
            .await?;
    let mut day = json!({"sent": 0, "failed": 0, "dropped": 0, "held": 0});
    for row in sqlx::query(
        "SELECT status,COUNT(*) AS n FROM mail_outbox WHERE created_at>? GROUP BY status",
    )
    .bind(now - 86_400)
    .fetch_all(pool)
    .await?
    {
        let status: String = row.get("status");
        if day.get(&status).is_some() {
            day[status] = json!(row.get::<i64, _>("n"));
        }
    }
    let error = sqlx::query(
        "SELECT last_error,COALESCE(finished_at,next_try_at) AS at FROM mail_outbox \
         WHERE last_error IS NOT NULL ORDER BY id DESC LIMIT 1",
    )
    .fetch_optional(pool)
    .await?;
    let last_sent: Option<i64> =
        sqlx::query_scalar("SELECT MAX(finished_at) FROM mail_outbox WHERE status='sent'")
            .fetch_one(pool)
            .await?;
    Ok(json!({
        "waiting": waiting,
        "last_day": day,
        "last_error": error.as_ref().map(|row| row.get::<String, _>("last_error")),
        "last_error_at": error.as_ref().map(|row| row.get::<i64, _>("at")),
        "last_sent_at": last_sent,
    }))
}
