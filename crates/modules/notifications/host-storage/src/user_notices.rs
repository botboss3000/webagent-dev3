use anyhow::{bail, Result};
use serde_json::{json, Value};
use sqlx::Row;
use webagent_storage_host::StorageStore;

const KEEP_SECONDS: i64 = 30 * 86_400;

const KEEP_ROWS: i64 = 200;

const MAX_MESSAGE_CHARS: usize = 2_000;

pub const SEVERITIES: [&str; 3] = ["info", "warning", "critical"];

/// Per-account app notifications on the storage handle; import the trait to call them on `Store`.
pub trait UserNotices {
    /// Add one notification; older ones past the retention window or row cap are dropped.
    fn add_notice<'a>(
        &'a self,
        kind: &'a str,
        severity: &'a str,
        message: &'a str,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a;
    /// Newest notifications first, with the unread count.
    fn notices<'a>(&'a self) -> impl std::future::Future<Output = Result<Value>> + Send + 'a;
    /// Mark one notification, or every unread one when `id` is `None`, as read.
    fn mark_notices_read<'a>(
        &'a self,
        id: Option<i64>,
    ) -> impl std::future::Future<Output = Result<u64>> + Send + 'a;
}

impl UserNotices for StorageStore {
    fn add_notice<'a>(
        &'a self,
        kind: &'a str,
        severity: &'a str,
        message: &'a str,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a {
        webagent_boundary::future(async move {
            if !SEVERITIES.contains(&severity) || kind.is_empty() || kind.len() > 64 {
                bail!("Invalid notification");
            }
            let message: String = message.chars().take(MAX_MESSAGE_CHARS).collect();
            let now = webagent_host_core::now() as i64;
            let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
            sqlx::query("INSERT INTO user_notices(kind,severity,body,created_at) VALUES(?,?,?,?)")
                .bind(kind)
                .bind(severity)
                .bind(self.encode_user_record(&json!({"message": message}))?)
                .bind(now)
                .execute(&mut *tx)
                .await?;
            sqlx::query(
                "DELETE FROM user_notices WHERE created_at<? OR id NOT IN
             (SELECT id FROM user_notices ORDER BY id DESC LIMIT ?)",
            )
            .bind(now - KEEP_SECONDS)
            .bind(KEEP_ROWS)
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
            Ok(())
        })
    }
    fn notices<'a>(&'a self) -> impl std::future::Future<Output = Result<Value>> + Send + 'a {
        webagent_boundary::future(async move {
            let rows = sqlx::query(
            "SELECT id,kind,severity,body,created_at,read_at FROM user_notices ORDER BY id DESC LIMIT ?",
        )
        .bind(KEEP_ROWS)
        .fetch_all(&self.pool)
        .await?;
            let mut notices = Vec::with_capacity(rows.len());
            let mut unread = 0;
            for row in rows {
                let read_at: Option<i64> = row.get("read_at");
                unread += usize::from(read_at.is_none());
                let body = self.unseal(&row.get::<Vec<u8>, _>("body"))?;
                notices.push(
                    json!({"id":row.get::<i64,_>("id"),"kind":row.get::<String,_>("kind"),
                "severity":row.get::<String,_>("severity"),"message":body["message"],
                "created_at":row.get::<i64,_>("created_at"),"read_at":read_at}),
                );
            }
            Ok(json!({"notices": notices, "unread": unread}))
        })
    }
    fn mark_notices_read<'a>(
        &'a self,
        id: Option<i64>,
    ) -> impl std::future::Future<Output = Result<u64>> + Send + 'a {
        webagent_boundary::future(async move {
            let now = webagent_host_core::now() as i64;
            let result = match id {
                Some(id) => {
                    sqlx::query("UPDATE user_notices SET read_at=? WHERE id=? AND read_at IS NULL")
                        .bind(now)
                        .bind(id)
                        .execute(&self.pool)
                        .await?
                }
                None => {
                    sqlx::query("UPDATE user_notices SET read_at=? WHERE read_at IS NULL")
                        .bind(now)
                        .execute(&self.pool)
                        .await?
                }
            };
            Ok(result.rows_affected())
        })
    }
}
