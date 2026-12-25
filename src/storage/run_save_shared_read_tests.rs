//! Run save on long chats, A6 (`work/unified-plan/run-save-long-history/design.md` section 5):
//! a look-only read of a counted document shares this process's kept copy instead of copying
//! it, and answers exactly what `get` answers, including after another process's write.
use super::*;
use webagent_engine::runtime::ports::{ChatAuthority, ScopedStorage};

/// A6: the shared read of a kept run is the very kept copy (no copy made) and equals `get`;
/// after another process saves the run, the shared read returns that newer run; a missing run
/// reads as `None`.
#[tokio::test]
async fn a_shared_read_is_the_kept_copy_and_follows_other_writes() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(root.path()).await.unwrap();
    let other = Store::open(root.path()).await.unwrap();
    StoreRootExt::put(
        &store,
        "session:s",
        &json!({"id":"s","agent_id":"shared_default",
                "participation":{"active":true,"revision":1,"generation":1}}),
    )
    .await
    .unwrap();
    let mut run = json!({"id":"r","session_id":"s","agent_id":"shared_default","status":"queued",
        "run_revision":0,"lease_epoch":0,"generation":"fixture","participation_generation":1,
        "updated_at":1000,"input":[{"type":"message","role":"user","content":"first"}]});
    store
        .save_run(&mut run, "run_status", &json!({}))
        .await
        .unwrap();
    let shared_before = webagent_storage::cache::kept_counters()["shared"]
        .as_u64()
        .unwrap();
    let first = ScopedStorage::get_shared((&store), "run:r")
        .await
        .unwrap()
        .unwrap();
    let second = ScopedStorage::get_shared((&store), "run:r")
        .await
        .unwrap()
        .unwrap();
    assert!(
        std::sync::Arc::ptr_eq(&first, &second),
        "both answers are the kept copy itself"
    );
    assert_eq!(*first, store.get("run:r").await.unwrap().unwrap());
    // LONG-RUN S1: both answers were counted as shared reads (at least: other tests in this
    // process share kept copies at the same time).
    assert!(
        webagent_storage::cache::kept_counters()["shared"]
            .as_u64()
            .unwrap()
            >= shared_before + 2
    );

    let mut theirs = other.get("run:r").await.unwrap().unwrap();
    theirs["phase"] = json!("written elsewhere");
    other
        .save_run(&mut theirs, "run_status", &json!({}))
        .await
        .unwrap();
    let after = ScopedStorage::get_shared((&store), "run:r")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(after["phase"], "written elsewhere");
    // LONG-RUN S2 review: get_shared keeps its meaning. On this miss (the counter moved) it is
    // the whole run, history included, exactly as a full read.
    assert_eq!(*after, store.get("run:r").await.unwrap().unwrap());
    assert_eq!(after["input"].as_array().unwrap().len(), 1);
    // run_fields on a miss (a store that has kept nothing; `store` now keeps the run it just
    // read whole, and run_fields would share that): every field but the history, marked.
    let cold = Store::open(root.path()).await.unwrap();
    let fields = ScopedStorage::run_fields((&cold), "run:r")
        .await
        .unwrap()
        .unwrap();
    let full = store.get("run:r").await.unwrap().unwrap();
    assert_eq!(fields["_without_history"], true);
    assert!(fields.get("input").is_none());
    assert!(fields.get("_recovery_input").is_none());
    let mut expected = full.clone();
    expected.as_object_mut().unwrap().remove("input");
    expected["_without_history"] = json!(true);
    assert_eq!(*fields, expected);

    assert!(ScopedStorage::get_shared((&store), "run:missing")
        .await
        .unwrap()
        .is_none());
}

/// LONG-RUN S2: a run read without its history can never be saved: not through the run save,
/// not through `Store::put`, not as a modified copy. The stored run and its history stay.
#[tokio::test]
async fn a_run_read_without_its_history_cannot_be_saved() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(root.path()).await.unwrap();
    let other = Store::open(root.path()).await.unwrap();
    StoreRootExt::put(
        &store,
        "session:s",
        &json!({"id":"s","agent_id":"shared_default",
                "participation":{"active":true,"revision":1,"generation":1}}),
    )
    .await
    .unwrap();
    let mut run = json!({"id":"r","session_id":"s","agent_id":"shared_default","status":"queued",
        "run_revision":0,"lease_epoch":0,"generation":"fixture","participation_generation":1,
        "updated_at":1000,"input":[{"type":"message","role":"user","content":"first"},
            {"type":"message","role":"user","content":"second"}]});
    store
        .save_run(&mut run, "run_status", &json!({}))
        .await
        .unwrap();
    // A store that kept nothing reads it without its history.
    let fields = ScopedStorage::run_fields((&other), "run:r")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(fields["_without_history"], true);
    let mut copy = (*fields).clone();
    copy["status"] = json!("running");
    let refused = other.save_run(&mut copy, "run_status", &json!({})).await;
    assert!(refused.is_err(), "the run save refuses it");
    assert!(
        StoreRootExt::put(&other, "run:r", &copy).await.is_err(),
        "Store::put refuses it"
    );
    copy["input"] = json!([]);
    assert!(
        other
            .save_run(&mut copy, "run_status", &json!({}))
            .await
            .is_err(),
        "an emptied input does not hide the marker"
    );
    let stored = Store::open(root.path())
        .await
        .unwrap()
        .get("run:r")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored["input"].as_array().unwrap().len(), 2, "history kept");
    assert_eq!(stored["status"], "queued");
}

/// LONG-RUN S2 review: `get_shared` on a kept-copy miss still returns the run with its
/// history (only `run_fields` leaves it out).
#[tokio::test]
async fn get_shared_on_a_miss_still_returns_the_history() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(root.path()).await.unwrap();
    StoreRootExt::put(
        &store,
        "session:s",
        &json!({"id":"s","agent_id":"shared_default",
                "participation":{"active":true,"revision":1,"generation":1}}),
    )
    .await
    .unwrap();
    let mut run = json!({"id":"r","session_id":"s","agent_id":"shared_default","status":"queued",
        "run_revision":0,"lease_epoch":0,"generation":"fixture","participation_generation":1,
        "updated_at":1000,"input":[{"type":"message","role":"user","content":"one"},
            {"type":"message","role":"user","content":"two"}]});
    store
        .save_run(&mut run, "run_status", &json!({}))
        .await
        .unwrap();
    let cold = Store::open(root.path()).await.unwrap();
    let shared = ScopedStorage::get_shared((&cold), "run:r")
        .await
        .unwrap()
        .unwrap();
    assert!(shared.get("_without_history").is_none());
    assert_eq!(shared["input"].as_array().unwrap().len(), 2);
    assert_eq!(*shared, store.get("run:r").await.unwrap().unwrap());
}

/// #503: asking for a chat's agent shares the kept chat record, however large it is; another
/// process's change of the chat still counts at once.
#[tokio::test]
async fn the_agent_of_a_chat_is_read_without_copying_the_chat() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(root.path()).await.unwrap();
    let other = Store::open(root.path()).await.unwrap();
    let mut session = json!({"id":"s","agent_id":"shared_default","status":"active"});
    StoreRootExt::put(&store, "session:s", &session)
        .await
        .unwrap();
    let agent = || async { crate::shared_chat::EngineChat.agent_id(&store, "s").await };
    assert_eq!(agent().await.unwrap(), "shared_default");
    let shared = || {
        webagent_storage::cache::kept_counters()["shared"]
            .as_u64()
            .unwrap()
    };
    // Many calls: the counter is the process's, and other tests move it a little meanwhile.
    let before = shared();
    for _ in 0..2_000 {
        agent().await.unwrap();
    }
    assert!(shared() >= before + 2_000);
    session["status"] = json!("archived");
    StoreRootExt::put(&other, "session:s", &session)
        .await
        .unwrap();
    assert!(agent()
        .await
        .unwrap_err()
        .downcast_ref::<session::ArchivedSession>()
        .is_some());
    assert_eq!(
        crate::shared_chat::EngineChat
            .agent_id(&store, "missing")
            .await
            .unwrap_err()
            .to_string(),
        "Session not found"
    );
}
