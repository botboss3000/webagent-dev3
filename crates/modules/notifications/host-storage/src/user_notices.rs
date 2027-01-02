use anyhow::{bail, Result};
use serde_json::{json, Value};
use sqlx::{Row, SqliteConnection};
use webagent_storage_host::StorageStore;

const KEEP_SECONDS: i64 = 30 * 86_400;

const KEEP_ROWS: i64 = 200;

const MAX_MESSAGE_CHARS: usize = 2_000;

pub const SEVERITIES: [&str; 3] = ["info", "warning", "critical"];

/// When a row was read at time `?`: one that was put away is unread again once its time came.
const READ_AT: &str = "CASE WHEN remind_at<=? THEN NULL ELSE read_at END";

/// Per-account app notifications on the storage handle; import the trait to call them on `Store`.
pub trait UserNotices {
    /// Add one notification; older ones past the retention window or row cap are dropped.
    fn add_notice<'a>(
        &'a self,
        kind: &'a str,
        severity: &'a str,
        message: &'a str,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a;
    /// [`Self::add_notice`] for a sender that may repeat itself: a notification that carries the
    /// same `reference` is already there and stays the only one.
    fn add_notice_once<'a>(
        &'a self,
        reference: &'a str,
        kind: &'a str,
        severity: &'a str,
        message: &'a str,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a;
    /// Save one notification by `reference`: an existing entry with that reference is updated
    /// in place (keeping its id and created time), otherwise it is added. `extra` fields are
    /// stored beside `message` in the sealed body. `read` marks the entry read now, on insert
    /// or on update.
    fn save_notice<'a>(
        &'a self,
        reference: &'a str,
        kind: &'a str,
        severity: &'a str,
        message: &'a str,
        extra: &'a Value,
        read: bool,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a;
    /// One notification's sealed body, including the fields saved beside `message`.
    fn notice_body<'a>(
        &'a self,
        id: i64,
    ) -> impl std::future::Future<Output = Result<Option<Value>>> + Send + 'a;
    /// Newest notifications first, with the unread count.
    fn notices<'a>(&'a self) -> impl std::future::Future<Output = Result<Value>> + Send + 'a;
    /// The id and kind of the unread notifications [`Self::notices`] lists, newest first; opens no
    /// text.
    fn unread_notices<'a>(
        &'a self,
    ) -> impl std::future::Future<Output = Result<Vec<(i64, String)>>> + Send + 'a;
    /// Put one notification away until `until`: read now, unread again then. Whether it is there.
    fn put_notice_away(
        &self,
        id: i64,
        until: i64,
    ) -> impl std::future::Future<Output = Result<bool>> + Send + '_;
    /// The ids of the notifications that came back after `since`, up to `now`, and are unread.
    fn returned_notices(
        &self,
        since: i64,
        now: i64,
    ) -> impl std::future::Future<Output = Result<Vec<i64>>> + Send + '_;
    /// Mark one notification, or every unread one when `id` is `None`, as read.
    fn mark_notices_read<'a>(
        &'a self,
        id: Option<i64>,
    ) -> impl std::future::Future<Output = Result<u64>> + Send + 'a;
}

/// Adds one notification and drops the old ones; one whose `reference` is stored adds nothing.
async fn add(
    store: &StorageStore,
    reference: Option<&str>,
    kind: &str,
    severity: &str,
    message: &str,
) -> Result<()> {
    let mut tx = store.pool.begin_with("BEGIN IMMEDIATE").await?;
    insert(store, &mut tx, reference, kind, severity, message).await?;
    tx.commit().await?;
    Ok(())
}

/// [`UserNotices::add_notice`] inside the caller's transaction on the account's own database
/// (`store.pool`), so that what happened and the word about it are kept together or not at all. It
/// takes the place of an earlier one with the same `reference`, as a new and unread one; when that
/// one was still unread, `unread` is said too.
pub fn add_notice_in<'a>(
    store: &'a StorageStore,
    conn: &'a mut SqliteConnection,
    reference: &'a str,
    kind: &'a str,
    severity: &'a str,
    message: &'a str,
    unread: &'a str,
) -> impl std::future::Future<Output = Result<()>> + Send + 'a {
    webagent_boundary::future(async move {
        let read: Option<Option<i64>> =
            sqlx::query_scalar("DELETE FROM user_notices WHERE reference=? RETURNING read_at")
                .bind(reference)
                .fetch_optional(&mut *conn)
                .await?;
        let missed = if read == Some(None) { unread } else { "" };
        let message = format!("{message}{missed}");
        insert(store, conn, Some(reference), kind, severity, &message).await
    })
}

async fn insert(
    store: &StorageStore,
    conn: &mut SqliteConnection,
    reference: Option<&str>,
    kind: &str,
    severity: &str,
    message: &str,
) -> Result<()> {
    if !SEVERITIES.contains(&severity) || kind.is_empty() || kind.len() > 64 {
        bail!("Invalid notification");
    }
    let message: String = message.chars().take(MAX_MESSAGE_CHARS).collect();
    let now = webagent_host_core::now() as i64;
    sqlx::query(
        "INSERT INTO user_notices(kind,severity,body,created_at,reference) VALUES(?,?,?,?,?)
        ON CONFLICT(reference) WHERE reference IS NOT NULL DO NOTHING",
    )
    .bind(kind)
    .bind(severity)
    .bind(store.encode_user_record(&json!({"message": message}))?)
    .bind(now)
    .bind(reference)
    .execute(&mut *conn)
    .await?;
    sqlx::query(
        "DELETE FROM user_notices WHERE created_at<? OR id NOT IN
             (SELECT id FROM user_notices ORDER BY id DESC LIMIT ?)",
    )
    .bind(now - KEEP_SECONDS)
    .bind(KEEP_ROWS)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// Save one notification by reference and drop the old ones; an existing entry is updated in
/// place, so the same outage keeps its id and created time.
async fn save(
    store: &StorageStore,
    reference: &str,
    kind: &str,
    severity: &str,
    message: &str,
    extra: &Value,
    read: bool,
) -> Result<()> {
    if reference.is_empty() || !SEVERITIES.contains(&severity) || kind.is_empty() || kind.len() > 64
    {
        bail!("Invalid notification");
    }
    let message: String = message.chars().take(MAX_MESSAGE_CHARS).collect();
    let mut body = if extra.is_object() {
        extra.clone()
    } else {
        json!({})
    };
    body["message"] = json!(message);
    let now = webagent_host_core::now() as i64;
    let read_at = read.then_some(now);
    let mut tx = store.pool.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::query(
        "INSERT INTO user_notices(kind,severity,body,created_at,read_at,reference) VALUES(?,?,?,?,?,?)
        ON CONFLICT(reference) WHERE reference IS NOT NULL DO UPDATE SET
        kind=excluded.kind,severity=excluded.severity,body=excluded.body,
        remind_at=CASE WHEN excluded.read_at IS NULL THEN user_notices.remind_at END,
        read_at=CASE WHEN excluded.read_at IS NOT NULL
            THEN COALESCE(user_notices.read_at,excluded.read_at) ELSE user_notices.read_at END",
    )
    .bind(kind)
    .bind(severity)
    .bind(store.encode_user_record(&body)?)
    .bind(now)
    .bind(read_at)
    .bind(reference)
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
}

impl UserNotices for StorageStore {
    fn add_notice<'a>(
        &'a self,
        kind: &'a str,
        severity: &'a str,
        message: &'a str,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a {
        webagent_boundary::future(add(self, None, kind, severity, message))
    }
    fn add_notice_once<'a>(
        &'a self,
        reference: &'a str,
        kind: &'a str,
        severity: &'a str,
        message: &'a str,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a {
        webagent_boundary::future(add(self, Some(reference), kind, severity, message))
    }
    fn save_notice<'a>(
        &'a self,
        reference: &'a str,
        kind: &'a str,
        severity: &'a str,
        message: &'a str,
        extra: &'a Value,
        read: bool,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a {
        webagent_boundary::future(save(self, reference, kind, severity, message, extra, read))
    }
    fn notice_body<'a>(
        &'a self,
        id: i64,
    ) -> impl std::future::Future<Output = Result<Option<Value>>> + Send + 'a {
        webagent_boundary::future(async move {
            let raw: Option<(Vec<u8>, String)> =
                sqlx::query_as("SELECT body,kind FROM user_notices WHERE id=?")
                    .bind(id)
                    .fetch_optional(&self.pool)
                    .await?;
            raw.map(|(body, kind)| {
                let mut notice = self.unseal(&body)?;
                notice["kind"] = json!(kind);
                Ok(notice)
            })
            .transpose()
        })
    }
    fn notices<'a>(&'a self) -> impl std::future::Future<Output = Result<Value>> + Send + 'a {
        webagent_boundary::future(async move {
            let rows = sqlx::query(&format!(
                "SELECT id,kind,severity,body,created_at,{READ_AT} AS read_at FROM user_notices \
                 ORDER BY id DESC LIMIT ?"
            ))
            .bind(webagent_host_core::now() as i64)
            .bind(KEEP_ROWS)
            .fetch_all(&self.pool)
            .await?;
            let mut notices = Vec::with_capacity(rows.len());
            let mut unread = 0;
            for row in rows {
                let read_at: Option<i64> = row.get("read_at");
                unread += usize::from(read_at.is_none());
                let body = self.unseal(&row.get::<Vec<u8>, _>("body"))?;
                let mut notice = json!({"id":row.get::<i64,_>("id"),"kind":row.get::<String,_>("kind"),
                "severity":row.get::<String,_>("severity"),"message":body["message"],
                "created_at":row.get::<i64,_>("created_at"),"read_at":read_at});
                if let Some(action) = body["action"].as_str() {
                    notice["action"] = json!(action);
                }
                // The agents a model problem affects, as this person may see them.
                if body["agents"].is_array() {
                    notice["agents"] = body["agents"].clone();
                    notice["agents_more"] = body["agents_more"].clone();
                    notice["model"] = body["target"].clone();
                }
                notices.push(notice);
            }
            Ok(json!({"notices": notices, "unread": unread}))
        })
    }
    fn unread_notices<'a>(
        &'a self,
    ) -> impl std::future::Future<Output = Result<Vec<(i64, String)>>> + Send + 'a {
        webagent_boundary::future(async move {
            Ok(sqlx::query_as(
                "SELECT id,kind FROM user_notices WHERE read_at IS NULL OR remind_at<=? \
                 ORDER BY id DESC LIMIT ?",
            )
            .bind(webagent_host_core::now() as i64)
            .bind(KEEP_ROWS)
            .fetch_all(&self.pool)
            .await?)
        })
    }
    fn put_notice_away(
        &self,
        id: i64,
        until: i64,
    ) -> impl std::future::Future<Output = Result<bool>> + Send + '_ {
        webagent_boundary::future(async move {
            let put = sqlx::query(
                "UPDATE user_notices SET remind_at=?,read_at=COALESCE(read_at,?) WHERE id=?",
            )
            .bind(until)
            .bind(webagent_host_core::now() as i64)
            .bind(id)
            .execute(&self.pool)
            .await?;
            Ok(put.rows_affected() > 0)
        })
    }
    fn returned_notices(
        &self,
        since: i64,
        now: i64,
    ) -> impl std::future::Future<Output = Result<Vec<i64>>> + Send + '_ {
        webagent_boundary::future(async move {
            Ok(
                sqlx::query_scalar(
                    "SELECT id FROM user_notices WHERE remind_at>? AND remind_at<=?",
                )
                .bind(since)
                .bind(now)
                .fetch_all(&self.pool)
                .await?,
            )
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
                    sqlx::query(
                        "UPDATE user_notices SET read_at=?,remind_at=NULL \
                         WHERE id=? AND (read_at IS NULL OR remind_at<=?)",
                    )
                    .bind(now)
                    .bind(id)
                    .bind(now)
                    .execute(&self.pool)
                    .await?
                }
                None => {
                    sqlx::query(
                        "UPDATE user_notices SET read_at=?,remind_at=NULL \
                         WHERE read_at IS NULL OR remind_at<=?",
                    )
                    .bind(now)
                    .bind(now)
                    .execute(&self.pool)
                    .await?
                }
            };
            Ok(result.rows_affected())
        })
    }
}
