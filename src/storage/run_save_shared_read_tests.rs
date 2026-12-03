//! Run save on long chats, A6 (`work/unified-plan/run-save-long-history/design.md` section 5):
//! a look-only read of a counted document shares this process's kept copy instead of copying
//! it, and answers exactly what `get` answers, including after another process's write.
use super::*;
use webagent_engine::runtime::ports::ScopedStorage;

/// A6: the shared read of a kept run is the very kept copy (no copy made) and equals `get`;
/// after another process saves the run, the shared read returns that newer run; a missing run
/// reads as `None`.
#[tokio::test]
async fn a_shared_read_is_the_kept_copy_and_follows_other_writes() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(root.path()).await.unwrap();
    let other = Store::open(root.path()).await.unwrap();
    store
        .put(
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
    let first = ScopedStorage::get_shared(&store, "run:r")
        .await
        .unwrap()
        .unwrap();
    let second = ScopedStorage::get_shared(&store, "run:r")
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
    let after = ScopedStorage::get_shared(&store, "run:r")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(after["phase"], "written elsewhere");
    assert_eq!(*after, store.get("run:r").await.unwrap().unwrap());

    assert!(ScopedStorage::get_shared(&store, "run:missing")
        .await
        .unwrap()
        .is_none());
}
