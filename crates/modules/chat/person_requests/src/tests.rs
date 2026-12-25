// The workspace has no clippy.toml with `allow-unwrap-in-tests` yet.
#![allow(clippy::unwrap_used)]

use super::*;
use webagent_host_core::test_support::store_core;

fn credential(request: &str) -> Value {
    json!({"destination":"credential","request_id":request,"credential_name":"example",
        "run_id":format!("run-{request}"),"actor_id":"admin"})
}

fn page(request: &str) -> Value {
    json!({"destination":"app:files","request_id":request,"expires_at":1})
}

async fn notices(store: &StoreCore) -> Vec<Value> {
    store.list(NOTICE_PREFIX).await.unwrap()
}

async fn state(store: &StoreCore) -> Value {
    store.module_state("core_ui:s").await.unwrap()["state"].clone()
}

#[tokio::test]
async fn an_answer_empties_the_slot_and_tells_the_agent_once() {
    let root = tempfile::tempdir().unwrap();
    let store = store_core(root.path(), "admin").await;
    open_panel(&store, "s", &credential("a")).await.unwrap();
    assert!(notices(&store).await.is_empty(), "asking tells nobody");
    let answer = Outcome::Answered("The person entered it.".into());
    assert!(!close_panel(&store, "s", "other", &answer).await.unwrap());
    assert!(close_panel(&store, "s", "a", &answer).await.unwrap());
    assert!(!close_panel(&store, "s", "a", &answer).await.unwrap());
    assert_eq!(state(&store).await, json!({}));
    let staged = notices(&store).await;
    assert_eq!(staged.len(), 1);
    assert_eq!(staged[0]["source"], SOURCE);
    assert_eq!(staged[0]["status"], "answered");
    assert_eq!(staged[0]["session_id"], "s");
    assert_eq!(staged[0]["asked_by_run"], "run-a");
    assert_eq!(staged[0]["event_key"], "request:a");
    assert_eq!(staged[0]["key"], "background_notice:s:request:a");
    assert_eq!(staged[0]["reply"], "The person entered it.");
    // The same call repeated after its answer opens nothing again.
    let repeated = open_panel(&store, "s", &credential("a")).await.unwrap();
    assert_eq!(repeated, Opened::Ended);
    let mut tx = store.pool.begin().await.unwrap();
    let ended = ended_as(&mut tx, &store, "s", "a").await.unwrap();
    assert_eq!(ended.as_deref(), Some("answered"));
    assert!(ended_as(&mut tx, &store, "s", "b").await.unwrap().is_none());
    drop(tx);
    assert_eq!(state(&store).await, json!({}));
}

#[tokio::test]
async fn closing_says_not_to_ask_again() {
    let root = tempfile::tempdir().unwrap();
    let store = store_core(root.path(), "admin").await;
    open_panel(&store, "s", &credential("a")).await.unwrap();
    assert!(close_panel(&store, "s", "a", &Outcome::Closed)
        .await
        .unwrap());
    let staged = notices(&store).await;
    assert_eq!(staged[0]["status"], "closed");
    let reply = staged[0]["reply"].as_str().unwrap();
    assert!(reply.contains("credential example") && reply.contains("Do not ask again"));
}

#[tokio::test]
async fn a_newer_request_replaces_a_waiting_one_and_says_so() {
    let root = tempfile::tempdir().unwrap();
    let store = store_core(root.path(), "admin").await;
    let site = json!({"destination":"site_allow","request_id":"b","host":"example.com"});
    open_panel(&store, "s", &credential("a")).await.unwrap();
    // The same request again (a retried call) is not a replacement.
    open_panel(&store, "s", &credential("a")).await.unwrap();
    assert!(notices(&store).await.is_empty());
    assert_eq!(
        open_panel(&store, "s", &site).await.unwrap(),
        Opened::Opened
    );
    assert_eq!(state(&store).await["request_id"], "b");
    let staged = notices(&store).await;
    assert_eq!(staged.len(), 1);
    assert_eq!(staged[0]["status"], "replaced");
    assert_eq!(staged[0]["event_key"], "request:a");
}

#[tokio::test]
async fn a_page_request_never_takes_the_place_of_a_waiting_request() {
    let root = tempfile::tempdir().unwrap();
    let store = store_core(root.path(), "admin").await;
    // Page requests replace each other silently, and a waiting request replaces one silently.
    for request in ["p1", "p2"] {
        assert_eq!(
            open_panel(&store, "s", &page(request)).await.unwrap(),
            Opened::Opened
        );
    }
    open_panel(&store, "s", &credential("a")).await.unwrap();
    assert_eq!(
        open_panel(&store, "s", &page("p3")).await.unwrap(),
        Opened::Kept
    );
    assert_eq!(state(&store).await["request_id"], "a");
    assert!(notices(&store).await.is_empty());
}

#[tokio::test]
async fn a_rolled_back_answer_leaves_the_request_open_and_stages_nothing() {
    let root = tempfile::tempdir().unwrap();
    let store = store_core(root.path(), "admin").await;
    open_panel(&store, "s", &credential("a")).await.unwrap();
    let mut tx = store.pool.begin().await.unwrap();
    assert!(close_panel_in(&mut tx, &store, "s", "a", &Outcome::Closed)
        .await
        .unwrap());
    tx.rollback().await.unwrap();
    assert_eq!(state(&store).await["request_id"], "a");
    assert!(notices(&store).await.is_empty());
}
