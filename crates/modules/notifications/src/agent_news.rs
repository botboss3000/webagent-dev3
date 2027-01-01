//! The one reader and writer of `agent_news` (application plane): what agents did, kept for the
//! Notifications page (docs/agent-notifications.md). The relay adds a row for the person of each
//! push event of a run ([`enqueue`]), in the transaction that raises the account's watermark. The
//! row waits until `webagent-push` decided what the run means, with the rules the phone uses, and
//! gave it a type and its sealed title and text ([`show`]), or dropped it. Plain columns hold ids,
//! the type and times only.
use crate::push::jobs::Staged;
use crate::push::presence;
use anyhow::Result;
use sqlx::sqlite::SqliteRow;
use sqlx::{QueryBuilder, Row, Sqlite, SqliteConnection, SqlitePool};

/// Seconds an entry is kept.
const KEEP: i64 = 30 * 86_400;
/// Most entries kept for one person.
const KEEP_ROWS: i64 = 500;
/// Seconds a taken row is the taker's.
const LEASE: i64 = 60;
/// Looks at a waiting row after which it is dropped.
const MAX_ATTEMPTS: i64 = 30;
/// A look counts as having read an entry only this many seconds after its event.
pub const READ_AFTER: i64 = 3;

pub(crate) async fn schema(pool: &SqlitePool) -> Result<()> {
    sqlx::raw_sql(
        "CREATE TABLE IF NOT EXISTS agent_news(
            id INTEGER PRIMARY KEY AUTOINCREMENT,person TEXT NOT NULL,event_id TEXT NOT NULL,
            kind TEXT NOT NULL,owner_user TEXT NOT NULL,agent_id TEXT NOT NULL,
            session_id TEXT NOT NULL,run_id TEXT,event_at INTEGER NOT NULL,
            due_at INTEGER,attempts INTEGER NOT NULL DEFAULT 0,
            type TEXT,body BLOB,read_at INTEGER,shown_at INTEGER,UNIQUE(person,event_id));
        CREATE INDEX IF NOT EXISTS agent_news_due ON agent_news(due_at) WHERE due_at IS NOT NULL;
        CREATE INDEX IF NOT EXISTS agent_news_person ON agent_news(person,id);
        CREATE INDEX IF NOT EXISTS agent_news_unread ON agent_news(person,session_id)
            WHERE read_at IS NULL AND due_at IS NULL;
        CREATE INDEX IF NOT EXISTS agent_news_shown ON agent_news(person,shown_at);
        CREATE INDEX IF NOT EXISTS agent_news_session ON agent_news(session_id);
        CREATE INDEX IF NOT EXISTS agent_news_age ON agent_news(event_at);",
    )
    .execute(pool)
    .await?;
    crate::choices::schema(pool).await
}

/// A row that waits for its text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Waiting {
    pub id: i64,
    pub person: String,
    pub event_id: String,
    /// The push event's kind (`push.*`).
    pub kind: String,
    /// The chat's owner, whose database holds the run.
    pub owner: String,
    pub session_id: String,
    pub run_id: Option<String>,
    pub event_at: i64,
    pub attempts: i64,
}

/// An entry as the page lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub id: i64,
    pub kind: String,
    pub agent_id: String,
    pub session_id: String,
    /// The sealed title, text and severity.
    pub body: Vec<u8>,
    pub event_at: i64,
    pub read_at: Option<i64>,
}

fn entry(row: &SqliteRow) -> Entry {
    Entry {
        id: row.get("id"),
        kind: row.get("type"),
        agent_id: row.get("agent_id"),
        session_id: row.get("session_id"),
        body: row.get("body"),
        event_at: row.get("event_at"),
        read_at: row.get("read_at"),
    }
}

/// Adds the event `staged` of `agent` for its person, inside the relay's transaction.
pub async fn enqueue(conn: &mut SqliteConnection, staged: Staged<'_>, agent: &str) -> Result<u64> {
    Ok(sqlx::query(
        "INSERT OR IGNORE INTO agent_news(person,event_id,kind,owner_user,agent_id,session_id,\
         run_id,event_at,due_at) VALUES(?,?,?,?,?,?,?,?,?)",
    )
    .bind(staged.person)
    .bind(staged.event_id)
    .bind(staged.kind.as_str())
    .bind(staged.owner)
    .bind(agent)
    .bind(staged.session_id)
    .bind(staged.run_id)
    .bind(staged.event_at)
    .bind(staged.event_at)
    .execute(conn)
    .await?
    .rows_affected())
}

/// Takes the next waiting row for [`LEASE`] seconds.
pub async fn take(pool: &SqlitePool, now: i64) -> Result<Option<Waiting>> {
    Ok(sqlx::query(
        "UPDATE agent_news SET due_at=?,attempts=attempts+1 WHERE id=(SELECT id FROM agent_news \
         WHERE due_at<=? ORDER BY due_at,id LIMIT 1) AND due_at<=? RETURNING *",
    )
    .bind(now.saturating_add(LEASE))
    .bind(now)
    .bind(now)
    .fetch_optional(pool)
    .await?
    .map(|row| Waiting {
        id: row.get("id"),
        person: row.get("person"),
        event_id: row.get("event_id"),
        kind: row.get("kind"),
        owner: row.get("owner_user"),
        session_id: row.get("session_id"),
        run_id: row.get("run_id"),
        event_at: row.get("event_at"),
        attempts: row.get("attempts"),
    }))
}

/// When the next waiting row is due.
pub async fn next_due(pool: &SqlitePool) -> Result<Option<i64>> {
    Ok(
        sqlx::query_scalar("SELECT MIN(due_at) FROM agent_news WHERE due_at IS NOT NULL")
            .fetch_one(pool)
            .await?,
    )
}

/// Looks at a taken row again at `due`; after its last attempt it is dropped.
pub async fn later(pool: &SqlitePool, row: &Waiting, due: i64) -> Result<()> {
    if row.attempts >= MAX_ATTEMPTS {
        return drop_row(pool, row).await;
    }
    sqlx::query("UPDATE agent_news SET due_at=? WHERE id=? AND due_at IS NOT NULL")
        .bind(due)
        .bind(row.id)
        .execute(pool)
        .await?;
    Ok(())
}

/// The event turned out to be nothing for the page.
pub async fn drop_row(pool: &SqlitePool, row: &Waiting) -> Result<()> {
    sqlx::query("DELETE FROM agent_news WHERE id=? AND due_at IS NOT NULL")
        .bind(row.id)
        .execute(pool)
        .await?;
    Ok(())
}

/// Gives a waiting row its type, agent and sealed text, and removes the person's entries past
/// [`KEEP_ROWS`]. `read_at`: the person saw it in the chat already. `shown_at` (milliseconds) is
/// when it reached the page: a row can wait for its text while later events already have theirs.
pub async fn show(
    pool: &SqlitePool,
    row: &Waiting,
    kind: &str,
    agent: &str,
    body: &[u8],
    read_at: Option<i64>,
) -> Result<()> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::query(
        "UPDATE agent_news SET due_at=NULL,type=?,agent_id=?,body=?,read_at=?,\
         shown_at=CAST(unixepoch('subsec')*1000 AS INTEGER) WHERE id=? AND due_at IS NOT NULL",
    )
    .bind(kind)
    .bind(agent)
    .bind(body)
    .bind(read_at)
    .bind(row.id)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "DELETE FROM agent_news WHERE person=? AND due_at IS NULL AND id<=(SELECT id \
         FROM agent_news WHERE person=? AND due_at IS NULL ORDER BY id DESC LIMIT 1 OFFSET ?)",
    )
    .bind(&row.person)
    .bind(&row.person)
    .bind(KEEP_ROWS)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Which entries a page asks for.
#[derive(Clone, Copy, Debug, Default)]
pub struct Filter<'a> {
    /// Only entries older than this id.
    pub before: Option<i64>,
    pub agent: Option<&'a str>,
    pub kind: Option<&'a str>,
    pub unread: bool,
}

/// `person`'s entries, newest first.
pub async fn list(
    pool: &SqlitePool,
    person: &str,
    filter: Filter<'_>,
    limit: i64,
) -> Result<Vec<Entry>> {
    let mut query: QueryBuilder<Sqlite> = QueryBuilder::new(
        "SELECT id,type,agent_id,session_id,body,event_at,read_at FROM agent_news WHERE person=",
    );
    query.push_bind(person).push(" AND due_at IS NULL");
    if let Some(before) = filter.before {
        query.push(" AND id<").push_bind(before);
    }
    if let Some(agent) = filter.agent {
        query.push(" AND agent_id=").push_bind(agent);
    }
    if let Some(kind) = filter.kind {
        query.push(" AND type=").push_bind(kind);
    }
    if filter.unread {
        query.push(" AND read_at IS NULL");
    }
    query.push(" ORDER BY id DESC LIMIT ").push_bind(limit);
    Ok(query
        .build()
        .fetch_all(pool)
        .await?
        .iter()
        .map(entry)
        .collect())
}

/// When the newest entry of `person` reached the page, in milliseconds; 0 without one.
pub async fn newest(pool: &SqlitePool, person: &str) -> Result<i64> {
    Ok(
        sqlx::query_scalar("SELECT COALESCE(MAX(shown_at),0) FROM agent_news WHERE person=?")
            .bind(person)
            .fetch_one(pool)
            .await?,
    )
}

/// `person`'s unread entries that reached the page after `since`, oldest first, each with when it
/// did. Of more than `limit` only the newest.
pub async fn arrived(
    pool: &SqlitePool,
    person: &str,
    since: i64,
    limit: i64,
) -> Result<Vec<(i64, Entry)>> {
    let mut rows: Vec<(i64, Entry)> = sqlx::query(
        "SELECT id,type,agent_id,session_id,body,event_at,read_at,shown_at FROM agent_news \
         WHERE person=? AND shown_at>? AND due_at IS NULL AND read_at IS NULL \
         ORDER BY shown_at DESC,id DESC LIMIT ?",
    )
    .bind(person)
    .bind(since)
    .bind(limit)
    .fetch_all(pool)
    .await?
    .iter()
    .map(|row| (row.get("shown_at"), entry(row)))
    .collect();
    rows.reverse();
    Ok(rows)
}

/// How many of `person`'s entries are unread.
pub async fn unread(pool: &SqlitePool, person: &str) -> Result<i64> {
    Ok(sqlx::query_scalar(
        "SELECT COUNT(*) FROM agent_news WHERE person=? AND due_at IS NULL AND read_at IS NULL",
    )
    .bind(person)
    .fetch_one(pool)
    .await?)
}

/// What [`mark_read`] marks.
#[derive(Clone, Copy, Debug)]
pub enum Which<'a> {
    One(i64),
    Agent(&'a str),
    All,
}

/// Marks `person`'s entries as read. Returns how many were unread.
pub async fn mark_read(pool: &SqlitePool, person: &str, which: Which<'_>, now: i64) -> Result<u64> {
    let mut query: QueryBuilder<Sqlite> = QueryBuilder::new("UPDATE agent_news SET read_at=");
    query
        .push_bind(now)
        .push(" WHERE person=")
        .push_bind(person);
    query.push(" AND due_at IS NULL AND read_at IS NULL");
    match which {
        Which::One(id) => query.push(" AND id=").push_bind(id),
        Which::Agent(agent) => query.push(" AND agent_id=").push_bind(agent),
        Which::All => &mut query,
    };
    Ok(query.build().execute(pool).await?.rows_affected())
}

/// Marks as read what `person` saw in its chat: they looked at it after the event
/// ([`presence`]).
pub async fn mark_looked(pool: &SqlitePool, person: &str, now: i64) -> Result<()> {
    let chats: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT session_id FROM agent_news \
         WHERE person=? AND due_at IS NULL AND read_at IS NULL",
    )
    .bind(person)
    .fetch_all(pool)
    .await?;
    for chat in chats {
        let Some(look) = presence::last_look(person, &chat, now) else {
            continue;
        };
        sqlx::query(
            "UPDATE agent_news SET read_at=? WHERE person=? AND session_id=? AND due_at IS NULL \
             AND read_at IS NULL AND event_at<=?",
        )
        .bind(look)
        .bind(person)
        .bind(&chat)
        .bind(look - READ_AFTER)
        .execute(pool)
        .await?;
    }
    Ok(())
}

/// Removes `person`'s entries about a chat they can no longer see.
pub async fn lost_chat(pool: &SqlitePool, person: &str, session: &str) -> Result<()> {
    sqlx::query("DELETE FROM agent_news WHERE person=? AND session_id=?")
        .bind(person)
        .bind(session)
        .execute(pool)
        .await?;
    Ok(())
}

/// Removes entries past their time; part of the hourly clean-up.
pub async fn clean_up(pool: &SqlitePool, now: i64) -> Result<()> {
    sqlx::query("DELETE FROM agent_news WHERE event_at<?")
        .bind(now - KEEP)
        .execute(pool)
        .await?;
    Ok(())
}

/// Deletes a deleted chat's entries.
pub async fn forget_chat(conn: &mut SqliteConnection, session: &str) -> Result<()> {
    sqlx::query("DELETE FROM agent_news WHERE session_id=?")
        .bind(session)
        .execute(conn)
        .await?;
    Ok(())
}

/// Deletes the entries of a deleted agent.
pub async fn forget_agent(conn: &mut SqliteConnection, agent: &str) -> Result<()> {
    sqlx::query("DELETE FROM agent_news WHERE agent_id=?")
        .bind(agent)
        .execute(conn)
        .await?;
    Ok(())
}

/// Deletes a deleted account's entries and choices, and what others were told about its chats.
pub async fn forget_person(conn: &mut SqliteConnection, user: &str) -> Result<()> {
    sqlx::query("DELETE FROM agent_news WHERE person=? OR owner_user=?")
        .bind(user)
        .bind(user)
        .execute(&mut *conn)
        .await?;
    crate::choices::forget_person(conn, user).await
}

#[cfg(test)]
#[path = "agent_news_tests.rs"]
mod tests;
