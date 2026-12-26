//! The stored call-backs of asks and what is still to be sent to them (`app.db`). An address and
//! its key are kept sealed, and no message or answer is kept at all. Times are Unix seconds.
use anyhow::Result;
use sqlx::{Row as _, SqliteConnection, SqlitePool};

/// Configurations one ask may have.
pub(crate) const PER_ASK: i64 = 5;
/// How long an address that returned its code counts as checked.
pub(crate) const CHECKED: i64 = 24 * 60 * 60;
/// Deliveries to one host name at the same time.
const PER_HOST: i64 = 2;
/// Attempts of one delivery (`webagent_notifications::callbacks`).
const ATTEMPTS: i64 = webagent_notifications::callbacks::MAX_ATTEMPTS as i64;
/// A delivery taken this long ago was cut off by a restart: every attempt ends sooner.
const CUT_OFF: i64 = 60;
/// How long what is over is kept, and how many rows one pass removes.
const KEPT: i64 = 30 * 24 * 60 * 60;
const CLEANED: i64 = 500;

/// Make the tables. A connection's call-backs go in the transaction that ends it, whoever ends
/// it, so that nothing is sent for it any more; a reconnect has to register again.
pub(crate) async fn schema(pool: &SqlitePool) -> Result<()> {
    sqlx::raw_sql(
        "CREATE TABLE IF NOT EXISTS outside_callback(
            ask_id TEXT NOT NULL REFERENCES outside_ask(id) ON DELETE CASCADE,
            id TEXT NOT NULL,
            connection_id TEXT NOT NULL,
            url_digest TEXT NOT NULL,
            host_digest TEXT NOT NULL,
            sealed BLOB NOT NULL,
            checked_at INTEGER NOT NULL,
            created_at INTEGER NOT NULL,
            PRIMARY KEY(ask_id,id)
        );
        CREATE INDEX IF NOT EXISTS outside_callback_checked
            ON outside_callback(connection_id,url_digest,checked_at);
        CREATE TABLE IF NOT EXISTS outside_delivery(
            seq INTEGER PRIMARY KEY AUTOINCREMENT,
            ask_id TEXT NOT NULL,
            callback_id TEXT NOT NULL,
            webhook_id TEXT NOT NULL UNIQUE,
            event_key TEXT NOT NULL,
            status TEXT NOT NULL CHECK(status IN ('pending','sending','delivered','failed','cancelled')),
            attempts INTEGER NOT NULL DEFAULT 0,
            next_attempt_at INTEGER NOT NULL,
            last_error TEXT,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL,
            UNIQUE(ask_id,callback_id,event_key),
            FOREIGN KEY(ask_id,callback_id) REFERENCES outside_callback(ask_id,id) ON DELETE CASCADE
        );
        CREATE INDEX IF NOT EXISTS outside_delivery_due ON outside_delivery(status,next_attempt_at);
        CREATE TRIGGER IF NOT EXISTS outside_callback_connection_ended
        AFTER UPDATE OF ended_at ON outside_connections
        WHEN NEW.ended_at IS NOT NULL
        BEGIN
            DELETE FROM outside_callback WHERE connection_id=NEW.id;
        END;
        CREATE TRIGGER IF NOT EXISTS outside_callback_connection_gone
        AFTER DELETE ON outside_connections
        BEGIN
            DELETE FROM outside_callback WHERE connection_id=OLD.id;
        END;",
    )
    .execute(pool)
    .await?;
    Ok(())
}

/// One configuration as it is stored.
pub(crate) struct Stored {
    pub id: String,
    pub connection: String,
    pub url_digest: String,
    pub host_digest: String,
    pub sealed: Vec<u8>,
    pub checked_at: i64,
}

/// Keep `new` for ask `ask` of `line`, in place of one with the same id. False when the ask or
/// the connection ended meanwhile or the ask has [`PER_ASK`] others.
pub(crate) async fn insert(
    pool: &SqlitePool,
    line: &str,
    ask: &str,
    new: &Stored,
    now: i64,
) -> Result<bool> {
    let made = sqlx::query(
        "INSERT INTO outside_callback(ask_id,id,connection_id,url_digest,host_digest,sealed,\
         checked_at,created_at) SELECT ?1,?2,?3,?4,?5,?6,?7,?8 \
         WHERE EXISTS(SELECT 1 FROM outside_ask WHERE id=?1 AND line_id=?9 \
             AND state IN ('submitted','working','waiting')) \
         AND EXISTS(SELECT 1 FROM outside_connections WHERE id=?3 AND ended_at IS NULL) \
         AND (SELECT COUNT(*) FROM outside_callback WHERE ask_id=?1 AND id<>?2)<?10 \
         ON CONFLICT(ask_id,id) DO UPDATE SET connection_id=excluded.connection_id,\
         url_digest=excluded.url_digest,host_digest=excluded.host_digest,\
         sealed=excluded.sealed,checked_at=excluded.checked_at",
    )
    .bind(ask)
    .bind(&new.id)
    .bind(&new.connection)
    .bind(&new.url_digest)
    .bind(&new.host_digest)
    .bind(&new.sealed)
    .bind(new.checked_at)
    .bind(now)
    .bind(line)
    .bind(PER_ASK)
    .execute(pool)
    .await?;
    Ok(made.rows_affected() == 1)
}

/// Whether ask `ask` has no room for a configuration `id`.
pub(crate) async fn full(pool: &SqlitePool, ask: &str, id: &str) -> Result<bool> {
    let others: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM outside_callback WHERE ask_id=? AND id<>?")
            .bind(ask)
            .bind(id)
            .fetch_one(pool)
            .await?;
    Ok(others >= PER_ASK)
}

/// The configurations of ask `ask`, or its one named `id`.
pub(crate) async fn of_ask(pool: &SqlitePool, ask: &str, id: Option<&str>) -> Result<Vec<Stored>> {
    let rows = sqlx::query(
        "SELECT * FROM outside_callback WHERE ask_id=?1 AND (?2 IS NULL OR id=?2) \
         ORDER BY created_at,id",
    )
    .bind(ask)
    .bind(id)
    .fetch_all(pool)
    .await?;
    rows.iter()
        .map(|row| {
            Ok(Stored {
                id: row.try_get("id")?,
                connection: row.try_get("connection_id")?,
                url_digest: row.try_get("url_digest")?,
                host_digest: row.try_get("host_digest")?,
                sealed: row.try_get("sealed")?,
                checked_at: row.try_get("checked_at")?,
            })
        })
        .collect()
}

pub(crate) async fn delete(pool: &SqlitePool, ask: &str, id: &str) -> Result<()> {
    sqlx::query("DELETE FROM outside_callback WHERE ask_id=? AND id=?")
        .bind(ask)
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

/// Remove every configuration that `connection` registered, with what was to be sent there.
pub(crate) async fn drop_connection(pool: &SqlitePool, connection: &str) -> Result<()> {
    sqlx::query("DELETE FROM outside_callback WHERE connection_id=?")
        .bind(connection)
        .execute(pool)
        .await?;
    Ok(())
}

/// When the address last returned its code to `connection`, unless that is too long ago.
pub(crate) async fn checked(
    pool: &SqlitePool,
    connection: &str,
    url_digest: &str,
    now: i64,
) -> Result<Option<i64>> {
    Ok(sqlx::query_scalar(
        "SELECT MAX(checked_at) FROM outside_callback \
         WHERE connection_id=? AND url_digest=? AND checked_at>?",
    )
    .bind(connection)
    .bind(url_digest)
    .bind(now - CHECKED)
    .fetch_one(pool)
    .await?)
}

pub(crate) async fn set_checked(
    pool: &SqlitePool,
    connection: &str,
    url_digest: &str,
    now: i64,
) -> Result<()> {
    sqlx::query("UPDATE outside_callback SET checked_at=? WHERE connection_id=? AND url_digest=?")
        .bind(now)
        .bind(connection)
        .bind(url_digest)
        .execute(pool)
        .await?;
    Ok(())
}

/// Note for every call-back of ask `ask` that `event` is to be told, once. What is told is built
/// when it is sent and shows the ask as it is then, so an older one still waiting goes.
pub(crate) async fn stage(
    db: &mut SqliteConnection,
    ask: &str,
    event: &str,
    now: i64,
) -> Result<()> {
    let made = sqlx::query(
        "INSERT INTO outside_delivery(ask_id,callback_id,webhook_id,event_key,status,\
         next_attempt_at,created_at,updated_at) \
         SELECT ask_id,id,'msg_'||lower(hex(randomblob(16))),?2,'pending',?3,?3,?3 \
         FROM outside_callback WHERE ask_id=?1 \
         ON CONFLICT(ask_id,callback_id,event_key) DO NOTHING",
    )
    .bind(ask)
    .bind(event)
    .bind(now)
    .execute(&mut *db)
    .await?;
    if made.rows_affected() > 0 {
        sqlx::query(
            "UPDATE outside_delivery SET status='cancelled',updated_at=? \
             WHERE ask_id=? AND status='pending' AND EXISTS(SELECT 1 FROM outside_delivery n \
             WHERE n.ask_id=outside_delivery.ask_id AND n.callback_id=outside_delivery.callback_id \
             AND n.seq>outside_delivery.seq)",
        )
        .bind(now)
        .bind(ask)
        .execute(&mut *db)
        .await?;
    }
    Ok(())
}

/// Up to `limit` live asks with a call-back whose id stands behind `after`, each with a
/// connection that may read it. Those that wait for the person only when `waiting` says so.
pub(crate) async fn followed(
    pool: &SqlitePool,
    after: &str,
    waiting: bool,
    limit: i64,
) -> Result<Vec<(String, String)>> {
    Ok(sqlx::query_as(
        "SELECT a.id,MIN(c.connection_id) FROM outside_ask a \
         JOIN outside_callback c ON c.ask_id=a.id \
         WHERE a.state IN ('submitted','working','waiting') AND (?2 OR a.state<>'waiting') \
         AND a.id>?1 GROUP BY a.id ORDER BY a.id LIMIT ?3",
    )
    .bind(after)
    .bind(waiting)
    .bind(limit)
    .fetch_all(pool)
    .await?)
}

/// A delivery taken to be sent.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Due {
    pub seq: i64,
    pub ask_id: String,
    pub callback_id: String,
    pub webhook_id: String,
    /// This attempt counted.
    pub attempts: i64,
}

/// Take the delivery that has been due the longest. One configuration gets its messages one
/// after the other, and one host at most [`PER_HOST`] at once.
pub(crate) async fn take(pool: &SqlitePool, now: i64) -> Result<Option<Due>> {
    let taken: Option<(i64, String, String, String, i64)> = sqlx::query_as(
        "UPDATE outside_delivery SET status='sending',attempts=attempts+1,updated_at=?1 \
         WHERE seq=(SELECT d.seq FROM outside_delivery d \
             JOIN outside_callback c ON c.ask_id=d.ask_id AND c.id=d.callback_id \
             WHERE d.status='pending' AND d.next_attempt_at<=?1 \
             AND NOT EXISTS(SELECT 1 FROM outside_delivery s WHERE s.status='sending' \
                 AND s.ask_id=d.ask_id AND s.callback_id=d.callback_id) \
             AND (SELECT COUNT(*) FROM outside_delivery s \
                 JOIN outside_callback k ON k.ask_id=s.ask_id AND k.id=s.callback_id \
                 WHERE s.status='sending' AND k.host_digest=c.host_digest)<?2 \
             ORDER BY d.next_attempt_at,d.seq LIMIT 1) \
         RETURNING seq,ask_id,callback_id,webhook_id,attempts",
    )
    .bind(now)
    .bind(PER_HOST)
    .fetch_optional(pool)
    .await?;
    Ok(
        taken.map(|(seq, ask_id, callback_id, webhook_id, attempts)| Due {
            seq,
            ask_id,
            callback_id,
            webhook_id,
            attempts,
        }),
    )
}

/// Whether something newer is to be told to the same address.
pub(crate) async fn superseded(pool: &SqlitePool, due: &Due) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM outside_delivery WHERE ask_id=? AND callback_id=? AND seq>?)",
    )
    .bind(&due.ask_id)
    .bind(&due.callback_id)
    .bind(due.seq)
    .fetch_one(pool)
    .await?)
}

/// What became of an attempt.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Outcome {
    Delivered,
    /// Nothing is to be told any more.
    Cancelled,
    /// Over, for this reason.
    Failed(&'static str),
    /// Again at this time, for this reason.
    Retry(i64, &'static str),
    /// Again at this time; it was not tried, so it does not count.
    Later(i64),
}

pub(crate) async fn finish(pool: &SqlitePool, due: &Due, outcome: Outcome, now: i64) -> Result<()> {
    let (status, next, error, uncounted) = match outcome {
        Outcome::Delivered => ("delivered", now, None, 0),
        Outcome::Cancelled => ("cancelled", now, None, 0),
        Outcome::Failed(error) => ("failed", now, Some(error), 0),
        Outcome::Retry(at, error) => ("pending", at, Some(error), 0),
        Outcome::Later(at) => ("pending", at, None, 1),
    };
    // Only while it is still this attempt: a cut-off one may have been taken again.
    sqlx::query(
        "UPDATE outside_delivery SET status=?,next_attempt_at=?,last_error=?,\
         attempts=attempts-?,updated_at=? WHERE seq=? AND status='sending' AND attempts=?",
    )
    .bind(status)
    .bind(next)
    .bind(error)
    .bind(uncounted)
    .bind(now)
    .bind(due.seq)
    .bind(due.attempts)
    .execute(pool)
    .await?;
    Ok(())
}

/// Let deliveries that a restart cut off be sent again; the receiver may get one twice, with the
/// same `webhook-id`.
pub(crate) async fn requeue(pool: &SqlitePool, now: i64) -> Result<()> {
    sqlx::query(
        "UPDATE outside_delivery SET status=CASE WHEN attempts>=?1 THEN 'failed' ELSE 'pending' \
         END,last_error='timeout',next_attempt_at=?2,updated_at=?2 \
         WHERE status='sending' AND updated_at<=?3",
    )
    .bind(ATTEMPTS)
    .bind(now)
    .bind(now - CUT_OFF)
    .execute(pool)
    .await?;
    Ok(())
}

/// Remove some of what has been over for long.
pub(crate) async fn clean(pool: &SqlitePool, now: i64) -> Result<()> {
    sqlx::query(
        "DELETE FROM outside_delivery WHERE seq IN (SELECT seq FROM outside_delivery \
         WHERE status IN ('delivered','failed','cancelled') AND updated_at<? LIMIT ?)",
    )
    .bind(now - KEPT)
    .bind(CLEANED)
    .execute(pool)
    .await?;
    // The times of asks are milliseconds.
    sqlx::query(
        "DELETE FROM outside_callback WHERE rowid IN (SELECT c.rowid FROM outside_callback c \
         JOIN outside_ask a ON a.id=c.ask_id \
         WHERE a.state NOT IN ('submitted','working','waiting') AND a.state_at<? LIMIT ?)",
    )
    .bind((now - KEPT) * 1000)
    .bind(CLEANED)
    .execute(pool)
    .await?;
    Ok(())
}

#[cfg(test)]
#[path = "callbacks_store_tests.rs"]
mod tests;
