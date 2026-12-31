//! The tables of the messages between app users and the administrators, in the application
//! database (docs/app-messages.md). Only the schema is here, so every application database has
//! them; their one reader and writer is `webagent-app-messages`. Plain columns hold ids, states,
//! counts and times; subjects and texts are sealed. Account ids are no foreign keys, because
//! accounts live in a database of their own.
use anyhow::Result;
use sqlx::SqlitePool;

pub(crate) async fn schema(pool: &SqlitePool) -> Result<()> {
    sqlx::raw_sql(
        "CREATE TABLE IF NOT EXISTS app_conversation(
            id TEXT PRIMARY KEY,user_id TEXT NOT NULL,
            source_type TEXT NOT NULL,source_id TEXT NOT NULL,
            state TEXT NOT NULL CHECK(state IN('waiting_for_us','waiting_for_user','open','closed')),
            replies INTEGER NOT NULL DEFAULT 1,
            started_by TEXT NOT NULL CHECK(started_by IN('user','administrators','app')),
            user_read INTEGER NOT NULL DEFAULT 0,team_read INTEGER NOT NULL DEFAULT 0,
            created_at INTEGER NOT NULL,updated_at INTEGER NOT NULL,closed_at INTEGER,
            subject BLOB NOT NULL);
        CREATE INDEX IF NOT EXISTS app_conversation_user ON app_conversation(user_id,updated_at);
        CREATE INDEX IF NOT EXISTS app_conversation_state ON app_conversation(state,updated_at);
        CREATE TABLE IF NOT EXISTS app_message(
            number INTEGER PRIMARY KEY AUTOINCREMENT,
            conversation_id TEXT NOT NULL REFERENCES app_conversation(id) ON DELETE CASCADE,
            side TEXT NOT NULL CHECK(side IN('user','administrators','app')),
            author TEXT,reference TEXT NOT NULL UNIQUE,
            created_at INTEGER NOT NULL,body BLOB NOT NULL);
        CREATE INDEX IF NOT EXISTS app_message_conversation
            ON app_message(conversation_id,number);
        CREATE TABLE IF NOT EXISTS app_announcement(
            number INTEGER PRIMARY KEY AUTOINCREMENT,
            tier TEXT,author TEXT NOT NULL,reference TEXT NOT NULL UNIQUE,
            created_at INTEGER NOT NULL,body BLOB NOT NULL);
        CREATE TABLE IF NOT EXISTS app_announcement_recipient(
            announcement INTEGER NOT NULL REFERENCES app_announcement(number) ON DELETE CASCADE,
            user_id TEXT NOT NULL,read_at INTEGER,
            PRIMARY KEY(announcement,user_id));
        CREATE INDEX IF NOT EXISTS app_announcement_recipient_user
            ON app_announcement_recipient(user_id,announcement);",
    )
    .execute(pool)
    .await?;
    Ok(())
}
