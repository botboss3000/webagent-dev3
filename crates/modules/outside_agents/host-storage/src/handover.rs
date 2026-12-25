//! The tables of the links an outside agent hands to its person and of the pages they open. They
//! end with their connection; the host crate makes and opens them.
use anyhow::Result;
use sqlx::{SqliteConnection, SqlitePool};
use webagent_storage_host::StorageStore;

/// How long a link or page stays after its time, so a late visitor reads why it is over.
const RETENTION: i64 = 7 * 24 * 60 * 60;

/// Create the two tables in the application database. They are there, and not in the person's
/// own, because nobody knows whose link it is before it is looked up.
pub(crate) async fn schema(pool: &SqlitePool) -> Result<()> {
    sqlx::raw_sql(
        "CREATE TABLE IF NOT EXISTS handover_links(
            token_hash BLOB PRIMARY KEY,link_id TEXT NOT NULL UNIQUE,who TEXT NOT NULL,
            user_id TEXT NOT NULL,session_id TEXT NOT NULL,agent_id TEXT NOT NULL,
            request_id TEXT NOT NULL,connection_id TEXT NOT NULL,created_at INTEGER NOT NULL,
            expires_at INTEGER NOT NULL,used_at INTEGER,ended_at INTEGER);
        CREATE INDEX IF NOT EXISTS handover_links_request ON handover_links(request_id,created_at);
        CREATE INDEX IF NOT EXISTS handover_links_connection ON handover_links(connection_id);
        CREATE INDEX IF NOT EXISTS handover_links_end ON handover_links(expires_at);
        CREATE TABLE IF NOT EXISTS handover_pages(
            token_hash BLOB PRIMARY KEY,user_id TEXT NOT NULL,generation TEXT NOT NULL,
            session_id TEXT NOT NULL,agent_id TEXT NOT NULL,connection_id TEXT NOT NULL,
            created_at INTEGER NOT NULL,expires_at INTEGER NOT NULL,ended_at INTEGER);
        CREATE INDEX IF NOT EXISTS handover_pages_chat ON handover_pages(session_id);
        CREATE INDEX IF NOT EXISTS handover_pages_connection ON handover_pages(connection_id);
        CREATE INDEX IF NOT EXISTS handover_pages_end ON handover_pages(expires_at);",
    )
    .execute(pool)
    .await?;
    Ok(())
}

/// End every link and page of a connection, in the transaction that ends it.
pub(crate) async fn end_for_connection(
    conn: &mut SqliteConnection,
    id: &str,
    now: i64,
) -> Result<()> {
    for table in ["handover_links", "handover_pages"] {
        let end =
            format!("UPDATE {table} SET ended_at=? WHERE connection_id=? AND ended_at IS NULL");
        sqlx::query(&end)
            .bind(now)
            .bind(id)
            .execute(&mut *conn)
            .await?;
    }
    Ok(())
}

/// Delete old rows, at most `rows` of each table.
pub(crate) async fn pass(store: &StorageStore, now: i64, rows: i64) -> Result<()> {
    for table in ["handover_links", "handover_pages"] {
        let old = format!(
            "DELETE FROM {table} WHERE rowid IN \
             (SELECT rowid FROM {table} WHERE expires_at<=? LIMIT ?)"
        );
        sqlx::query(&old)
            .bind(now - RETENTION)
            .bind(rows)
            .execute(&store.app_pool)
            .await?;
    }
    Ok(())
}
