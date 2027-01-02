//! The one writer of `help_alerts` (application plane): which staff members should see that a
//! person in a chat asked for help. Ids and times only, never a name, reason or chat text. It is
//! an index: the request itself is in the chat owner's database, and readers check it there
//! before they show or send anything (docs/shared-conversations.md).
use anyhow::Result;
use sqlx::{SqliteConnection, SqlitePool};

/// Create the table and its indexes in the application database.
pub async fn schema(pool: &SqlitePool) -> Result<()> {
    sqlx::raw_sql(
        "CREATE TABLE IF NOT EXISTS help_alerts(
            session_id TEXT NOT NULL,user_id TEXT NOT NULL,request_id TEXT NOT NULL,
            agent_id TEXT NOT NULL,owner_id TEXT NOT NULL,requested_at INTEGER NOT NULL,
            reminded_at INTEGER,remind_at INTEGER,back_at INTEGER,
            PRIMARY KEY(session_id,user_id));
        CREATE INDEX IF NOT EXISTS help_alerts_user ON help_alerts(user_id,requested_at);
        CREATE INDEX IF NOT EXISTS help_alerts_agent ON help_alerts(agent_id,requested_at);
        CREATE INDEX IF NOT EXISTS help_alerts_age ON help_alerts(requested_at);",
    )
    .execute(pool)
    .await?;
    // What one person put away came after the table.
    for column in ["remind_at", "back_at"] {
        let has: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('help_alerts') WHERE name=?)",
        )
        .bind(column)
        .fetch_one(pool)
        .await?;
        if !has {
            sqlx::query(&format!(
                "ALTER TABLE help_alerts ADD COLUMN {column} INTEGER"
            ))
            .execute(pool)
            .await?;
        }
    }
    Ok(())
}

/// One staff member's alert about a chat's open request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HelpAlert {
    pub session_id: String,
    /// The staff member alerted.
    pub user_id: String,
    pub request_id: String,
    pub agent_id: String,
    /// The chat's owner, whose database holds the request.
    pub owner_id: String,
    pub requested_at: i64,
    pub reminded_at: Option<i64>,
}

type AlertRow = (String, String, String, String, String, i64, Option<i64>);
const COLUMNS: &str = "session_id,user_id,request_id,agent_id,owner_id,requested_at,reminded_at";

impl From<AlertRow> for HelpAlert {
    fn from(row: AlertRow) -> Self {
        Self {
            session_id: row.0,
            user_id: row.1,
            request_id: row.2,
            agent_id: row.3,
            owner_id: row.4,
            requested_at: row.5,
            reminded_at: row.6,
        }
    }
}

/// A chat of an agent where a person waits for staff.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WaitingChat {
    pub session_id: String,
    pub owner_id: String,
    pub request_id: String,
    pub requested_at: i64,
}

/// Alerts one person of a request. A newer request of the chat takes the older one's place and an
/// older one changes nothing; repeating it keeps the reminder.
pub async fn put(
    conn: &mut SqliteConnection,
    session_id: &str,
    user_id: &str,
    request_id: &str,
    agent_id: &str,
    owner_id: &str,
    requested_at: i64,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO help_alerts(session_id,user_id,request_id,agent_id,owner_id,requested_at) \
         VALUES(?,?,?,?,?,?) ON CONFLICT(session_id,user_id) DO UPDATE SET \
         reminded_at=CASE WHEN help_alerts.request_id=excluded.request_id \
         THEN help_alerts.reminded_at END,\
         remind_at=CASE WHEN help_alerts.request_id=excluded.request_id \
         THEN help_alerts.remind_at END,back_at=CASE WHEN help_alerts.request_id=excluded.request_id \
         THEN help_alerts.back_at END,request_id=excluded.request_id,\
         agent_id=excluded.agent_id,owner_id=excluded.owner_id,requested_at=excluded.requested_at \
         WHERE excluded.requested_at>=help_alerts.requested_at",
    )
    .bind(session_id)
    .bind(user_id)
    .bind(request_id)
    .bind(agent_id)
    .bind(owner_id)
    .bind(requested_at)
    .execute(conn)
    .await?;
    Ok(())
}

/// Clears everybody's alert about request `request_id`; a newer request of the chat keeps its own.
/// Returns how many went.
pub async fn clear_request(
    conn: &mut SqliteConnection,
    session_id: &str,
    request_id: &str,
) -> Result<u64> {
    Ok(
        sqlx::query("DELETE FROM help_alerts WHERE session_id=? AND request_id=?")
            .bind(session_id)
            .bind(request_id)
            .execute(conn)
            .await?
            .rows_affected(),
    )
}

/// Clears one person's alert about request `request_id` (they are no staff any more).
pub async fn clear_person(
    conn: &mut SqliteConnection,
    session_id: &str,
    user_id: &str,
    request_id: &str,
) -> Result<()> {
    sqlx::query("DELETE FROM help_alerts WHERE session_id=? AND user_id=? AND request_id=?")
        .bind(session_id)
        .bind(user_id)
        .bind(request_id)
        .execute(conn)
        .await?;
    Ok(())
}

/// One person's alerts, newest first.
pub async fn for_user(pool: &SqlitePool, user_id: &str, limit: i64) -> Result<Vec<HelpAlert>> {
    let rows: Vec<AlertRow> = sqlx::query_as(&format!(
        "SELECT {COLUMNS} FROM help_alerts WHERE user_id=? \
         ORDER BY requested_at DESC,session_id LIMIT ?"
    ))
    .bind(user_id)
    .bind(limit)
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().map(HelpAlert::from).collect())
}

/// How many alerts one person has.
pub async fn count_for_user(pool: &SqlitePool, user_id: &str) -> Result<i64> {
    Ok(
        sqlx::query_scalar("SELECT COUNT(*) FROM help_alerts WHERE user_id=?")
            .bind(user_id)
            .fetch_one(pool)
            .await?,
    )
}

/// The chats of an agent where a person waits, newest request first, each once however many staff
/// members were alerted.
pub async fn for_agent(pool: &SqlitePool, agent_id: &str, limit: i64) -> Result<Vec<WaitingChat>> {
    let rows: Vec<(String, String, String, i64)> = sqlx::query_as(
        "SELECT DISTINCT session_id,owner_id,request_id,requested_at FROM help_alerts \
         WHERE agent_id=? ORDER BY requested_at DESC,session_id LIMIT ?",
    )
    .bind(agent_id)
    .bind(limit)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(
            |(session_id, owner_id, request_id, requested_at)| WaitingChat {
                session_id,
                owner_id,
                request_id,
                requested_at,
            },
        )
        .collect())
}

/// What the hourly pass looks at: requests asked at or before `expire_before`, and those not
/// reminded of that were asked at or before `remind_before` (`None`: no reminders).
#[derive(Clone, Copy, Debug)]
pub struct Due<'a> {
    pub expire_before: i64,
    pub remind_before: Option<i64>,
    /// Only chats after this id; empty for the first page. A chat that stays due never holds up
    /// the others.
    pub after_session: &'a str,
    pub chats: i64,
}

/// Every alert of the next due chats, chat by chat in the order of their ids.
pub async fn due(pool: &SqlitePool, due: Due<'_>) -> Result<Vec<HelpAlert>> {
    let rows: Vec<AlertRow> = sqlx::query_as(&format!(
        "SELECT {COLUMNS} FROM help_alerts WHERE session_id IN (\
         SELECT DISTINCT session_id FROM help_alerts WHERE session_id>? \
         AND (requested_at<=? OR (requested_at<=? AND reminded_at IS NULL)) \
         ORDER BY session_id LIMIT ?) ORDER BY session_id,user_id"
    ))
    .bind(due.after_session)
    .bind(due.expire_before)
    .bind(due.remind_before.unwrap_or(i64::MIN))
    .bind(due.chats)
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().map(HelpAlert::from).collect())
}

/// Marks request `request_id` as reminded of. False when it was already, or is gone: nothing is
/// sent then.
pub async fn mark_reminded(
    conn: &mut SqliteConnection,
    session_id: &str,
    request_id: &str,
    now: i64,
) -> Result<bool> {
    Ok(sqlx::query(
        "UPDATE help_alerts SET reminded_at=? \
         WHERE session_id=? AND request_id=? AND reminded_at IS NULL",
    )
    .bind(now)
    .bind(session_id)
    .bind(request_id)
    .execute(conn)
    .await?
    .rows_affected()
        > 0)
}

/// Seconds after which an alert that came back shows in an open app, so that no look that runs
/// beside [`bring_back`] misses it.
const BACK_AFTER: i64 = 2;

/// Puts `user_id`'s alert about the request of chat `session_id` away until `until`. Whether
/// there is one.
pub async fn put_away(
    pool: &SqlitePool,
    user_id: &str,
    session_id: &str,
    until: i64,
) -> Result<bool> {
    let put = sqlx::query(
        "UPDATE help_alerts SET remind_at=?,back_at=NULL WHERE session_id=? AND user_id=?",
    )
    .bind(until)
    .bind(session_id)
    .bind(user_id)
    .execute(pool)
    .await?;
    Ok(put.rows_affected() > 0)
}

/// The alerts put away whose time came.
pub async fn due_back(pool: &SqlitePool, now: i64, limit: i64) -> Result<Vec<HelpAlert>> {
    let rows: Vec<AlertRow> = sqlx::query_as(&format!(
        "SELECT {COLUMNS} FROM help_alerts WHERE remind_at<=? ORDER BY remind_at LIMIT ?"
    ))
    .bind(now)
    .bind(limit)
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().map(HelpAlert::from).collect())
}

/// When the next one put away comes back.
pub async fn next_back(pool: &SqlitePool) -> Result<Option<i64>> {
    Ok(
        sqlx::query_scalar("SELECT MIN(remind_at) FROM help_alerts WHERE remind_at IS NOT NULL")
            .fetch_one(pool)
            .await?,
    )
}

/// Marks a due alert as back. False when it was already, or went meanwhile.
pub async fn bring_back(conn: &mut SqliteConnection, alert: &HelpAlert, now: i64) -> Result<bool> {
    let back = sqlx::query(
        "UPDATE help_alerts SET remind_at=NULL,back_at=? \
         WHERE session_id=? AND user_id=? AND request_id=? AND remind_at<=?",
    )
    .bind(now + BACK_AFTER)
    .bind(&alert.session_id)
    .bind(&alert.user_id)
    .bind(&alert.request_id)
    .bind(now)
    .execute(conn)
    .await?;
    Ok(back.rows_affected() > 0)
}

/// The chats whose alert came back to `user_id` after `since`, up to `now`.
pub async fn returned(
    pool: &SqlitePool,
    user_id: &str,
    since: i64,
    now: i64,
) -> Result<Vec<String>> {
    Ok(sqlx::query_scalar(
        "SELECT session_id FROM help_alerts WHERE user_id=? AND back_at>? AND back_at<=?",
    )
    .bind(user_id)
    .bind(since)
    .bind(now)
    .fetch_all(pool)
    .await?)
}

/// Deletes a deleted chat's alerts.
pub async fn forget_chat(conn: &mut SqliteConnection, session_id: &str) -> Result<()> {
    sqlx::query("DELETE FROM help_alerts WHERE session_id=?")
        .bind(session_id)
        .execute(conn)
        .await?;
    Ok(())
}

/// Deletes the alerts of every chat of a deleted agent.
pub async fn forget_agent(conn: &mut SqliteConnection, agent_id: &str) -> Result<()> {
    sqlx::query("DELETE FROM help_alerts WHERE agent_id=?")
        .bind(agent_id)
        .execute(conn)
        .await?;
    Ok(())
}

/// Deletes a deleted account's alerts and those about its chats.
pub async fn forget_person(conn: &mut SqliteConnection, user_id: &str) -> Result<()> {
    sqlx::query("DELETE FROM help_alerts WHERE user_id=? OR owner_id=?")
        .bind(user_id)
        .bind(user_id)
        .execute(conn)
        .await?;
    Ok(())
}

#[cfg(test)]
#[path = "help_alerts_tests.rs"]
mod tests;
