// The workspace has no clippy.toml with `allow-unwrap-in-tests` yet.
#![allow(clippy::unwrap_used)]

use super::*;
use webagent_host_core::test_support::store_core;

/// Message `id` typed in chat `sid`: its chat row and its place in the line.
async fn typed(store: &StoreCore, sid: &str, id: &str, text: &str) {
    let mut tx = store.pool.begin().await.unwrap();
    sqlx::query(
        "INSERT INTO chat(id,session_id,run_id,role,content,created_at) VALUES(?,?,?,'user',?,1)",
    )
    .bind(format!("user:{id}"))
    .bind(sid)
    .bind(id)
    .bind(store.encode_user_record(&json!(text)).unwrap())
    .execute(&mut *tx)
    .await
    .unwrap();
    typed_in(&mut tx, sid, id).await.unwrap();
    tx.commit().await.unwrap();
}

fn ids(messages: &[Message]) -> Vec<&str> {
    messages.iter().map(|message| message.id.as_str()).collect()
}

#[tokio::test]
async fn a_message_goes_with_one_answer_and_again_with_its_repeat() {
    let root = tempfile::tempdir().unwrap();
    let store = store_core(root.path(), "u").await;
    assert!(take(&store, "s", "a1").await.unwrap().is_empty());
    typed(&store, "s", "one", "use the blue one").await;
    typed(&store, "s", "two", "and hurry").await;
    typed(&store, "other", "three", "elsewhere").await;
    let files = json!([{"id":"f","name":"plan.txt"}]);
    let key = "message_attachments:one";
    store.put(key, &files).await.unwrap();
    let notice = json!({"platform_notice":{"notices":[]}});
    store.put("message_meta:two", &notice).await.unwrap();
    assert_eq!(unread(&store, "s").await.unwrap(), ["one", "two"]);

    let first = take(&store, "s", "a1").await.unwrap();
    assert_eq!(ids(&first), ["one", "two"]);
    assert_eq!(first[0].text, "use the blue one");
    assert_eq!(first[0].files, ["plan.txt"]);
    assert!(first[1].files.is_empty());
    assert!(!first[0].notice && first[1].notice);
    assert!(unread(&store, "s").await.unwrap().is_empty());
    assert!(take(&store, "s", "a2").await.unwrap().is_empty());

    assert_eq!(take(&store, "s", "a1").await.unwrap(), first);
    assert_eq!(unread(&store, "other").await.unwrap(), ["three"]);
}

/// A client may use the same request id for every question, so that all have one name.
#[tokio::test]
async fn a_name_used_again_never_holds_back_a_new_message_or_repeats_an_old_one() {
    let root = tempfile::tempdir().unwrap();
    let store = store_core(root.path(), "u").await;
    typed(&store, "s", "one", "add one").await;
    assert_eq!(ids(&take(&store, "s", "a1").await.unwrap()), ["one"]);
    typed(&store, "s", "two", "add another").await;
    let both = take(&store, "s", "a1").await.unwrap();
    assert_eq!(ids(&both), ["one", "two"]);

    sqlx::query("UPDATE outside_messages SET delivered_at=delivered_at-? WHERE message_id='one'")
        .bind(REPEATED + 1)
        .execute(&store.pool)
        .await
        .unwrap();
    assert_eq!(ids(&take(&store, "s", "a1").await.unwrap()), ["two"]);
    typed(&store, "s", "three", "and stop").await;
    let new = take(&store, "s", "a1").await.unwrap();
    assert_eq!(ids(&new), ["two", "three"]);
    assert!(take(&store, "s", "a2").await.unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn two_answers_at_once_never_carry_the_same_message() {
    let root = tempfile::tempdir().unwrap();
    let store = store_core(root.path(), "u").await;
    for round in 0..10 {
        let id = format!("m{round}");
        typed(&store, "s", &id, "hello").await;
        let (left, right) = (format!("l{round}"), format!("r{round}"));
        let (left, right) = tokio::join!(take(&store, "s", &left), take(&store, "s", &right));
        let (left, right) = (left.unwrap(), right.unwrap());
        assert_eq!(left.len() + right.len(), 1, "round {round}");
    }
}

#[tokio::test]
async fn an_answer_carries_a_bounded_part() {
    let root = tempfile::tempdir().unwrap();
    let store = store_core(root.path(), "u").await;
    for n in 0..25 {
        typed(&store, "many", &format!("m{n:02}"), "short").await;
    }
    assert_eq!(take(&store, "many", "a1").await.unwrap().len(), 20);
    let rest = take(&store, "many", "a2").await.unwrap();
    assert_eq!(ids(&rest), ["m20", "m21", "m22", "m23", "m24"]);

    // Counted in characters, not bytes; a longer one goes whole and alone.
    typed(&store, "long", "l1", &"é".repeat(5_000)).await;
    typed(&store, "long", "l2", &"é".repeat(3_000)).await;
    typed(&store, "long", "l3", "x").await;
    typed(&store, "long", "l4", &"x".repeat(9_000)).await;
    let first = take(&store, "long", "b1").await.unwrap();
    assert_eq!(ids(&first), ["l1", "l2"]);
    assert_eq!(ids(&take(&store, "long", "b2").await.unwrap()), ["l3"]);
    let alone = take(&store, "long", "b3").await.unwrap();
    assert_eq!(alone[0].text.len(), 9_000);
}

#[tokio::test]
async fn a_message_taken_back_is_not_delivered() {
    let root = tempfile::tempdir().unwrap();
    let store = store_core(root.path(), "u").await;
    typed(&store, "s", "gone", "never mind").await;
    sqlx::query("DELETE FROM chat WHERE id='user:gone'")
        .execute(&store.pool)
        .await
        .unwrap();
    assert!(take(&store, "s", "a1").await.unwrap().is_empty());
}

#[test]
fn only_a_chat_whose_agent_uses_the_tools_itself_is_direct() {
    let chat = |way: &str| direct(&json!({"outside_agent":{"way":way}}));
    assert!(chat("mcp_tools"));
    assert!(!chat("a2a") && !chat("mcp_agent"));
    assert!(!direct(&json!({"agent_id":"shared_default"})));
}
