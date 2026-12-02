//! Application-plane storage for session callbacks and their durable deliveries.

use anyhow::{anyhow, Result};
use sqlx::{Row, Sqlite, SqlitePool, Transaction};

/// Creates callback storage beside the canonical notification outbox.
pub async fn schema(pool: &SqlitePool) -> Result<()> {
    sqlx::raw_sql(
        "CREATE TABLE IF NOT EXISTS notification_callback(
            id TEXT PRIMARY KEY,
            session_id TEXT NOT NULL UNIQUE,
            owner_user TEXT NOT NULL,
            owner_instance TEXT NOT NULL,
            owner_revision INTEGER NOT NULL,
            credential_kind TEXT NOT NULL,
            status TEXT NOT NULL CHECK(status IN ('active','expired','deleted','revoked','disabled')),
            expires_at INTEGER NOT NULL,
            consecutive_failed_events INTEGER NOT NULL DEFAULT 0,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL,
            deleted_at INTEGER,
            sealed BLOB NOT NULL
        );
        CREATE INDEX IF NOT EXISTS notification_callback_due
            ON notification_callback(status,expires_at);
        CREATE TABLE IF NOT EXISTS notification_delivery(
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            callback_id TEXT NOT NULL REFERENCES notification_callback(id) ON DELETE CASCADE,
            event_seq INTEGER NOT NULL REFERENCES notification_outbox(seq) ON DELETE CASCADE,
            status TEXT NOT NULL CHECK(status IN ('pending','sending','delivered','failed','cancelled')),
            attempts INTEGER NOT NULL DEFAULT 0,
            next_attempt_at INTEGER NOT NULL,
            last_http_status INTEGER,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL,
            UNIQUE(callback_id,event_seq)
        );
        CREATE INDEX IF NOT EXISTS notification_delivery_due
            ON notification_delivery(status,next_attempt_at,event_seq);",
    )
    .execute(pool)
    .await?;
    let has_session_directory: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='shared_sessions')",
    )
    .fetch_one(pool)
    .await?;
    if has_session_directory {
        sqlx::raw_sql(
            "CREATE TRIGGER IF NOT EXISTS notification_callback_session_deleted
             AFTER DELETE ON shared_sessions
             BEGIN
                 DELETE FROM notification_callback WHERE session_id=OLD.session_id;
             END;",
        )
        .execute(pool)
        .await?;
    }
    Ok(())
}

/// Stores an immutable callback address and secret for one session.
pub async fn create(
    pool: &SqlitePool,
    id: &str,
    session_id: &str,
    owner_user: &str,
    owner_instance: &str,
    owner_revision: i64,
    credential_kind: &str,
    expires_at: i64,
    created_at: i64,
    sealed: &[u8],
    max_active: u32,
) -> Result<bool> {
    let mut tx = pool.begin().await?;
    sqlx::query(
        "UPDATE notification_callback SET status='expired',updated_at=?
         WHERE status='active' AND expires_at<=?",
    )
    .bind(created_at)
    .bind(created_at)
    .execute(&mut *tx)
    .await?;
    sqlx::query("UPDATE notification_callback SET id=id WHERE status='active'")
        .execute(&mut *tx)
        .await?;
    let active: i64 =
        sqlx::query_scalar("SELECT count(*) FROM notification_callback WHERE status='active'")
            .fetch_one(&mut *tx)
            .await?;
    if active >= i64::from(max_active) {
        return Err(anyhow!("callback capacity reached"));
    }
    sqlx::query(
        "INSERT OR IGNORE INTO notification_callback(
            id,session_id,owner_user,owner_instance,owner_revision,credential_kind,status,
            expires_at,created_at,updated_at,sealed
        ) VALUES(?,?,?,?,?,?,'active',?,?,?,?)",
    )
    .bind(id)
    .bind(session_id)
    .bind(owner_user)
    .bind(owner_instance)
    .bind(owner_revision)
    .bind(credential_kind)
    .bind(expires_at)
    .bind(created_at)
    .bind(created_at)
    .bind(sealed)
    .execute(&mut *tx)
    .await?;
    let created = sqlx::query_scalar::<_, i64>(
        "SELECT EXISTS(SELECT 1 FROM notification_callback WHERE id=? AND session_id=?)",
    )
    .bind(id)
    .bind(session_id)
    .fetch_one(&mut *tx)
    .await?
        == 1;
    tx.commit().await?;
    Ok(created)
}

/// Returns callback metadata and its sealed address and secret for owner-scoped host logic.
pub async fn get(pool: &SqlitePool, session_id: &str) -> Result<Option<sqlx::sqlite::SqliteRow>> {
    Ok(
        sqlx::query("SELECT * FROM notification_callback WHERE session_id=?")
            .bind(session_id)
            .fetch_optional(pool)
            .await?,
    )
}

/// Marks a callback deleted and cancels every queued delivery without exposing its sealed data.
pub async fn delete(pool: &SqlitePool, session_id: &str, now: i64) -> Result<()> {
    let mut tx = pool.begin().await?;
    sqlx::query(
        "UPDATE notification_callback SET status='deleted',deleted_at=COALESCE(deleted_at,?),updated_at=?
         WHERE session_id=? AND status!='deleted'",
    )
    .bind(now)
    .bind(now)
    .bind(session_id)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "UPDATE notification_delivery SET status='cancelled',updated_at=?
         WHERE callback_id=(SELECT id FROM notification_callback WHERE session_id=?)
           AND status IN ('pending','sending')",
    )
    .bind(now)
    .bind(session_id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Revokes a callback whose captured account or session authority is no longer valid.
pub async fn revoke(pool: &SqlitePool, callback_id: &str, now: i64) -> Result<()> {
    let mut tx = pool.begin().await?;
    sqlx::query("UPDATE notification_callback SET status='revoked',updated_at=? WHERE id=? AND status='active'")
        .bind(now)
        .bind(callback_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "UPDATE notification_delivery SET status='cancelled',updated_at=?
         WHERE callback_id=? AND status IN ('pending','sending')",
    )
    .bind(now)
    .bind(callback_id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Enqueues an event for the session's active, unexpired callback in the outbox transaction.
pub async fn enqueue(
    tx: &mut Transaction<'_, Sqlite>,
    session_id: &str,
    event_seq: i64,
    now: i64,
) -> Result<()> {
    sqlx::query(
        "INSERT OR IGNORE INTO notification_delivery(callback_id,event_seq,status,attempts,next_attempt_at,created_at,updated_at)
         SELECT id,?,'pending',0,?,?,? FROM notification_callback
         WHERE session_id=? AND status='active' AND expires_at>?",
    )
    .bind(event_seq)
    .bind(now)
    .bind(now)
    .bind(now)
    .bind(session_id)
    .bind(now)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Returns the next application-wide due time without visiting account databases.
pub async fn next_due(pool: &SqlitePool) -> Result<Option<i64>> {
    Ok(sqlx::query_scalar(
        "SELECT min(next_attempt_at) FROM notification_delivery
         WHERE status='pending'",
    )
    .fetch_one(pool)
    .await?)
}

/// Requeues interrupted sends after their request timeout has safely elapsed.
pub async fn recover_stale(
    pool: &SqlitePool,
    now: i64,
    max_attempts: u8,
    disable_after: u32,
) -> Result<()> {
    const STALE_AFTER_SECONDS: i64 = 60;

    let mut tx = pool.begin().await?;
    let cutoff = now.saturating_sub(STALE_AFTER_SECONDS);
    sqlx::query(
        "UPDATE notification_delivery SET id=id
         WHERE status='sending' AND updated_at<=?",
    )
    .bind(cutoff)
    .execute(&mut *tx)
    .await?;
    let rows = sqlx::query(
        "SELECT d.id,d.callback_id,d.attempts,c.status,c.expires_at
         FROM notification_delivery d
         JOIN notification_callback c ON c.id=d.callback_id
         WHERE d.status='sending' AND d.updated_at<=?",
    )
    .bind(cutoff)
    .fetch_all(&mut *tx)
    .await?;

    for row in rows {
        let id: i64 = row.try_get("id")?;
        let callback_id: String = row.try_get("callback_id")?;
        let attempts: i64 = row.try_get("attempts")?;
        let callback_status: String = row.try_get("status")?;
        let expires_at: i64 = row.try_get("expires_at")?;

        if callback_status != "active" || expires_at <= now {
            sqlx::query(
                "UPDATE notification_delivery SET status='cancelled',updated_at=? WHERE id=?",
            )
            .bind(now)
            .bind(id)
            .execute(&mut *tx)
            .await?;
            if callback_status == "active" && expires_at <= now {
                sqlx::query(
                    "UPDATE notification_callback SET status='expired',updated_at=? WHERE id=?",
                )
                .bind(now)
                .bind(&callback_id)
                .execute(&mut *tx)
                .await?;
            }
        } else if attempts >= i64::from(max_attempts) {
            sqlx::query(
                "UPDATE notification_delivery SET status='failed',updated_at=? WHERE id=?",
            )
            .bind(now)
            .bind(id)
            .execute(&mut *tx)
            .await?;
            sqlx::query(
                "UPDATE notification_callback SET consecutive_failed_events=consecutive_failed_events+1,updated_at=? WHERE id=?",
            )
            .bind(now)
            .bind(&callback_id)
            .execute(&mut *tx)
            .await?;
            sqlx::query(
                "UPDATE notification_callback SET status='disabled',updated_at=? WHERE id=? AND consecutive_failed_events>=?",
            )
            .bind(now)
            .bind(&callback_id)
            .bind(i64::from(disable_after))
            .execute(&mut *tx)
            .await?;
            sqlx::query(
                "UPDATE notification_delivery SET status='cancelled',updated_at=? WHERE callback_id=? AND status IN ('pending','sending')",
            )
            .bind(now)
            .bind(&callback_id)
            .execute(&mut *tx)
            .await?;
        } else {
            sqlx::query(
                "UPDATE notification_delivery SET status='pending',next_attempt_at=?,updated_at=? WHERE id=?",
            )
            .bind(now)
            .bind(now)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        }
    }
    tx.commit().await?;
    Ok(())
}

/// Claims the earliest due event whose callback has no earlier unfinished event.
pub async fn claim_due(pool: &SqlitePool, now: i64) -> Result<Option<Delivery>> {
    let mut tx = pool.begin().await?;
    sqlx::query("UPDATE notification_delivery SET id=id WHERE status='pending' AND next_attempt_at<=?")
        .bind(now)
        .execute(&mut *tx)
        .await?;
    let row = sqlx::query(
        "SELECT d.id,d.callback_id,d.event_seq,d.attempts,c.session_id,c.owner_user,
                c.owner_instance,c.owner_revision,c.credential_kind,c.expires_at,c.sealed,
                o.event_id,o.type,o.run_id,o.agent_id,o.payload,o.created_at
         FROM notification_delivery d
         JOIN notification_callback c ON c.id=d.callback_id
         JOIN notification_outbox o ON o.seq=d.event_seq
         WHERE d.status='pending' AND d.next_attempt_at<=?
           AND c.status='active' AND c.expires_at>?
           AND NOT EXISTS(
               SELECT 1 FROM notification_delivery earlier
               WHERE earlier.callback_id=d.callback_id AND earlier.event_seq<d.event_seq
                 AND earlier.status IN ('pending','sending')
           )
         ORDER BY d.event_seq,d.id LIMIT 1",
    )
    .bind(now)
    .bind(now)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(row) = row else {
        sqlx::query(
            "UPDATE notification_callback SET status='expired',updated_at=?
             WHERE status='active' AND expires_at<=?",
        )
        .bind(now)
        .bind(now)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "UPDATE notification_delivery SET status='cancelled',updated_at=?
             WHERE status='pending' AND callback_id IN
                 (SELECT id FROM notification_callback WHERE status='expired')",
        )
        .bind(now)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        return Ok(None);
    };
    let id: i64 = row.try_get("id")?;
    let callback_id: String = row.try_get("callback_id")?;
    let attempts: i64 = row.try_get("attempts")?;
    let updated = sqlx::query(
        "UPDATE notification_delivery SET status='sending',attempts=attempts+1,updated_at=?
         WHERE id=? AND status='pending'",
    )
    .bind(now)
    .bind(id)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if updated != 1 {
        return Err(anyhow!("callback delivery claim changed"));
    }
    tx.commit().await?;
    Ok(Some(Delivery {
        id,
        callback_id,
        event_seq: row.try_get("event_seq")?,
        attempt: u8::try_from(attempts.saturating_add(1)).unwrap_or(u8::MAX),
        session_id: row.try_get("session_id")?,
        owner_user: row.try_get("owner_user")?,
        owner_instance: row.try_get("owner_instance")?,
        owner_revision: row.try_get("owner_revision")?,
        credential_kind: row.try_get("credential_kind")?,
        expires_at: row.try_get("expires_at")?,
        sealed: row.try_get("sealed")?,
        event_id: row.try_get("event_id")?,
        event_type: row.try_get("type")?,
        run_id: row.try_get("run_id")?,
        agent_id: row.try_get("agent_id")?,
        payload: row.try_get("payload")?,
        created_at: row.try_get("created_at")?,
    }))
}

/// One delivery claim plus the immutable callback owner and public event projection.
pub struct Delivery {
    pub id: i64,
    pub callback_id: String,
    pub event_seq: i64,
    pub attempt: u8,
    pub session_id: String,
    pub owner_user: String,
    pub owner_instance: String,
    pub owner_revision: i64,
    pub credential_kind: String,
    pub expires_at: i64,
    pub sealed: Vec<u8>,
    pub event_id: String,
    pub event_type: String,
    pub run_id: Option<String>,
    pub agent_id: String,
    pub payload: String,
    pub created_at: i64,
}

/// Records a delivery attempt and disables a callback after its configured failure streak.
pub async fn finish_attempt(
    pool: &SqlitePool,
    delivery: &Delivery,
    now: i64,
    http_status: Option<u16>,
    retry_at: Option<i64>,
    disable_after: u32,
) -> Result<()> {
    let mut tx = pool.begin().await?;
    match (http_status.is_some_and(|status| (200..300).contains(&status)), retry_at) {
        (true, _) => {
            sqlx::query(
                "UPDATE notification_delivery SET status='delivered',last_http_status=?,updated_at=? WHERE id=?",
            )
            .bind(http_status.map(i64::from))
            .bind(now)
            .bind(delivery.id)
            .execute(&mut *tx)
            .await?;
            sqlx::query(
                "UPDATE notification_callback SET consecutive_failed_events=0,updated_at=? WHERE id=?",
            )
            .bind(now)
            .bind(&delivery.callback_id)
            .execute(&mut *tx)
            .await?;
        }
        (false, Some(at)) => {
            sqlx::query(
                "UPDATE notification_delivery SET status='pending',next_attempt_at=?,last_http_status=?,updated_at=? WHERE id=?",
            )
            .bind(at)
            .bind(http_status.map(i64::from))
            .bind(now)
            .bind(delivery.id)
            .execute(&mut *tx)
            .await?;
        }
        (false, None) => {
            sqlx::query(
                "UPDATE notification_delivery SET status='failed',last_http_status=?,updated_at=? WHERE id=?",
            )
            .bind(http_status.map(i64::from))
            .bind(now)
            .bind(delivery.id)
            .execute(&mut *tx)
            .await?;
            sqlx::query(
                "UPDATE notification_callback SET consecutive_failed_events=consecutive_failed_events+1,updated_at=? WHERE id=?",
            )
            .bind(now)
            .bind(&delivery.callback_id)
            .execute(&mut *tx)
            .await?;
            sqlx::query(
                "UPDATE notification_callback SET status='disabled',updated_at=? WHERE id=? AND consecutive_failed_events>=?",
            )
            .bind(now)
            .bind(&delivery.callback_id)
            .bind(i64::from(disable_after))
            .execute(&mut *tx)
            .await?;
            sqlx::query(
                "UPDATE notification_delivery SET status='cancelled',updated_at=?
                 WHERE callback_id=? AND status IN ('pending','sending')",
            )
            .bind(now)
            .bind(&delivery.callback_id)
            .execute(&mut *tx)
            .await?;
        }
    }
    tx.commit().await?;
    Ok(())
}

/// Prunes receipts and callback rows after their bounded retention windows.
pub async fn prune(pool: &SqlitePool, now: i64) -> Result<()> {
    sqlx::query(
        "DELETE FROM notification_delivery
         WHERE event_seq NOT IN (SELECT seq FROM notification_outbox)",
    )
    .execute(pool)
    .await?;
    sqlx::query(
        "DELETE FROM notification_callback WHERE
          status IN ('expired','deleted','revoked','disabled')
          AND COALESCE(deleted_at,updated_at)<=?",
    )
    .bind(now - crate::callbacks::DELIVERY_RETENTION_SECONDS)
    .execute(pool)
    .await?;
    Ok(())
}

/// Produces the last twenty redacted delivery receipts for one callback ID.
pub async fn receipts(pool: &SqlitePool, callback_id: &str) -> Result<Vec<serde_json::Value>> {
    let rows = sqlx::query(
        "SELECT d.updated_at,o.type,d.last_http_status,d.attempts
         FROM notification_delivery d JOIN notification_outbox o ON o.seq=d.event_seq
         WHERE d.callback_id=? AND d.status!='cancelled'
         ORDER BY d.event_seq DESC LIMIT ?",
    )
    .bind(callback_id)
    .bind(crate::callbacks::RECEIPT_LIMIT as i64)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| {
            let status: Option<i64> = row.get("last_http_status");
            serde_json::json!({
                "time": row.get::<i64,_>("updated_at"),
                "event_type": row.get::<String,_>("type"),
                "http_status_class": status.map(|value| crate::callbacks::status_class(value as u16)),
                "attempt": row.get::<i64,_>("attempts")
            })
        })
        .collect())
}
