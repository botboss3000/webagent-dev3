// The workspace has no clippy.toml with `allow-unwrap-in-tests` yet.
#![allow(clippy::unwrap_used)]

use super::*;

/// An application database opened as the app opens it, twice, so its tables exist already.
async fn db() -> (tempfile::TempDir, SqlitePool) {
    let root = tempfile::tempdir().unwrap();
    let pool = webagent_storage::pool::open_pool(&root.path().join("app.db"), true, false)
        .await
        .unwrap();
    for _ in 0..2 {
        crate::schema(&pool, crate::Plane::Application)
            .await
            .unwrap();
    }
    (root, pool)
}

/// Alerts `user` of request `request` in `chat` of agent `helper`, owned by `ana`.
async fn alert(pool: &SqlitePool, chat: &str, user: &str, request: &str, at: i64) {
    let mut conn = pool.acquire().await.unwrap();
    put(&mut conn, chat, user, request, "helper", "ana", at)
        .await
        .unwrap();
}

async fn requests_of(pool: &SqlitePool, user: &str) -> Vec<String> {
    let alerts = for_user(pool, user, 100).await.unwrap();
    alerts.into_iter().map(|alert| alert.request_id).collect()
}

#[tokio::test]
async fn the_table_and_its_indexes_are_made() {
    let (_root, pool) = db().await;
    let names: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_master WHERE tbl_name='help_alerts' AND sql IS NOT NULL ORDER BY name",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        names,
        [
            "help_alerts",
            "help_alerts_age",
            "help_alerts_agent",
            "help_alerts_user"
        ]
    );
}

#[tokio::test]
async fn a_newer_request_takes_over_and_a_late_clear_leaves_it() {
    let (_root, pool) = db().await;
    for user in ["sam", "eve"] {
        alert(&pool, "c", user, "one", 10).await;
    }
    let mut conn = pool.acquire().await.unwrap();
    assert!(mark_reminded(&mut conn, "c", "one", 15).await.unwrap());
    alert(&pool, "c", "sam", "one", 10).await;
    assert_eq!(
        for_user(&pool, "sam", 9).await.unwrap()[0].reminded_at,
        Some(15)
    );
    alert(&pool, "c", "sam", "two", 20).await;
    alert(&pool, "c", "sam", "one", 10).await;
    let now = for_user(&pool, "sam", 9).await.unwrap();
    assert_eq!(
        (now[0].request_id.as_str(), now[0].reminded_at),
        ("two", None)
    );
    assert_eq!(clear_request(&mut conn, "c", "one").await.unwrap(), 1);
    assert_eq!(requests_of(&pool, "sam").await, ["two"]);
    assert!(requests_of(&pool, "eve").await.is_empty());
    clear_person(&mut conn, "c", "sam", "one").await.unwrap();
    assert_eq!(requests_of(&pool, "sam").await, ["two"]);
    clear_person(&mut conn, "c", "sam", "two").await.unwrap();
    assert!(requests_of(&pool, "sam").await.is_empty());
}

#[tokio::test]
async fn lists_are_newest_first_and_name_each_chat_of_an_agent_once() {
    let (_root, pool) = db().await;
    for (chat, at) in [("a", 10), ("b", 30), ("c", 20)] {
        alert(&pool, chat, "sam", chat, at).await;
        alert(&pool, chat, "eve", chat, at).await;
    }
    assert_eq!(requests_of(&pool, "sam").await, ["b", "c", "a"]);
    assert_eq!(for_user(&pool, "sam", 2).await.unwrap().len(), 2);
    let waiting = for_agent(&pool, "helper", 10).await.unwrap();
    let chats: Vec<&str> = waiting
        .iter()
        .map(|chat| chat.session_id.as_str())
        .collect();
    assert_eq!(chats, ["b", "c", "a"]);
    assert!(for_agent(&pool, "other", 10).await.unwrap().is_empty());
}

#[tokio::test]
async fn due_chats_come_whole_and_page_on_and_are_reminded_once() {
    let (_root, pool) = db().await;
    for (chat, at) in [("a", 10), ("b", 10), ("c", 50), ("d", 1)] {
        alert(&pool, chat, "sam", chat, at).await;
        alert(&pool, chat, "eve", chat, at).await;
    }
    let page = |after: &'static str, remind_before: Option<i64>| {
        let pool = pool.clone();
        async move {
            let due = due(
                &pool,
                Due {
                    expire_before: 5,
                    remind_before,
                    after_session: after,
                    chats: 2,
                },
            )
            .await
            .unwrap();
            due.into_iter()
                .map(|alert| format!("{}/{}", alert.session_id, alert.user_id))
                .collect::<Vec<_>>()
        }
    };
    assert_eq!(
        page("", Some(20)).await,
        ["a/eve", "a/sam", "b/eve", "b/sam"]
    );
    assert_eq!(page("b", Some(20)).await, ["d/eve", "d/sam"]);
    assert_eq!(page("", None).await, ["d/eve", "d/sam"]);
    let mut conn = pool.acquire().await.unwrap();
    assert!(mark_reminded(&mut conn, "a", "a", 21).await.unwrap());
    assert!(!mark_reminded(&mut conn, "a", "a", 22).await.unwrap());
    assert!(!mark_reminded(&mut conn, "b", "gone", 22).await.unwrap());
    assert_eq!(
        page("", Some(20)).await,
        ["b/eve", "b/sam", "d/eve", "d/sam"]
    );
}

#[tokio::test]
async fn deleting_a_chat_an_agent_or_an_account_leaves_no_alert() {
    let (_root, pool) = db().await;
    let mut conn = pool.acquire().await.unwrap();
    for (chat, user, agent, owner) in [
        ("chat", "sam", "one", "ana"),
        ("of-agent", "sam", "two", "ana"),
        ("to-person", "bob", "one", "ana"),
        ("of-person", "sam", "one", "bob"),
        ("kept", "sam", "one", "ana"),
    ] {
        put(&mut conn, chat, user, "r", agent, owner, 1)
            .await
            .unwrap();
    }
    for _ in 0..2 {
        forget_chat(&mut conn, "chat").await.unwrap();
        forget_agent(&mut conn, "two").await.unwrap();
        forget_person(&mut conn, "bob").await.unwrap();
    }
    let left: Vec<String> = sqlx::query_scalar("SELECT session_id FROM help_alerts")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(left, ["kept"]);
}
