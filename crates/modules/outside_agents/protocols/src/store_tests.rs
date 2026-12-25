#![allow(clippy::unwrap_used)]
use super::*;
use webagent_host_core::{test_support::store_core, StoreCore};

async fn tables() -> (tempfile::TempDir, StoreCore) {
    let root = tempfile::tempdir().unwrap();
    let store = store_core(root.path(), "admin").await;
    schema(&store.app_pool).await.unwrap();
    schema(&store.app_pool).await.unwrap();
    (root, store)
}

fn row(id: &str, chat: Option<&str>) -> Row {
    Row {
        id: id.into(),
        chat: chat.map(str::to_owned),
        run: None,
        body_digest: "digest".into(),
        state: State::Submitted,
        reason: None,
        created_at: 1,
        state_at: 1,
    }
}

const LINE: (&str, &str) = ("line", "admin");

#[tokio::test]
async fn a_repeat_key_names_one_ask_of_its_line() {
    let (_root, store) = tables().await;
    let pool = &store.app_pool;
    let key = Some("t:1");
    assert!(insert(pool, LINE, key, &row("a", None)).await.unwrap());
    assert!(!insert(pool, LINE, key, &row("b", None)).await.unwrap());
    let other = ("other", "admin");
    assert!(insert(pool, other, key, &row("c", None)).await.unwrap());
    for id in ["d", "e"] {
        assert!(insert(pool, LINE, None, &row(id, None)).await.unwrap());
    }
    let found = find_repeat(pool, "line", "t:1").await.unwrap();
    assert_eq!(found, Some(row("a", None)));
    forget_repeat(pool, "a").await.unwrap();
    assert!(insert(pool, LINE, key, &row("b", None)).await.unwrap());
}

#[tokio::test]
async fn another_lines_ask_is_unknown() {
    let (_root, store) = tables().await;
    let pool = &store.app_pool;
    insert(pool, LINE, None, &row("a", Some("s")))
        .await
        .unwrap();
    assert!(find(pool, "line", "a").await.unwrap().is_some());
    assert_eq!(find(pool, "other", "a").await.unwrap(), None);
    assert_eq!(live_in(pool, "line", "s").await.unwrap().len(), 1);
    assert!(live_in(pool, "other", "s").await.unwrap().is_empty());
}

#[tokio::test]
async fn a_state_moves_only_from_the_one_that_was_read() {
    let (_root, store) = tables().await;
    let pool = &store.app_pool;
    let read = row("a", Some("s"));
    insert(pool, LINE, None, &read).await.unwrap();
    for state in State::ALL {
        assert_eq!(State::parse(state.as_str()), Some(state));
    }
    let late = set_state(pool, &read, State::Failed, Some("not_started")).await;
    assert!(late.unwrap());
    let again = set_state(pool, &read, State::Working, None).await;
    assert!(!again.unwrap(), "somebody else moved it on");
    // The admission was only slow: it takes the failure back.
    set_run(pool, "a", "r").await.unwrap();
    set_run(pool, "a", "another").await.unwrap();
    let now = find(pool, "line", "a").await.unwrap().unwrap();
    assert_eq!(now.run.as_deref(), Some("r"));
    assert_eq!((now.state, now.reason), (State::Submitted, None));
}

#[tokio::test]
async fn asks_go_with_their_chat() {
    let (_root, store) = tables().await;
    let pool = &store.app_pool;
    sqlx::raw_sql("CREATE TABLE IF NOT EXISTS shared_sessions(session_id TEXT PRIMARY KEY)")
        .execute(pool)
        .await
        .unwrap();
    schema(pool).await.unwrap();
    insert(pool, LINE, None, &row("a", Some("s")))
        .await
        .unwrap();
    sqlx::raw_sql(
        "INSERT INTO shared_sessions(session_id) VALUES('s'); DELETE FROM shared_sessions;",
    )
    .execute(pool)
    .await
    .unwrap();
    assert_eq!(find(pool, "line", "a").await.unwrap(), None);
}

#[tokio::test]
async fn asks_go_with_the_last_connection_of_their_line() {
    let (_root, store) = tables().await;
    let pool = &store.app_pool;
    insert(pool, LINE, None, &row("a", None)).await.unwrap();
    for connection in ["old", "new"] {
        sqlx::query(
            "INSERT INTO outside_connections(id,line_id,user_id,agent_id,way,created_at,\
             expires_at,client_key,value) VALUES(?,'line','admin','x','a2a',1,2,x'00',x'')",
        )
        .bind(connection)
        .execute(pool)
        .await
        .unwrap();
    }
    for (connection, left) in [("old", true), ("new", false)] {
        sqlx::query("DELETE FROM outside_connections WHERE id=?")
            .bind(connection)
            .execute(pool)
            .await
            .unwrap();
        assert_eq!(find(pool, "line", "a").await.unwrap().is_some(), left);
    }
}
