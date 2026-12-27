//! `staff_chats` (application plane): the chats of others that staff of an agent joined, so that
//! lists of a person's chats find them. Only a list of chats to look at: who may be in a chat is
//! decided by the chat's own record alone (docs/shared-conversations.md). Joining and going stage
//! a row in the chat owner's transaction and the relay moves it here, so after a crash the list
//! is late but never wrong for good.
use crate::staging::event_id;
use anyhow::Result;
use serde_json::json;
use sqlx::{Row, Sqlite, SqliteConnection, SqlitePool, Transaction};

const JOINED: &str = "staff.joined";
const LEFT: &str = "staff.left";

/// Create the table and its indexes in the application database.
pub async fn schema(pool: &SqlitePool) -> Result<()> {
    sqlx::raw_sql(
        "CREATE TABLE IF NOT EXISTS staff_chats(
            session_id TEXT NOT NULL,user_id TEXT NOT NULL,agent_id TEXT NOT NULL,
            owner_id TEXT NOT NULL,joined_at INTEGER NOT NULL,PRIMARY KEY(session_id,user_id));
        CREATE INDEX IF NOT EXISTS staff_chats_user ON staff_chats(user_id);
        CREATE INDEX IF NOT EXISTS staff_chats_agent ON staff_chats(agent_id);",
    )
    .execute(pool)
    .await?;
    Ok(())
}

/// A staff member and the chat of `owner_id` they joined or left.
#[derive(Clone, Copy, Debug)]
pub struct Change<'a> {
    pub session_id: &'a str,
    pub user_id: &'a str,
    pub agent_id: &'a str,
    pub owner_id: &'a str,
    pub joined: bool,
}

/// Stage `change` in the chat owner's transaction that makes it.
pub async fn stage(tx: &mut Transaction<'_, Sqlite>, change: &Change<'_>) -> Result<()> {
    // A person comes and goes any number of times, so each change is an event of its own.
    let nonce: String = sqlx::query_scalar("SELECT lower(hex(randomblob(16)))")
        .fetch_one(&mut **tx)
        .await?;
    sqlx::query(
        "INSERT INTO notification_stage(event_id,type,session_id,run_id,agent_id,actor,payload,\
         created_at) VALUES(?,?,?,NULL,?,?,?,?)",
    )
    .bind(event_id(change.owner_id, &format!("staff:{nonce}")))
    .bind(if change.joined { JOINED } else { LEFT })
    .bind(change.session_id)
    .bind(change.agent_id)
    .bind(change.user_id)
    .bind(json!({"v": 1}).to_string())
    .bind(i64::try_from(crate::now()).unwrap_or(i64::MAX))
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Move the staged `row` of `owner` into the table, inside the relay's transaction. False when
/// it is another kind of row.
pub(crate) async fn relay(
    conn: &mut SqliteConnection,
    owner: &str,
    event_type: &str,
    row: &sqlx::sqlite::SqliteRow,
) -> Result<bool> {
    let session: String = row.get("session_id");
    let user: String = row.get("actor");
    match event_type {
        JOINED => {
            sqlx::query(
                "INSERT INTO staff_chats(session_id,user_id,agent_id,owner_id,joined_at) \
                 VALUES(?,?,?,?,?) ON CONFLICT(session_id,user_id) DO NOTHING",
            )
            .bind(session)
            .bind(user)
            .bind(row.get::<String, _>("agent_id"))
            .bind(owner)
            .bind(row.get::<i64, _>("created_at"))
            .execute(conn)
            .await?;
        }
        LEFT => {
            sqlx::query("DELETE FROM staff_chats WHERE session_id=? AND user_id=?")
                .bind(session)
                .bind(user)
                .execute(conn)
                .await?;
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// (chat, its owner, its agent) of every chat `user` joined as staff.
pub async fn for_user(pool: &SqlitePool, user: &str) -> Result<Vec<(String, String, String)>> {
    Ok(sqlx::query_as(
        "SELECT session_id,owner_id,agent_id FROM staff_chats WHERE user_id=? ORDER BY session_id",
    )
    .bind(user)
    .fetch_all(pool)
    .await?)
}

/// Deletes a deleted chat's rows.
pub async fn forget_chat(conn: &mut SqliteConnection, session: &str) -> Result<()> {
    sqlx::query("DELETE FROM staff_chats WHERE session_id=?")
        .bind(session)
        .execute(conn)
        .await?;
    Ok(())
}

/// Deletes the rows of every chat of a deleted agent.
pub async fn forget_agent(conn: &mut SqliteConnection, agent: &str) -> Result<()> {
    sqlx::query("DELETE FROM staff_chats WHERE agent_id=?")
        .bind(agent)
        .execute(conn)
        .await?;
    Ok(())
}

/// Deletes a deleted account's rows and those of its chats.
pub async fn forget_person(conn: &mut SqliteConnection, user: &str) -> Result<()> {
    sqlx::query("DELETE FROM staff_chats WHERE user_id=? OR owner_id=?")
        .bind(user)
        .bind(user)
        .execute(conn)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    // The workspace has no clippy.toml with `allow-unwrap-in-tests` yet.
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::{outbox, Plane};

    async fn dbs() -> (tempfile::TempDir, SqlitePool, SqlitePool) {
        let root = tempfile::tempdir().unwrap();
        let open = |name: &str| {
            let file = root.path().join(name);
            async move {
                webagent_storage::pool::open_pool(&file, true, false)
                    .await
                    .unwrap()
            }
        };
        let (app, user) = (open("app.db").await, open("ana.db").await);
        outbox::schema(&app, Plane::Application).await.unwrap();
        outbox::schema(&user, Plane::User).await.unwrap();
        (root, app, user)
    }

    async fn change(user: &SqlitePool, chat: &str, person: &str, joined: bool) {
        let mut tx = user.begin().await.unwrap();
        let change = Change {
            session_id: chat,
            user_id: person,
            agent_id: "helper",
            owner_id: "ana",
            joined,
        };
        stage(&mut tx, &change).await.unwrap();
        tx.commit().await.unwrap();
    }

    async fn chats(app: &SqlitePool, user: &str) -> Vec<String> {
        let rows = for_user(app, user).await.unwrap();
        rows.into_iter().map(|row| row.0).collect()
    }

    #[tokio::test]
    async fn joining_and_going_are_relayed_in_order_and_are_no_events() {
        let (_root, app, user) = dbs().await;
        for (chat, joined) in [("one", true), ("two", true), ("one", false), ("one", true)] {
            change(&user, chat, "sam", joined).await;
        }
        change(&user, "two", "sam", false).await;
        outbox::relay(&app, &user, "ana").await.unwrap();
        assert_eq!(chats(&app, "sam").await, ["one"]);
        assert_eq!(
            for_user(&app, "sam").await.unwrap(),
            [("one".to_owned(), "ana".to_owned(), "helper".to_owned())]
        );
        let events: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM notification_outbox")
            .fetch_one(&app)
            .await
            .unwrap();
        assert_eq!(events, 0);
    }

    #[tokio::test]
    async fn deleting_a_chat_an_agent_or_an_account_removes_its_rows() {
        let (_root, app, user) = dbs().await;
        for (chat, person) in [("one", "sam"), ("two", "sam"), ("two", "eve")] {
            change(&user, chat, person, true).await;
        }
        outbox::relay(&app, &user, "ana").await.unwrap();
        let mut conn = app.acquire().await.unwrap();
        forget_chat(&mut conn, "one").await.unwrap();
        assert_eq!(chats(&app, "sam").await, ["two"]);
        forget_person(&mut conn, "sam").await.unwrap();
        assert!(chats(&app, "sam").await.is_empty());
        assert_eq!(chats(&app, "eve").await, ["two"]);
        forget_agent(&mut conn, "helper").await.unwrap();
        assert!(chats(&app, "eve").await.is_empty());
    }
}
