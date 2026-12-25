// The workspace has no clippy.toml with `allow-unwrap-in-tests` yet.
#![allow(clippy::unwrap_used)]

use super::*;
use webagent_host_core::test_support::store_core;

fn call(id: &str) -> Value {
    json!({"id":format!("approval-{id}"),"call_id":id,"name":"file_write","state":"waiting",
        "decision":null,"waiting_since":1})
}

fn run(status: &str, pending: Value) -> Value {
    json!({"id":"r","session_id":"s","status":status,"pending":pending,"batch":null,
        "outside":{"kind":"ask","connection_id":"c","way":"a2a"}})
}

async fn sync(store: &StoreCore, run: &Value) {
    let mut tx = store.pool.begin().await.unwrap();
    sync_run_in(&mut tx, store, run).await.unwrap();
    tx.commit().await.unwrap();
}

/// (call, state) of every row, oldest first.
async fn rows(store: &StoreCore) -> Vec<(String, String)> {
    sqlx::query_as("SELECT call_id,state FROM person_requests ORDER BY rowid")
        .fetch_all(&store.pool)
        .await
        .unwrap()
}

#[test]
fn a_waiting_call_ends_as_the_stored_run_says() {
    let with = |status: &str, field: &str, value: Value| {
        let mut run = run(status, call("a"));
        run["pending"][field] = value;
        approval_outcome(&run, "a")
    };
    let waiting = "waiting_approval";
    assert_eq!(with(waiting, "note", json!(1)), None);
    // Asked again after a mode change: the question still stands.
    assert_eq!(with("queued", "state", json!("requested")), None);
    assert_eq!(
        with("queued", "decision", json!("approve")),
        Some(State::Approved)
    );
    // Approved while everything is shut off: stored as stopped, still approved.
    assert_eq!(
        with("stopped", "decision", json!("approve")),
        Some(State::Approved)
    );
    assert_eq!(
        with("queued", "decision", json!("deny")),
        Some(State::Denied)
    );
    let mut expired = run("queued", call("a"));
    expired["pending"]["decision"] = json!("deny");
    expired["pending"]["expired"] = json!(true);
    assert_eq!(approval_outcome(&expired, "a"), Some(State::Expired));
    // Auto let it run without an answer.
    assert_eq!(
        with("running", "state", json!("executing")),
        Some(State::NotNeeded)
    );
    let mut approved = run("running", call("a"));
    approved["pending"]["state"] = json!("executing");
    approved["pending"]["decision"] = json!("consumed");
    approved["pending"]["human_approved"] = json!(true);
    assert_eq!(approval_outcome(&approved, "a"), Some(State::Approved));
    for ended in ["stopped", "cancelled", "failed", "completed"] {
        assert_eq!(
            with(ended, "note", json!(1)),
            Some(State::Cancelled),
            "{ended}"
        );
    }
    // The run went on to another call.
    assert_eq!(
        approval_outcome(&run("running", call("b")), "a"),
        Some(State::NotNeeded)
    );
}

#[test]
fn a_call_beside_others_ends_by_its_own_record() {
    let mut run = run("waiting_approval", call("b"));
    run["batch"] = json!([
        {"state":"done","pending":{"call_id":"a","human_approved":true}},
        {"state":"waiting","pending":call("b")},
        {"state":"waiting","pending":call("c")},
        {"state":"done","pending":{"call_id":"d"},"result":{"error_kind":"user_denied"}},
        {"state":"done","pending":{"call_id":"e"},"result":{"error_kind":"approval_expired"}}
    ]);
    assert_eq!(approval_outcome(&run, "a"), Some(State::Approved));
    assert_eq!(approval_outcome(&run, "b"), None);
    assert_eq!(approval_outcome(&run, "c"), None);
    assert_eq!(approval_outcome(&run, "d"), Some(State::Denied));
    assert_eq!(approval_outcome(&run, "e"), Some(State::Expired));
    run["pending"]["decision"] = json!("deny");
    run["status"] = json!("queued");
    assert_eq!(approval_outcome(&run, "b"), Some(State::Denied));
    assert_eq!(approval_outcome(&run, "c"), None);
}

#[tokio::test]
async fn an_ordinary_run_writes_nothing() {
    let root = tempfile::tempdir().unwrap();
    let store = store_core(root.path(), "admin").await;
    let mut ordinary = run("waiting_approval", call("a"));
    ordinary["outside"] = Value::Null;
    sync(&store, &ordinary).await;
    assert!(rows(&store).await.is_empty());
}

#[tokio::test]
async fn each_question_has_one_row_that_settles_once() {
    let root = tempfile::tempdir().unwrap();
    let store = store_core(root.path(), "admin").await;
    let mut run = run("waiting_approval", call("a"));
    sync(&store, &run).await;
    sync(&store, &run).await;
    let row = |state: &str| ("a".to_owned(), state.to_owned());
    assert_eq!(rows(&store).await, [row("waiting")]);
    // Asked again under a new approval id: the outside agent's id stays valid.
    run["pending"]["id"] = json!("approval-a2");
    sync(&store, &run).await;
    assert_eq!(rows(&store).await, [row("waiting")]);
    run["pending"]["decision"] = json!("approve");
    run["status"] = json!("queued");
    sync(&store, &run).await;
    assert_eq!(rows(&store).await, [row("approved")]);
    // Access changed before the approved call ran, so the person is asked anew.
    run["pending"]["decision"] = Value::Null;
    run["status"] = json!("waiting_approval");
    sync(&store, &run).await;
    assert_eq!(rows(&store).await, [row("approved"), row("waiting")]);
    run["status"] = json!("stopped");
    sync(&store, &run).await;
    assert_eq!(rows(&store).await, [row("approved"), row("cancelled")]);
    let (connection, way, sealed): (String, String, Vec<u8>) =
        sqlx::query_as("SELECT connection_id,way,value FROM person_requests LIMIT 1")
            .fetch_one(&store.pool)
            .await
            .unwrap();
    assert_eq!((connection.as_str(), way.as_str()), ("c", "a2a"));
    let value = store.unseal(&sealed).unwrap();
    assert_eq!(value["tool"], "file_write");
    assert_eq!(value["outcome"]["call"], "approved");
}

#[tokio::test]
async fn two_waiting_calls_of_three_have_a_row_each() {
    let root = tempfile::tempdir().unwrap();
    let store = store_core(root.path(), "admin").await;
    let mut run = run("waiting_approval", call("b"));
    run["batch"] = json!([{"state":"done","pending":{"call_id":"a"}},
        {"state":"waiting","pending":call("b")},{"state":"waiting","pending":call("c")}]);
    sync(&store, &run).await;
    let row = |call: &str, state: &str| (call.to_owned(), state.to_owned());
    assert_eq!(
        rows(&store).await,
        [row("b", "waiting"), row("c", "waiting")]
    );
    run["pending"]["decision"] = json!("approve");
    run["status"] = json!("queued");
    sync(&store, &run).await;
    assert_eq!(
        rows(&store).await,
        [row("b", "approved"), row("c", "waiting")]
    );
}

#[tokio::test]
async fn of_two_answers_at_once_one_wins() {
    let root = tempfile::tempdir().unwrap();
    let store = store_core(root.path(), "admin").await;
    let outside = json!({"connection_id":"c","way":"mcp_agent"});
    let request = NewRequest {
        id: "q",
        session_id: "s",
        run_id: "r",
        call_id: "a",
        kind: "form",
        outside: &outside,
        expires_at: Some(5),
        tool: "ask_user_form",
        need: "Fill in the form.",
    };
    let mut tx = store.pool.begin().await.unwrap();
    assert!(open_in(&mut tx, &store, &request).await.unwrap());
    assert!(!open_in(&mut tx, &store, &request).await.unwrap());
    tx.commit().await.unwrap();
    let answer = |to: State| {
        let store = &store;
        async move {
            let mut tx = store.pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
            let won = settle_in(&mut tx, store, "q", to, &json!({})).await;
            tx.commit().await.unwrap();
            won.unwrap()
        }
    };
    let (one, two) = tokio::join!(answer(State::Completed), answer(State::Dismissed));
    assert!(one != two, "exactly one answer settles the request");
}

#[tokio::test]
async fn old_settled_rows_are_cleaned_and_waiting_ones_kept() {
    let root = tempfile::tempdir().unwrap();
    let store = store_core(root.path(), "admin").await;
    sync(&store, &run("waiting_approval", call("a"))).await;
    sync(&store, &run("stopped", call("a"))).await;
    let mut other = run("waiting_approval", call("b"));
    other["id"] = json!("r2");
    sync(&store, &other).await;
    sqlx::query("UPDATE person_requests SET created_at=1,settled_at=settled_at/settled_at")
        .execute(&store.pool)
        .await
        .unwrap();
    other["id"] = json!("r3");
    sync(&store, &other).await;
    let row = ("b".to_owned(), "waiting".to_owned());
    assert_eq!(rows(&store).await, [row.clone(), row]);
}
