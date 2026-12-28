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

async fn put_run(store: &StoreCore, run: &Value) {
    let key = format!("run:{}", run["id"].as_str().unwrap());
    let mut tx = store.pool.begin().await.unwrap();
    store.write_document(&mut tx, &key, run).await.unwrap();
    tx.commit().await.unwrap();
}

/// Run `id`, stored as finished, whose call `ask` opened a request in way `way`.
async fn asking(store: &StoreCore, id: &str, way: &str) {
    let mut run = run("completed", call("ask"));
    run["id"] = json!(id);
    run["pending"]["id"] = json!("p");
    run["pending"]["name"] = json!("request_credential");
    run["outside"]["way"] = json!(way);
    put_run(store, &run).await;
}

fn panel(run: &str) -> Value {
    json!({"destination":"credential","credential_name":"example","run_id":run,
        "request_id":digest(&json!(["s",run,"p"]))})
}

fn request_id(run: &str) -> String {
    panel(run)["request_id"].as_str().unwrap().to_owned()
}

async fn view(store: &StoreCore, run: &str) -> TaskView {
    task_view(store, run).await.unwrap().unwrap()
}

async fn answer(store: &StoreCore, run: &str) {
    let outcome = crate::Outcome::Answered("Stored.".into());
    assert!(crate::close_panel(store, "s", &request_id(run), &outcome)
        .await
        .unwrap());
}

async fn notices(store: &StoreCore) -> Vec<Value> {
    store
        .list(webagent_chat::messaging::NOTICE_PREFIX)
        .await
        .unwrap()
}

async fn resumed(store: &StoreCore, row: &str, run: &str) {
    let mut tx = store.pool.begin().await.unwrap();
    resumed_in(&mut tx, row, run).await.unwrap();
    tx.commit().await.unwrap();
}

#[tokio::test]
async fn an_answered_panel_is_followed_to_the_run_that_received_it() {
    let root = tempfile::tempdir().unwrap();
    let store = store_core(root.path(), "admin").await;
    asking(&store, "first", "a2a").await;
    for _ in 0..2 {
        crate::open_panel(&store, "s", &panel("first"))
            .await
            .unwrap();
    }
    assert_eq!(
        rows(&store).await,
        [("ask".to_owned(), "waiting".to_owned())]
    );
    let TaskView::NeedsPerson(waiting) = view(&store, "first").await else {
        panic!("the person is asked first");
    };
    assert_eq!(waiting.need, "Enter the credential example.");
    assert_eq!(waiting.kind, "credential");

    answer(&store, "first").await;
    let sent = notices(&store).await;
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["request_row"], request_id("first"));
    // The notice has not started a run yet.
    assert_eq!(view(&store, "first").await, TaskView::Working);

    asking(&store, "second", "a2a").await;
    resumed(&store, &request_id("first"), "second").await;
    let TaskView::Finished { run, .. } = view(&store, "first").await else {
        panic!("the second run has ended");
    };
    assert_eq!(run["id"], "second");
    assert!(task_view(&store, "unknown").await.unwrap().is_none());
}

#[tokio::test]
async fn an_answer_the_asking_run_still_read_leaves_its_own_reply_as_the_result() {
    let root = tempfile::tempdir().unwrap();
    let store = store_core(root.path(), "admin").await;
    asking(&store, "first", "mcp_agent").await;
    crate::open_panel(&store, "s", &panel("first"))
        .await
        .unwrap();
    answer(&store, "first").await;
    resumed(&store, &request_id("first"), "first").await;
    let TaskView::Finished { run, .. } = view(&store, "first").await else {
        panic!("the run has ended");
    };
    assert_eq!(run["id"], "first");
}

#[tokio::test]
async fn a_direct_call_reads_the_outcome_from_the_row_and_gets_no_notice() {
    let root = tempfile::tempdir().unwrap();
    let store = store_core(root.path(), "admin").await;
    asking(&store, "first", "mcp_tools").await;
    crate::open_panel(&store, "s", &panel("first"))
        .await
        .unwrap();
    answer(&store, "first").await;
    assert!(notices(&store).await.is_empty());
    let TaskView::Finished { outcome, .. } = view(&store, "first").await else {
        panic!("nothing is left to wait for");
    };
    assert_eq!(outcome.unwrap()["text"], "Stored.");
    // The same call again does not ask again.
    let again = crate::open_panel(&store, "s", &panel("first"))
        .await
        .unwrap();
    assert_eq!(again, crate::Opened::Ended);
}

#[tokio::test]
async fn a_replaced_panel_and_one_nobody_answered_end() {
    let root = tempfile::tempdir().unwrap();
    let store = store_core(root.path(), "admin").await;
    asking(&store, "first", "a2a").await;
    asking(&store, "second", "a2a").await;
    crate::open_panel(&store, "s", &panel("first"))
        .await
        .unwrap();
    crate::open_panel(&store, "s", &panel("second"))
        .await
        .unwrap();
    let ended = |state: &str| ("ask".to_owned(), state.to_owned());
    assert_eq!(rows(&store).await, [ended("replaced"), ended("waiting")]);
    sqlx::query("UPDATE person_requests SET expires_at=1 WHERE state='waiting'")
        .execute(&store.pool)
        .await
        .unwrap();
    assert!(matches!(
        view(&store, "second").await,
        TaskView::Finished { .. }
    ));
    assert_eq!(rows(&store).await, [ended("replaced"), ended("expired")]);
}

#[tokio::test]
async fn a_form_waits_until_it_is_answered_and_a_team_member_holds_nothing_up() {
    let root = tempfile::tempdir().unwrap();
    let store = store_core(root.path(), "admin").await;
    asking(&store, "first", "a2a").await;
    let mut form = json!({"kind":"component","session_id":"s","id":"f","revision":1,
        "artifact":{"type":"form","authority":"user_reply","lifecycle":{}}});
    let mut tx = store.pool.begin().await.unwrap();
    help_asked_in(&mut tx, &store, "s", "first", "p", "h")
        .await
        .unwrap();
    form_written_in(&mut tx, &store, "first", "p", &form)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert!(answered_form(&form).is_none());
    let TaskView::NeedsPerson(waiting) = view(&store, "first").await else {
        panic!("the form waits");
    };
    assert_eq!(waiting.kind, FORM);

    form["revision"] = json!(2);
    form["artifact"]["lifecycle"] = json!({"user_state":"answered"});
    let row = answered_form(&form).unwrap();
    assert_eq!(row, waiting.id);
    let mut tx = store.pool.begin().await.unwrap();
    assert!(form_answered_in(&mut tx, &store, &row).await.unwrap());
    assert!(!form_answered_in(&mut tx, &store, "other").await.unwrap());
    resumed_in(&mut tx, &row, "first").await.unwrap();
    tx.commit().await.unwrap();
    // The team member has not come yet; the work itself is done.
    assert!(matches!(
        view(&store, "first").await,
        TaskView::Finished { .. }
    ));
}

#[tokio::test]
async fn a_stopped_run_is_told_apart_from_one_that_goes_on_by_itself() {
    let root = tempfile::tempdir().unwrap();
    let store = store_core(root.path(), "admin").await;
    // A run that has not ended is stored only in an active chat.
    let session = json!({"id":"s","status":"active","agent_id":"shared_default"});
    store.put("session:s", &session).await.unwrap();
    for (status, field, stopped) in [
        ("stopped", "none", true),
        ("paused", "none", true),
        ("paused", "limit_wait", false),
        ("paused", "component_pause", false),
        ("queued", "limit_wait", false),
        ("recovery", "none", false),
    ] {
        let mut run = run(status, Value::Null);
        run[field] = json!(1);
        put_run(&store, &run).await;
        let view = view(&store, "r").await;
        assert_eq!(
            matches!(view, TaskView::Stopped { .. }),
            stopped,
            "{status}"
        );
        assert_eq!(view == TaskView::Working, !stopped, "{status}");
    }
    for (since, resumed, stopped) in [
        (now() - BALANCE_WAIT + 60, false, false),
        (now() - BALANCE_WAIT, false, true),
        (now(), true, true),
    ] {
        let mut run = run("paused", Value::Null);
        run["balance_wait"] = json!({"wait":1,"since":since,"resumed":resumed});
        put_run(&store, &run).await;
        let view = view(&store, "r").await;
        assert_eq!(matches!(view, TaskView::Stopped { .. }), stopped, "{since}");
    }
    let (last, view) = followed(&store, "unknown").await.unwrap();
    assert_eq!((last.as_str(), view), ("unknown", None));
}

#[tokio::test]
async fn a_late_answer_starts_nothing_for_cancelled_work() {
    let root = tempfile::tempdir().unwrap();
    let store = store_core(root.path(), "admin").await;
    asking(&store, "r", "a2a").await;
    let opened = crate::open_panel(&store, "s", &panel("r")).await.unwrap();
    assert_eq!(opened, crate::Opened::Opened);
    let id = request_id("r");
    assert_eq!(cancel_waiting(&store, "r").await.unwrap(), [id.clone()]);
    assert!(cancel_waiting(&store, "r").await.unwrap().is_empty());
    let view = task_view(&store, "r").await.unwrap();
    let Some(TaskView::Finished { outcome, .. }) = view else {
        panic!("{view:?}")
    };
    assert_eq!(outcome.unwrap()["cancelled"], true);
    let mut tx = store.pool.begin().await.unwrap();
    assert_eq!(outside_of(&mut tx, &store, &id).await.unwrap(), None);
    assert!(!form_answered_in(&mut tx, &store, &id).await.unwrap());
    let told = end_in(&mut tx, &store, &id, State::Completed, "Saved.");
    assert_eq!(told.await.unwrap(), Told::OnRow);
}

#[tokio::test]
async fn a_request_of_an_ordinary_run_is_not_stored() {
    let root = tempfile::tempdir().unwrap();
    let store = store_core(root.path(), "admin").await;
    let mut own = run("completed", call("ask"));
    own["id"] = json!("own");
    own["outside"] = Value::Null;
    put_run(&store, &own).await;
    crate::open_panel(&store, "s", &panel("own")).await.unwrap();
    assert!(rows(&store).await.is_empty());
    answer(&store, "own").await;
    assert!(notices(&store).await[0]["request_row"].is_null());
}

#[tokio::test]
async fn a_chat_names_the_newest_request_that_still_waits() {
    let root = tempfile::tempdir().unwrap();
    let store = store_core(root.path(), "admin").await;
    let outside = json!({"connection_id":"c","way":"mcp_agent"});
    let mut tx = store.pool.begin().await.unwrap();
    for (id, session_id) in [("old", "s"), ("new", "s"), ("elsewhere", "other")] {
        let request = NewRequest {
            id,
            session_id,
            run_id: id,
            call_id: "a",
            kind: "credential",
            outside: &outside,
            expires_at: None,
            tool: "request_credential",
            need: id,
        };
        assert!(open_in(&mut tx, &store, &request).await.unwrap());
    }
    tx.commit().await.unwrap();
    for id in ["new", "old"] {
        let waiting = waiting_in(&store, "s").await.unwrap().unwrap();
        assert_eq!(waiting.need, id);
        let mut tx = store.pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
        assert!(settle_in(&mut tx, &store, id, State::Completed, &json!({}))
            .await
            .unwrap());
        tx.commit().await.unwrap();
    }
    assert!(waiting_in(&store, "s").await.unwrap().is_none());
}

#[tokio::test]
async fn an_ended_connection_waits_for_nothing_but_a_stop_stays() {
    let root = tempfile::tempdir().unwrap();
    let store = store_core(root.path(), "u").await;
    let mut tx = store.pool.begin().await.unwrap();
    for (id, connection, kind) in [
        ("panel", "c", "credential"),
        ("form", "c", FORM),
        ("other", "d", FORM),
    ] {
        let outside = json!({"connection_id":connection,"way":"a2a"});
        let request = NewRequest {
            id,
            session_id: "s",
            run_id: id,
            call_id: "",
            kind,
            outside: &outside,
            expires_at: None,
            tool: "",
            need: "",
        };
        assert!(open_in(&mut tx, &store, &request).await.unwrap());
    }
    tx.commit().await.unwrap();
    let outside = json!({"connection_id":"c","way":"a2a"});
    let stop = crate::hold::hold(&store, "client", "s", &outside)
        .await
        .unwrap();
    for _ in 0..2 {
        let taken_back = end_for_connection(&store, "c").await.unwrap();
        let of = |id: &str| ("s".to_owned(), id.to_owned());
        assert_eq!(taken_back.len(), 2);
        assert!(taken_back.contains(&of("panel")) && taken_back.contains(&of("form")));
    }
    for (id, state) in [
        ("panel", State::Cancelled),
        ("form", State::Cancelled),
        ("other", State::Waiting),
        (stop.as_str(), State::Waiting),
    ] {
        assert_eq!(look_up(&store, id).await.unwrap().unwrap().state, state);
    }
}
