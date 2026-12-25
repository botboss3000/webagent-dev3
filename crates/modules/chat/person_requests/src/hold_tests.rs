// The workspace has no clippy.toml with `allow-unwrap-in-tests` yet.
#![allow(clippy::unwrap_used)]

use super::*;
use webagent_host_core::test_support::store_core;

async fn asks(store: &StoreCore, key: &str) -> Option<String> {
    let mut conn = store.pool.acquire().await.unwrap();
    holding(&mut conn, key).await.unwrap()
}

#[tokio::test]
async fn a_hold_stands_until_it_is_released() {
    let root = tempfile::tempdir().unwrap();
    let store = store_core(root.path(), "u").await;
    let outside = json!({"connection_id":"c","way":"mcp_tools"});
    assert_eq!(asks(&store, "claude").await, None);
    let id = hold(&store, "claude", "s", &outside).await.unwrap();
    assert_eq!(asks(&store, "claude").await, Some(id.clone()));
    assert_eq!(asks(&store, "other").await, None);
    // Stop pressed again, also in another chat, keeps the one request and its link.
    let again = hold(&store, "claude", "s2", &outside).await.unwrap();
    assert_eq!(again, id);
    let standing = standing(&store).await.unwrap();
    assert_eq!(standing.len(), 1);
    assert_eq!(standing[0].session_id, "s");

    for _ in 0..2 {
        release(&store, &id).await.unwrap();
        assert_eq!(asks(&store, "claude").await, None);
    }
    let (ended, stands) = stored(&store, &id).await.unwrap().unwrap();
    assert_eq!((ended.key.as_str(), stands), ("claude", false));
    // The next Stop is a new request.
    let next = hold(&store, "claude", "s", &outside).await.unwrap();
    assert_ne!(next, id);
}

#[tokio::test]
async fn only_a_hold_can_be_looked_up_as_one() {
    let root = tempfile::tempdir().unwrap();
    let store = store_core(root.path(), "u").await;
    let mut tx = store.pool.begin().await.unwrap();
    let form = NewRequest {
        id: "form",
        session_id: "s",
        run_id: "r",
        call_id: "c",
        kind: "form",
        outside: &json!({"connection_id":"c","way":"a2a"}),
        expires_at: None,
        tool: "ask_user_form",
        need: "Fill in the form in the chat.",
    };
    open_in(&mut tx, &store, &form).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(stored(&store, "form").await.unwrap(), None);
    assert_eq!(stored(&store, "none").await.unwrap(), None);
}
