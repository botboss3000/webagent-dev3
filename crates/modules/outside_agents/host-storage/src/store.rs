//! The two tables: reading a connection, ending one and the clean-up.
use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::{sqlite::SqliteRow, Row, SqliteConnection, SqlitePool};
use webagent_outside_agents::{Basis, ClientFacts, Connection, EndReason, Way};
use webagent_storage_host::StorageStore;

const DAY: i64 = 24 * 60 * 60;
/// Tokens stay this long after their use or end, so a second use is still recognised.
const TOKEN_RETENTION: i64 = 7 * DAY;
/// An ended connection stays this long, so the person's next one continues its line.
const CONNECTION_RETENTION: i64 = 30 * DAY;
/// Rows one clean-up statement touches, so it never holds the database for long.
const PASS_ROWS: i64 = 500;

/// Create the tables in the application database.
pub async fn schema(pool: &SqlitePool) -> Result<()> {
    sqlx::raw_sql(
        "CREATE TABLE IF NOT EXISTS outside_connections(
            id TEXT PRIMARY KEY,line_id TEXT NOT NULL,user_id TEXT NOT NULL,agent_id TEXT NOT NULL,
            way TEXT NOT NULL,created_at INTEGER NOT NULL,expires_at INTEGER NOT NULL,
            last_used_at INTEGER,ended_at INTEGER,end_reason TEXT,stopped_at INTEGER,
            client_key BLOB NOT NULL,visitor_proof BLOB,value BLOB NOT NULL);
        CREATE INDEX IF NOT EXISTS outside_connections_line
            ON outside_connections(user_id,agent_id,way,client_key);
        CREATE INDEX IF NOT EXISTS outside_connections_proof
            ON outside_connections(visitor_proof) WHERE visitor_proof IS NOT NULL;
        CREATE INDEX IF NOT EXISTS outside_connections_user
            ON outside_connections(user_id,ended_at,expires_at);
        CREATE INDEX IF NOT EXISTS outside_connections_stop
            ON outside_connections(ended_at) WHERE ended_at IS NOT NULL AND stopped_at IS NULL;
        CREATE INDEX IF NOT EXISTS outside_connections_end
            ON outside_connections(expires_at) WHERE ended_at IS NULL;
        CREATE TABLE IF NOT EXISTS outside_tokens(
            token_hash BLOB PRIMARY KEY,kind TEXT NOT NULL,connection_id TEXT,user_id TEXT NOT NULL,
            created_at INTEGER NOT NULL,expires_at INTEGER NOT NULL,used_at INTEGER,
            parent_hash BLOB,superseded_at INTEGER,value BLOB NOT NULL);
        CREATE INDEX IF NOT EXISTS outside_tokens_connection ON outside_tokens(connection_id);
        CREATE INDEX IF NOT EXISTS outside_tokens_parent
            ON outside_tokens(parent_hash) WHERE parent_hash IS NOT NULL;
        CREATE INDEX IF NOT EXISTS outside_tokens_user ON outside_tokens(user_id);
        CREATE INDEX IF NOT EXISTS outside_tokens_end ON outside_tokens(expires_at);",
    )
    .execute(pool)
    .await?;
    unused_column(pool).await?;
    crate::handover::schema(pool).await
}

/// The column a table made by an older release does not have. One write transaction, so two
/// processes that start together add it once.
async fn unused_column(pool: &SqlitePool) -> Result<()> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let there: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('outside_connections') \
         WHERE name='unused_after')",
    )
    .fetch_one(&mut *tx)
    .await?;
    if !there {
        sqlx::query("ALTER TABLE outside_connections ADD COLUMN unused_after INTEGER")
            .execute(&mut *tx)
            .await?;
    }
    Ok(tx.commit().await?)
}

/// Only this digest of a token is stored.
pub fn digest(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}

/// The sealed part of a connection's row.
#[derive(Serialize, Deserialize)]
pub struct Sealed {
    pub resource: String,
    pub client: ClientFacts,
    pub basis: Basis,
}

/// The columns `connection_of` reads, of the table named or aliased `c`. Never `SELECT *`: SQLite
/// prepares a statement again when another process changed the table, and the driver panics on a
/// row that then has more columns than it was told.
pub const COLUMNS: &str = "c.id,c.line_id,c.user_id,c.agent_id,c.way,c.created_at,c.expires_at,\
    c.last_used_at,c.unused_after,c.ended_at,c.end_reason,c.value";

pub fn connection_of(store: &StorageStore, row: &SqliteRow) -> Result<Connection> {
    let sealed: Sealed = serde_json::from_value(store.unseal(&row.get::<Vec<u8>, _>("value"))?)?;
    let way = Way::parse(row.get("way")).ok_or_else(|| anyhow!("Unknown connection way"))?;
    let ended = match row.get::<Option<i64>, _>("ended_at") {
        Some(at) => {
            let reason = row
                .get::<Option<&str>, _>("end_reason")
                .and_then(EndReason::parse)
                .ok_or_else(|| anyhow!("Unknown reason of an ended connection"))?;
            Some((at, reason))
        }
        None => None,
    };
    Ok(Connection {
        id: row.get("id"),
        line_id: row.get("line_id"),
        user_id: row.get("user_id"),
        agent_id: row.get("agent_id"),
        way,
        created_at: row.get("created_at"),
        expires_at: row.get("expires_at"),
        last_used_at: row.get("last_used_at"),
        unused_after: row.get("unused_after"),
        ended,
        resource: sealed.resource,
        client: sealed.client,
        basis: sealed.basis,
    })
}

pub async fn connection(store: &StorageStore, id: &str) -> Result<Option<Connection>> {
    sqlx::query(&format!(
        "SELECT {COLUMNS} FROM outside_connections c WHERE c.id=?"
    ))
    .bind(id)
    .fetch_optional(&store.app_pool)
    .await?
    .map(|row| connection_of(store, &row))
    .transpose()
}

/// An entry of the access audit; ids, way and reason only, never a token.
pub async fn audit(
    store: &StorageStore,
    conn: &mut SqliteConnection,
    kind: &str,
    detail: &Value,
) -> Result<()> {
    sqlx::query("INSERT INTO events(session_id,kind,payload) VALUES('',?,?)")
        .bind(kind)
        .bind(store.seal(detail)?)
        .execute(conn)
        .await?;
    Ok(())
}

/// End a connection for good: from this commit on every check fails and no token of it is
/// left. Its chats stay. `false` when there is none or it had already ended.
pub async fn end(store: &StorageStore, id: &str, reason: EndReason, now: i64) -> Result<bool> {
    let mut tx = store.app_pool.begin_with("BEGIN IMMEDIATE").await?;
    let ended = end_in(store, &mut tx, id, reason, now).await?;
    tx.commit().await?;
    Ok(ended)
}

pub async fn end_in(
    store: &StorageStore,
    conn: &mut SqliteConnection,
    id: &str,
    reason: EndReason,
    now: i64,
) -> Result<bool> {
    let row = sqlx::query(
        "UPDATE outside_connections SET ended_at=?,end_reason=? WHERE id=? AND ended_at IS NULL \
         RETURNING user_id,agent_id,way",
    )
    .bind(now)
    .bind(reason.as_str())
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    let Some(row) = row else {
        return Ok(false);
    };
    sqlx::query("DELETE FROM outside_tokens WHERE connection_id=?")
        .bind(id)
        .execute(&mut *conn)
        .await?;
    crate::handover::end_for_connection(conn, id, now).await?;
    let detail = json!({"connection_id":id,"user_id":row.get::<String, _>("user_id"),
        "agent_id":row.get::<String, _>("agent_id"),"way":row.get::<String, _>("way"),
        "reason":reason.as_str()});
    audit(store, conn, "outside_connection_ended", &detail).await?;
    Ok(true)
}

/// A connection that ended while its work is not known to be stopped.
#[derive(Clone, Debug)]
pub struct Unstopped {
    pub id: String,
    pub line_id: String,
    pub user_id: String,
    pub end_reason: String,
}

impl Unstopped {
    /// `connection`, which ended just now for `reason`.
    #[must_use]
    pub fn by(connection: Connection, reason: EndReason) -> Self {
        Self {
            id: connection.id,
            line_id: connection.line_id,
            user_id: connection.user_id,
            end_reason: reason.as_str().into(),
        }
    }
}

/// The connections whose work still has to be stopped, a bounded number each time.
pub async fn unstopped(store: &StorageStore) -> Result<Vec<Unstopped>> {
    let rows: Vec<(String, String, String, String)> = sqlx::query_as(
        "SELECT id,line_id,user_id,end_reason FROM outside_connections \
         WHERE ended_at IS NOT NULL AND stopped_at IS NULL ORDER BY ended_at LIMIT ?",
    )
    .bind(PASS_ROWS)
    .fetch_all(&store.app_pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, line_id, user_id, end_reason)| Unstopped {
            id,
            line_id,
            user_id,
            end_reason,
        })
        .collect())
}

/// Nothing of ended connection `id` runs any more.
pub async fn mark_stopped(store: &StorageStore, id: &str, now: i64) -> Result<()> {
    sqlx::query(
        "UPDATE outside_connections SET stopped_at=? \
         WHERE id=? AND ended_at IS NOT NULL AND stopped_at IS NULL",
    )
    .bind(now)
    .bind(id)
    .execute(&store.app_pool)
    .await?;
    Ok(())
}

/// The minute pass: writes down connections whose time is over and deletes old rows, a bounded
/// number each time. A visitor's ended connection stays until its guest is removed, because it
/// is the visitor's way back to its chats; and none goes before its work is known to be stopped.
pub async fn pass(store: &StorageStore, now: i64) -> Result<()> {
    let over = sqlx::query(&format!(
        "SELECT {COLUMNS} FROM outside_connections c WHERE ended_at IS NULL AND (expires_at<=?1 \
         OR COALESCE(last_used_at,created_at)+unused_after<=?1) LIMIT ?2"
    ))
    .bind(now)
    .bind(PASS_ROWS)
    .fetch_all(&store.app_pool)
    .await?;
    for row in &over {
        let connection = connection_of(store, row)?;
        if let Some(reason) = connection.over(now) {
            end(store, &connection.id, reason, now).await?;
        }
    }
    sqlx::query(
        "DELETE FROM outside_tokens WHERE token_hash IN (SELECT token_hash FROM outside_tokens \
         WHERE expires_at<=?1 OR used_at<=?1 LIMIT ?2)",
    )
    .bind(now - TOKEN_RETENTION)
    .bind(PASS_ROWS)
    .execute(&store.app_pool)
    .await?;
    sqlx::query(
        "DELETE FROM outside_connections WHERE id IN (SELECT id FROM outside_connections \
         WHERE ended_at<=? AND stopped_at IS NOT NULL AND visitor_proof IS NULL LIMIT ?)",
    )
    .bind(now - CONNECTION_RETENTION)
    .bind(PASS_ROWS)
    .execute(&store.app_pool)
    .await?;
    crate::handover::pass(store, now, PASS_ROWS).await
}
