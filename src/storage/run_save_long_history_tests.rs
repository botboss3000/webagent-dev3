//! Run save on long chats (`work/unified-plan/run-save-long-history/design.md` section 5):
//! the claim keeps the run it wrote (A1), a save keeps what it wrote without copying it and the
//! caller's copy matches it (A2), and a proven save re-hashes only items that differ from the
//! kept copy (A3). "Another process" is a second `Store` over the same files, whose kept
//! copies are its own; a fresh read is a store that has kept nothing.
use crate::EngineAppExt;
use super::*;
use webagent_storage::revisions::document_counter;

/// A store with an administrator, an active session `s` and queued run `r` whose input is
/// `items` history entries (as hydration at claim would leave it).
async fn claim_fixture(items: usize) -> (tempfile::TempDir, Store, Store, Value) {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(root.path()).await.unwrap();
    store
        .create_admin_account("root", "long-hash-placeholder", "generation")
        .await
        .unwrap();
    store
        .put(
            "session:s",
            &json!({"id":"s","agent_id":"shared_default","status":"active"}),
        )
        .await
        .unwrap();
    let input: Vec<Value> = (0..items)
        .map(|i| json!({"type":"message","role":"user","content":format!("item {i:04}")}))
        .collect();
    let run = json!({"id":"r","session_id":"s","status":"queued","generation":"",
        "run_revision":0,"turns":1,"updated_at":1,"input":input});
    store.put("run:r", &run).await.unwrap();
    let other = Store::open(root.path()).await.unwrap();
    (root, store, other, run)
}

/// The copy `store` keeps for `key` at the counter now stored, if any.
async fn kept(store: &Store, key: &str) -> Option<Value> {
    let counter = document_counter(&store.pool, key).await?;
    store
        .context_cache
        .lock()
        .unwrap()
        .counted_records
        .get(&store.context_cache_key(key), counter)
        .map(|value| (*value).clone())
}

/// A fresh decode: a store over the same files that has kept nothing for `key`.
async fn fresh(root: &tempfile::TempDir, key: &str) -> Value {
    Store::open(root.path())
        .await
        .unwrap()
        .get(key)
        .await
        .unwrap()
        .unwrap()
}

/// Counts the statements on `store`'s account database whose text contains `needle`.
async fn counting(store: &Store, needle: &'static str) -> &'static std::sync::atomic::AtomicU64 {
    let counter = webagent_storage::statement_trace::counter();
    webagent_storage::statement_trace::attach_pool_matching(&store.pool, counter, needle)
        .await
        .unwrap();
    counter
}

fn taken(counter: &std::sync::atomic::AtomicU64) -> u64 {
    counter.swap(0, std::sync::atomic::Ordering::Relaxed)
}

/// A1: after a claim, this process keeps the claimed run exactly as a fresh read decodes it,
/// and its next read is answered from that copy without reading any history row. Before A1
/// the claim kept nothing and the first read decoded every row.
#[tokio::test]
async fn a_claim_keeps_the_run_it_wrote() {
    let (root, store, _, mut run) = claim_fixture(40).await;
    assert!(store.claim_run(&mut run, "loop-a", "gen-1").await.unwrap());
    let copy = kept(&store, "run:r").await.expect("claimed run kept");
    assert_eq!(copy, fresh(&root, "run:r").await);
    assert_eq!(copy["status"], "running");
    assert_eq!(copy["generation"], "gen-1");
    assert_eq!(copy["input"].as_array().unwrap().len(), 40);
    assert_eq!(copy, run, "the claimed caller copy is the kept one");
    let rows = counting(&store, "SELECT ordinal,item FROM recovery_input").await;
    taken(rows);
    assert_eq!(store.get("run:r").await.unwrap().unwrap(), copy);
    assert_eq!(taken(rows), 0, "first read after the claim reads no rows");
}

/// A1: another process's write after the claim moves the counter, so this process's next read
/// is the other process's run, not the kept claim.
#[tokio::test]
async fn a_kept_claim_gives_way_to_another_write() {
    let (root, store, other, mut run) = claim_fixture(8).await;
    assert!(store.claim_run(&mut run, "loop-a", "gen-1").await.unwrap());
    let mut theirs = other.get("run:r").await.unwrap().unwrap();
    theirs["phase"] = json!("written elsewhere");
    other
        .save_run(&mut theirs, "run_status", &json!({}))
        .await
        .unwrap();
    assert!(kept(&store, "run:r").await.is_none(), "counter moved");
    let seen = store.get("run:r").await.unwrap().unwrap();
    assert_eq!(seen["phase"], "written elsewhere");
    assert_eq!(seen, fresh(&root, "run:r").await);
}

/// A1: a claimed copy that names another participation generation than the stored run is not
/// written through the run-save path (whose checks covered only the stored run): it goes
/// through `write_document`, which checks the claimed copy itself and refuses it, as before.
#[tokio::test]
async fn a_claimed_copy_with_another_participation_generation_is_still_checked() {
    let (_root, store, _, mut run) = claim_fixture(4).await;
    run["participation_generation"] = json!(7);
    let refused = store.claim_run(&mut run, "loop-a", "gen-1").await;
    assert!(
        refused.is_err(),
        "participation of the claimed copy refused"
    );
    let stored = store.get("run:r").await.unwrap().unwrap();
    assert_eq!(stored["status"], "queued", "nothing written");
}

/// A1, what a reader sees when the claim's write is damaged on disk between the claim and the
/// next fresh read, without the run counter moving (file damage; a write with the counter
/// trigger absent). This process's reads and saves are answered from, and proven by, its kept
/// copy, so it keeps running on the input it claimed and its next save succeeds (as the S2
/// roadmap entry states for saves). A process that has kept nothing (any other loop, the API, a
/// restart) reads the rows, checks them against the sealed manifest and refuses the run with
/// "Recovery input manifest mismatch". Damage that moves the counter is seen by every reader.
#[tokio::test]
async fn damage_after_a_claim_is_refused_at_the_next_fresh_read() {
    let (root, store, _, mut run) = claim_fixture(6).await;
    assert!(store.claim_run(&mut run, "loop-a", "gen-1").await.unwrap());
    let counter = document_counter(&store.pool, "run:r").await.unwrap();
    sqlx::query("UPDATE recovery_input SET item=? WHERE run_id='r' AND ordinal=2")
        .bind(
            store
                .seal(&json!({"type":"message","role":"user","content":"damaged!!"}))
                .unwrap(),
        )
        .execute(&store.pool)
        .await
        .unwrap();
    sqlx::query("UPDATE run_revisions SET record=? WHERE run_id='r'")
        .bind(counter)
        .execute(&store.pool)
        .await
        .unwrap();
    // This process: answered from its kept claim, undamaged.
    let seen = store.get("run:r").await.unwrap().unwrap();
    assert_eq!(seen["input"][2]["content"], "item 0002");
    let mut next = seen.clone();
    next["input"].as_array_mut().unwrap().push(
        json!({"type":"message","role":"assistant","content":[{"type":"output_text","text":"one"}]}),
    );
    store
        .save_run(&mut next, "model_output", &json!({"output":[]}))
        .await
        .unwrap();
    // A fresh reader: refused by the manifest check.
    let error = Store::open(root.path())
        .await
        .unwrap()
        .get("run:r")
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("manifest mismatch"), "{error}");
}

/// A2: after each save kind of a running run, the caller's copy equals what a fresh read
/// decodes and what this process keeps (the kept value is the written one, moved). Also the
/// equality A4 would rely on.
#[tokio::test]
async fn the_callers_copy_after_a_save_equals_the_kept_and_the_fresh_run() {
    let (root, store, _, mut run) = claim_fixture(5).await;
    assert!(store.claim_run(&mut run, "loop-a", "gen-1").await.unwrap());
    for (kind, item) in [
        (
            "model_output",
            json!({"type":"function_call","call_id":"c1","name":"file_read","arguments":"{}"}),
        ),
        (
            "tool_result",
            json!({"type":"function_call_output","call_id":"c1","output":"result"}),
        ),
        (
            "run_status",
            json!({"type":"message","role":"assistant","content":[{"type":"output_text","text":"x"}]}),
        ),
    ] {
        run["input"].as_array_mut().unwrap().push(item);
        let payload = if kind == "model_output" {
            json!({"output":[]})
        } else {
            json!({})
        };
        store.save_run(&mut run, kind, &payload).await.unwrap();
        let copy = kept(&store, "run:r").await.expect("kept");
        assert_eq!(run, copy, "{kind}: caller copy");
        assert_eq!(copy, fresh(&root, "run:r").await, "{kind}: fresh read");
    }
    // A finished run: kept and stored without its input, the caller's copy trimmed the same way.
    run["status"] = json!("failed");
    run["error"] = json!("fixture failure");
    store
        .save_run(&mut run, "run_status", &json!({}))
        .await
        .unwrap();
    let copy = kept(&store, "run:r").await.expect("finished kept");
    assert_eq!(copy["input"], json!([]));
    assert_eq!(run, copy);
    assert_eq!(copy, fresh(&root, "run:r").await);
}

/// A3: an old item changed in place, its ordinal and its serialized length unchanged, is
/// re-hashed, re-sealed and rewritten (exactly one row written), and a fresh read returns the
/// changed item and passes the manifest check. An unchanged save writes no row.
#[tokio::test]
async fn an_old_item_changed_in_place_is_rewritten_and_rehashed() {
    let (root, store, _, mut run) = claim_fixture(12).await;
    assert!(store.claim_run(&mut run, "loop-a", "gen-1").await.unwrap());
    let writes = counting(&store, "INSERT INTO recovery_input").await;
    // An unchanged save (status only): no row written.
    taken(writes);
    store
        .save_run(&mut run, "run_status", &json!({}))
        .await
        .unwrap();
    assert_eq!(taken(writes), 0, "unchanged items: no row written");
    // Item 3 of 12 changed in place: same ordinal, same length ("item 0003" -> "item 9993").
    let before = serde_json::to_vec(&run["input"][3]).unwrap().len();
    run["input"][3]["content"] = json!("item 9993");
    assert_eq!(serde_json::to_vec(&run["input"][3]).unwrap().len(), before);
    store
        .save_run(&mut run, "run_status", &json!({}))
        .await
        .unwrap();
    assert_eq!(taken(writes), 1, "the changed item alone is rewritten");
    let read = fresh(&root, "run:r").await;
    assert_eq!(read["input"][3]["content"], "item 9993");
    assert_eq!(read["input"][2]["content"], "item 0002");
    assert_eq!(read, run);
    // A change in a nested value (one character deep inside an object) is also rewritten.
    run["input"][7] = json!({"type":"message","role":"user","content":[{"type":"input_text","text":"item 0007"}]});
    store
        .save_run(&mut run, "run_status", &json!({}))
        .await
        .unwrap();
    taken(writes);
    run["input"][7]["content"][0]["text"] = json!("item 0008");
    store
        .save_run(&mut run, "run_status", &json!({}))
        .await
        .unwrap();
    assert_eq!(taken(writes), 1, "nested change rewritten");
    assert_eq!(fresh(&root, "run:r").await, run);
}

/// A3 relies on equal `serde_json` values serializing to the same bytes. That holds only while
/// objects are ordered maps (no `preserve_order` feature anywhere in the build): with insertion
/// order kept, two equal objects could serialize differently and the reused hash would not be
/// the item's. This pins the property; if it fails, A3's reuse must go.
#[test]
fn equal_json_objects_serialize_to_the_same_bytes() {
    let one: Value = serde_json::from_str(r#"{"b":1,"a":{"y":2,"x":3}}"#).unwrap();
    let two: Value = serde_json::from_str(r#"{"a":{"x":3,"y":2},"b":1}"#).unwrap();
    assert_eq!(one, two);
    assert_eq!(
        serde_json::to_vec(&one).unwrap(),
        serde_json::to_vec(&two).unwrap()
    );
}

/// A4 (`HeldRun`, `Runtime::run_reusing`): a step's own copy, held from its counted save, is
/// reused only while the run's counter, read afresh, is the one that save read; the reused
/// copy is exactly what a fresh read returns (the result is the same with reuse on or off);
/// another writer's save, or a counter that cannot be read, means a fresh read.
#[tokio::test]
async fn a_held_run_is_reused_only_while_its_counter_is_current() {
    use webagent_engine::runtime::{ports::ScopedStorage, HeldRun};
    let (root, store, other, mut run) = claim_fixture(6).await;
    assert!(store.claim_run(&mut run, "loop-a", "gen-1").await.unwrap());
    run["input"].as_array_mut().unwrap().push(
        json!({"type":"message","role":"assistant","content":[{"type":"output_text","text":"step"}]}),
    );
    let counter = store
        .engine_repository()
        .save_run_counted(&mut run, "run_status", &json!({}))
        .await
        .unwrap();
    assert!(counter.is_some(), "a committed save returns its counter");
    // Counter unchanged: the held copy is reused, and it is what a fresh read decodes.
    let held = HeldRun::after_save(run.clone(), counter).unwrap();
    let reused = held
        .if_current(ScopedStorage::run_counter(crate::store::PortStore::of(&store), "r").await)
        .expect("counter unchanged: reused");
    assert_eq!(reused, fresh(&root, "run:r").await);
    assert_eq!(reused, store.get("run:r").await.unwrap().unwrap());
    // Another writer saves between: the counter moved, so the held copy is not used.
    let held = HeldRun::after_save(run.clone(), counter).unwrap();
    let mut theirs = other.get("run:r").await.unwrap().unwrap();
    theirs["phase"] = json!("written elsewhere");
    other
        .save_run(&mut theirs, "run_status", &json!({}))
        .await
        .unwrap();
    assert!(held
        .if_current(ScopedStorage::run_counter(crate::store::PortStore::of(&store), "r").await)
        .is_none());
    // A counter that cannot be read (here: no such run) is never a match.
    assert_eq!(
        ScopedStorage::run_counter(crate::store::PortStore::of(&store), "missing").await,
        None
    );
    let held = HeldRun::after_save(run.clone(), counter).unwrap();
    assert!(held.if_current(None).is_none());
    // A save that wrote nothing returns no counter, so nothing is held.
    assert!(HeldRun::after_save(run, None).is_none());
}

/// A4 (review 12-02): a counted save hands back a counter only when the caller's copy, as the
/// save leaves it, equals what was stored and the run is not finished. A save that also commits
/// a staged context-assets write (whose staging keys the save strips and whose revision it
/// records) either holds nothing or holds exactly what a fresh read decodes; a finished run's
/// save never holds a copy.
#[tokio::test]
async fn a_counted_save_holds_only_an_exact_unfinished_copy() {
    use webagent_engine::runtime::{ports::ScopedStorage, HeldRun};
    let (root, store, _, mut run) = claim_fixture(4).await;
    assert!(store.claim_run(&mut run, "loop-a", "gen-1").await.unwrap());
    run["_context_assets_write"] = json!({
        "scope": super::context_assets::scope_key("shared_default", "admin"),
        "expected_revision": 0,
        "state": {"revision":1,"selectors":[],"placements":[],"schema_order":[],
            "history_basis":"","receipts":[]}});
    let counter = store
        .engine_repository()
        .save_run_counted(&mut run, "run_status", &json!({}))
        .await
        .unwrap();
    assert!(
        run.get("_context_assets_write").is_none(),
        "staging cleared"
    );
    assert_eq!(run["context_assets_revision"], 1, "revision recorded");
    if let Some(held) = HeldRun::after_save(run.clone(), counter) {
        let reused = held
            .if_current(ScopedStorage::run_counter(crate::store::PortStore::of(&store), "r").await)
            .expect("counter unchanged");
        assert_eq!(reused, fresh(&root, "run:r").await);
    }
    // A finished run: stored and kept without its input, and never held.
    run["status"] = json!("failed");
    run["error"] = json!("fixture failure");
    let counter = store
        .engine_repository()
        .save_run_counted(&mut run, "run_status", &json!({}))
        .await
        .unwrap();
    assert!(counter.is_none(), "a finished run's save holds nothing");
    assert_eq!(run, fresh(&root, "run:r").await);
}

/// LONG-RUN S3 (review): through the engine runtime itself, a copy held from
/// `Runtime::save_counted` is reused by `run_reusing` while nobody else wrote the run; after
/// another writer's save, `run_reusing` returns that writer's run (a fresh read), not the held
/// copy.
#[tokio::test]
async fn a_runtime_counted_save_gives_way_to_another_writers_save() {
    use webagent_engine::runtime::HeldRun;
    let (root, app) = crate::runtime_tests::fixture().await;
    let sid = crate::runtime_tests::conversation(&app).await;
    let rid = crate::runtime_tests::queued(&app, &sid).await;
    let engine = app.engine();
    let mut run = engine.run(&rid).await.unwrap();
    assert!(app
        .store
        .claim_run(&mut run, "s3-loop", "s3-generation")
        .await
        .unwrap());
    run["phase"] = json!("model");
    let counter = engine.save_counted(&mut run).await.unwrap();
    assert!(counter.is_some(), "an unfinished counted save holds");
    // Nobody else wrote: the held copy is returned, equal to a fresh read.
    let reused = engine
        .run_reusing(&rid, HeldRun::after_save(run.clone(), counter))
        .await
        .unwrap();
    assert_eq!(reused, fresh(&root, &format!("run:{rid}")).await);
    // Another writer saves: run_reusing reads afresh and returns that writer's run.
    let other = Store::open(root.path()).await.unwrap();
    let mut theirs = other.get(&format!("run:{rid}")).await.unwrap().unwrap();
    theirs["s3_written_elsewhere"] = json!(true);
    other
        .save_run(&mut theirs, "run_status", &json!({}))
        .await
        .unwrap();
    let read = engine
        .run_reusing(&rid, HeldRun::after_save(run, counter))
        .await
        .unwrap();
    assert_eq!(read["s3_written_elsewhere"], true);
    assert_eq!(read, fresh(&root, &format!("run:{rid}")).await);
}
