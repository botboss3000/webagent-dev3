//! The tables over real database files: repeats, one sender one guest, one answer once, the
//! order of parts, a restart in the middle of a send, removal and clean-up.
use super::*;
use serde_json::json;
use webagent_host_core::StoreCore;

struct Fixture {
    _root: tempfile::TempDir,
    store: StoreCore,
}

async fn fixture() -> Fixture {
    let root = tempfile::tempdir().unwrap();
    let store = webagent_host_core::test_support::store_core(root.path(), "admin").await;
    schema(&store.app_pool).await.unwrap();
    // A second start changes nothing.
    schema(&store.app_pool).await.unwrap();
    Fixture { _root: root, store }
}

async fn connect(store: &StoreCore, id: &str, agent: &str, account: &[u8]) -> Result<String, ()> {
    let detail = json!({"name":"Kitchen bot"});
    let new = NewConnection {
        id,
        agent_id: agent,
        app: "telegram",
        account_digest: account,
        hook_digest: &[1; 32],
        detail: &detail,
        now: 100,
    };
    add_connection(store, &new).await.unwrap()
}

#[tokio::test]
async fn one_messaging_account_serves_one_agent() {
    let f = fixture().await;
    assert_eq!(
        connect(&f.store, "c1", "helper", &[9; 32]).await,
        Ok("c1".into())
    );
    assert_eq!(connect(&f.store, "c2", "helper", &[9; 32]).await, Err(()));
    assert_eq!(connect(&f.store, "c3", "other", &[9; 32]).await, Err(()));
    let stored = connection(&f.store, "c1").await.unwrap().unwrap();
    assert_eq!(
        (stored.state.as_str(), stored.detail["name"].as_str()),
        ("working", Some("Kitchen bot"))
    );
    // Removed and added again by the same agent: the same row and its senders come back.
    person(
        &f.store,
        "c1",
        &[5; 32],
        Some(("p1", "guest-1", &json!({}))),
        100,
    )
    .await
    .unwrap();
    assert!(remove_connection(&f.store, "c1", 200).await.unwrap());
    assert!(!remove_connection(&f.store, "c1", 200).await.unwrap());
    assert!(connections_of(&f.store, "helper").await.unwrap().is_empty());
    assert_eq!(
        connect(&f.store, "c4", "helper", &[9; 32]).await,
        Ok("c1".into())
    );
    assert!(person(&f.store, "c1", &[5; 32], None, 300)
        .await
        .unwrap()
        .is_some());
    // Removed, then taken by another agent: the old senders go with the old row.
    assert!(remove_connection(&f.store, "c1", 400).await.unwrap());
    assert_eq!(
        connect(&f.store, "c5", "other", &[9; 32]).await,
        Ok("c5".into())
    );
    assert!(person(&f.store, "c1", &[5; 32], None, 500)
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn a_state_change_needs_the_revision_it_read() {
    let f = fixture().await;
    connect(&f.store, "c1", "helper", &[9; 32]).await.unwrap();
    assert!(set_state(&f.store, "c1", 1, "off", None, 110)
        .await
        .unwrap());
    assert!(!set_state(&f.store, "c1", 1, "working", None, 120)
        .await
        .unwrap());
    assert!(set_state(
        &f.store,
        "c1",
        2,
        "attention",
        Some(&json!({"name":"x"})),
        130
    )
    .await
    .unwrap());
    assert!(set_state(&f.store, "c1", 3, "removed", None, 140)
        .await
        .is_err());
}

#[tokio::test]
async fn a_repeated_delivery_adds_nothing() {
    let f = fixture().await;
    let text = json!({"text":"Hello"});
    assert!(receive(&f.store, "i1", "c1", "900", &text, 100)
        .await
        .unwrap());
    assert!(!receive(&f.store, "i2", "c1", "900", &text, 101)
        .await
        .unwrap());
    // The same id at another bot is another delivery.
    assert!(receive(&f.store, "i3", "c2", "900", &text, 102)
        .await
        .unwrap());
    let rows = live(&f.store, 10).await.unwrap();
    assert_eq!(
        rows.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(),
        ["i1", "i3"]
    );
    assert_eq!(rows[0].detail["text"], "Hello");
}

#[tokio::test]
async fn one_sender_of_one_bot_is_one_guest_and_a_blocked_one_stays_out() {
    let f = fixture().await;
    let first = person(
        &f.store,
        "c1",
        &[5; 32],
        Some(("p1", "guest-1", &json!({"name":"Ana"}))),
        100,
    )
    .await
    .unwrap()
    .unwrap();
    // A second worker with its own new guest finds the first one's row.
    let second = person(
        &f.store,
        "c1",
        &[5; 32],
        Some(("p2", "guest-2", &json!({}))),
        101,
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(
        (first.id.as_str(), second.user_id.as_str()),
        ("p1", "guest-1")
    );
    let other_bot = person(
        &f.store,
        "c2",
        &[5; 32],
        Some(("p3", "guest-3", &json!({}))),
        102,
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(other_bot.user_id, "guest-3");
    assert!(block(&f.store, "c1", "p1", true).await.unwrap());
    assert!(!block(&f.store, "c2", "p1", true).await.unwrap());
    let blocked = person(
        &f.store,
        "c1",
        &[5; 32],
        Some(("p4", "guest-4", &json!({}))),
        103,
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(
        (blocked.state.as_str(), blocked.user_id.as_str()),
        ("blocked", "guest-1")
    );
    assert!(tell_once(&f.store, "p1", 104).await.unwrap());
    assert!(!tell_once(&f.store, "p1", 105).await.unwrap());
}

fn parts(texts: &[&str]) -> Vec<Outbox> {
    texts
        .iter()
        .map(|text| Outbox {
            kind: "answer".into(),
            detail: json!({"chat":"42","text":text}),
        })
        .collect()
}

#[tokio::test]
async fn an_answer_is_written_once_with_the_end_of_its_message() {
    let f = fixture().await;
    receive(&f.store, "i1", "c1", "900", &json!({}), 100)
        .await
        .unwrap();
    assert!(admitted(&f.store, "i1", "p1", "r1", 101).await.unwrap());
    assert!(!admitted(&f.store, "i1", "p1", "r2", 101).await.unwrap());
    assert!(answer(&f.store, "i1", "admitted", &parts(&["a", "b"]), 102)
        .await
        .unwrap());
    // After a restart the worker looks again: nothing doubles.
    assert!(
        !answer(&f.store, "i1", "admitted", &parts(&["a", "b"]), 103)
            .await
            .unwrap()
    );
    assert!(live(&f.store, 10).await.unwrap().is_empty());
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM channel_outbox")
        .fetch_one(&f.store.app_pool)
        .await
        .unwrap();
    assert_eq!(count, 2);
}

#[tokio::test]
async fn parts_go_in_order_and_an_unknown_one_is_never_sent_again() {
    let f = fixture().await;
    receive(&f.store, "i1", "c1", "900", &json!({}), 100)
        .await
        .unwrap();
    answer(&f.store, "i1", "received", &parts(&["one", "two"]), 100)
        .await
        .unwrap();
    let first = take(&f.store, 100).await.unwrap().unwrap();
    assert_eq!(first.detail["text"], "one");
    // Part two waits while part one is being sent.
    assert!(take(&f.store, 100).await.unwrap().is_none());
    // The app stops in the middle of the send.
    assert_eq!(sending_after_restart(&f.store, 101).await.unwrap(), 1);
    settle(&f.store, &first.id, Settled::Sent, 5, 101)
        .await
        .unwrap();
    let second = take(&f.store, 102).await.unwrap().unwrap();
    assert_eq!(second.detail["text"], "two");
    assert!(take(&f.store, 102).await.unwrap().is_none());
    let state: String = sqlx::query_scalar("SELECT state FROM channel_outbox WHERE id=?")
        .bind(&first.id)
        .fetch_one(&f.store.app_pool)
        .await
        .unwrap();
    assert_eq!(state, "unknown");
}

#[tokio::test]
async fn a_part_not_taken_is_tried_again_until_the_tries_are_used() {
    let f = fixture().await;
    connect(&f.store, "c1", "helper", &[9; 32]).await.unwrap();
    receive(&f.store, "i1", "c1", "900", &json!({}), 100)
        .await
        .unwrap();
    answer(&f.store, "i1", "received", &parts(&["x"]), 100)
        .await
        .unwrap();
    let part = take(&f.store, 100).await.unwrap().unwrap();
    settle(&f.store, &part.id, Settled::Again(150), 2, 100)
        .await
        .unwrap();
    assert!(!due(&f.store, 149).await.unwrap());
    assert!(due(&f.store, 150).await.unwrap());
    let again = take(&f.store, 150).await.unwrap().unwrap();
    assert_eq!(again.tries, 2);
    settle(&f.store, &again.id, Settled::Again(200), 2, 150)
        .await
        .unwrap();
    assert!(take(&f.store, 300).await.unwrap().is_none());
}

#[tokio::test]
async fn removing_a_connection_sends_nothing_more() {
    let f = fixture().await;
    connect(&f.store, "c1", "helper", &[9; 32]).await.unwrap();
    receive(&f.store, "i1", "c1", "900", &json!({}), 100)
        .await
        .unwrap();
    receive(&f.store, "i2", "c1", "901", &json!({}), 100)
        .await
        .unwrap();
    answer(&f.store, "i1", "received", &parts(&["x"]), 100)
        .await
        .unwrap();
    remove_connection(&f.store, "c1", 110).await.unwrap();
    assert!(take(&f.store, 200).await.unwrap().is_none());
    assert!(live(&f.store, 10).await.unwrap().is_empty());
}

#[tokio::test]
async fn finished_rows_and_silent_visitors_are_cleaned_up() {
    let f = fixture().await;
    receive(&f.store, "i1", "c1", "900", &json!({}), 0)
        .await
        .unwrap();
    answer(&f.store, "i1", "received", &parts(&["x"]), 0)
        .await
        .unwrap();
    person(
        &f.store,
        "c1",
        &[5; 32],
        Some(("p1", "guest-1", &json!({}))),
        0,
    )
    .await
    .unwrap();
    person(
        &f.store,
        "c1",
        &[6; 32],
        Some(("p2", "guest-2", &json!({}))),
        0,
    )
    .await
    .unwrap();
    block(&f.store, "c1", "p2", true).await.unwrap();
    let day = 86_400;
    assert!(!clean(&f.store.app_pool, 6 * day, 7, 90).await.unwrap());
    let outbox: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM channel_outbox")
        .fetch_one(&f.store.app_pool)
        .await
        .unwrap();
    assert_eq!(outbox, 1);
    clean(&f.store.app_pool, 91 * day, 7, 90).await.unwrap();
    let inbox: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM channel_inbox")
        .fetch_one(&f.store.app_pool)
        .await
        .unwrap();
    // The blocked sender is kept, so a block never ends by time alone.
    let people: Vec<String> = sqlx::query_scalar("SELECT id FROM channel_people")
        .fetch_all(&f.store.app_pool)
        .await
        .unwrap();
    assert_eq!((inbox, people), (0, vec!["p2".to_owned()]));
}

#[tokio::test]
async fn no_text_name_or_address_is_in_a_plain_column() {
    let f = fixture().await;
    let marker = "MARKER-sender-42-text";
    receive(&f.store, "i1", "c1", "900", &json!({"text":marker}), 100)
        .await
        .unwrap();
    person(
        &f.store,
        "c1",
        &[5; 32],
        Some(("p1", "guest-1", &json!({"address":marker}))),
        100,
    )
    .await
    .unwrap();
    answer(&f.store, "i1", "received", &parts(&[marker]), 100)
        .await
        .unwrap();
    for table in ["channel_inbox", "channel_people", "channel_outbox"] {
        let rows: Vec<Vec<u8>> = sqlx::query_scalar(&format!("SELECT value FROM {table}"))
            .fetch_all(&f.store.app_pool)
            .await
            .unwrap();
        assert!(!rows.is_empty());
        for value in rows {
            assert!(!String::from_utf8_lossy(&value).contains(marker), "{table}");
        }
    }
}

#[tokio::test]
async fn an_admitted_message_of_a_removed_connection_is_never_answered() {
    let f = fixture().await;
    connect(&f.store, "c1", "helper", &[9; 32]).await.unwrap();
    receive(&f.store, "i1", "c1", "900", &json!({}), 100)
        .await
        .unwrap();
    admitted(&f.store, "i1", "p1", "r1", 101).await.unwrap();
    remove_connection(&f.store, "c1", 110).await.unwrap();
    // The run ends after the removal.
    assert!(!answer(&f.store, "i1", "admitted", &parts(&["late"]), 120)
        .await
        .unwrap());
    assert!(take(&f.store, 200).await.unwrap().is_none());
}

#[tokio::test]
async fn a_part_being_sent_while_its_connection_is_removed_ends_failed() {
    let f = fixture().await;
    connect(&f.store, "c1", "helper", &[9; 32]).await.unwrap();
    receive(&f.store, "i1", "c1", "900", &json!({}), 100)
        .await
        .unwrap();
    answer(&f.store, "i1", "received", &parts(&["x"]), 100)
        .await
        .unwrap();
    let part = take(&f.store, 100).await.unwrap().unwrap();
    remove_connection(&f.store, "c1", 105).await.unwrap();
    settle(&f.store, &part.id, Settled::Again(110), 5, 106)
        .await
        .unwrap();
    assert!(take(&f.store, 200).await.unwrap().is_none());
    let state: String = sqlx::query_scalar("SELECT state FROM channel_outbox WHERE id=?")
        .bind(&part.id)
        .fetch_one(&f.store.app_pool)
        .await
        .unwrap();
    assert_eq!(state, "failed");
}
