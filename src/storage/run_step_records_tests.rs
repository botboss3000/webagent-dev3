//! Run step records S1 (`work/unified-plan/run-step-records-design.md` section 6): a run save
//! keeps what it wrote (T3), writes an equal session projection no more (T4), checks the
//! session once (T5) and reads the stored metadata once (T6); a store already scoped to an
//! agent is reused (T1); a whole document is read with one statement (T2). Each test has the
//! refused or changed side next to the allowed side, and "another process" is a second
//! `Store` over the same files, whose kept copies are its own.
use super::session::SessionLifecycle;
use super::*;
use crate::agent_storage::AgentStorageStoreExt;
use crate::store::session::ChatSessionStoreExt;
use webagent_storage::revisions::document_counter;

async fn fixture() -> (tempfile::TempDir, Store, Store) {
    let root = tempfile::tempdir().unwrap();
    let loop_store = Store::open(root.path()).await.unwrap();
    let api_store = Store::open(root.path()).await.unwrap();
    loop_store
        .put(
            "session:s",
            &json!({"id":"s","agent_id":"shared_default",
                "participation":{"active":true,"revision":1,"generation":1}}),
        )
        .await
        .unwrap();
    (root, loop_store, api_store)
}

fn queued_run(id: &str) -> Value {
    json!({"id":id,"session_id":"s","agent_id":"shared_default","status":"queued",
        "run_revision":0,"lease_epoch":0,"generation":"fixture","participation_generation":1,
        "updated_at":1000,
        "input":[{"type":"message","role":"user","content":"first"}]})
}

/// The copy this store keeps for `key` at the counter now stored, if any.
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

/// T3: after each save kind the kept run is exactly what a fresh read decodes, and the next
/// read answers from it. A finished run is kept without its input, as it is stored.
#[tokio::test]
async fn a_saved_run_is_kept_as_a_fresh_read_decodes_it() {
    let (root, store, _) = fixture().await;
    let mut run = queued_run("r");
    store
        .save_run(&mut run, "run_status", &json!({}))
        .await
        .unwrap();
    let after_status = kept(&store, "run:r").await.expect("status save kept");
    assert_eq!(after_status, fresh(&root, "run:r").await);
    assert_eq!(store.get("run:r").await.unwrap().unwrap(), after_status);

    run["status"] = json!("running");
    run["input"]
        .as_array_mut()
        .unwrap()
        .push(json!({"type":"message","role":"assistant","content":[{"type":"output_text","text":"working"}]}));
    store
        .save_run(&mut run, "model_output", &json!({"output":[]}))
        .await
        .unwrap();
    let after_model = kept(&store, "run:r").await.expect("model save kept");
    assert_eq!(after_model, fresh(&root, "run:r").await);
    assert_eq!(after_model["input"].as_array().unwrap().len(), 2);

    run["input"].as_array_mut().unwrap().extend([
        json!({"type":"function_call","call_id":"c1","name":"file_read","arguments":"{}"}),
        json!({"type":"function_call_output","call_id":"c1","output":"result"}),
    ]);
    store
        .save_run(&mut run, "tool_result", &json!({}))
        .await
        .unwrap();
    let after_tool = kept(&store, "run:r").await.expect("tool save kept");
    assert_eq!(after_tool, fresh(&root, "run:r").await);
    assert_eq!(after_tool["input"].as_array().unwrap().len(), 4);

    run["status"] = json!("failed");
    run["error"] = json!("fixture failure");
    store
        .save_run(&mut run, "run_status", &json!({}))
        .await
        .unwrap();
    let finished = kept(&store, "run:r").await.expect("terminal save kept");
    assert_eq!(finished, fresh(&root, "run:r").await);
    assert_eq!(finished["input"], json!([]));
    assert_eq!(finished["status"], "failed");
}

/// T3: another process's save between ours and our next read is seen (the counter moved),
/// and a save whose transaction fails after the run write keeps nothing.
#[tokio::test]
async fn a_kept_run_gives_way_to_another_write_and_a_failed_save_keeps_nothing() {
    let (root, store, api_store) = fixture().await;
    let mut run = queued_run("r");
    store
        .save_run(&mut run, "run_status", &json!({}))
        .await
        .unwrap();
    assert!(kept(&store, "run:r").await.is_some());
    // The other process saves its own read of the run.
    let mut theirs = api_store.get("run:r").await.unwrap().unwrap();
    theirs["status"] = json!("running");
    theirs["phase"] = json!("written elsewhere");
    api_store
        .save_run(&mut theirs, "run_status", &json!({}))
        .await
        .unwrap();
    assert!(kept(&store, "run:r").await.is_none(), "counter moved");
    let seen = store.get("run:r").await.unwrap().unwrap();
    assert_eq!(seen["phase"], "written elsewhere");
    assert_eq!(seen, fresh(&root, "run:r").await);

    // Refused inside the transaction after the run write (an empty terminal reply).
    let mut ours = seen.clone();
    ours["status"] = json!("completed");
    ours["phase"] = json!("never committed");
    let refused = store
        .save_run(
            &mut ours,
            "model_output",
            &json!({"output":[],"terminal_text":""}),
        )
        .await;
    assert!(refused.is_err());
    let after = store.get("run:r").await.unwrap().unwrap();
    assert_eq!(after["phase"], "written elsewhere");
    assert_eq!(after, fresh(&root, "run:r").await);
}

/// T3: a run over the kept record limit (1 MB) is not kept and still reads correctly.
#[tokio::test]
async fn a_run_over_the_kept_limit_is_read_from_the_database() {
    let (root, store, _) = fixture().await;
    let mut run = queued_run("big");
    run["input"]
        .as_array_mut()
        .unwrap()
        .push(json!({"type":"message","role":"user","content":"x".repeat(1_100_000)}));
    store
        .save_run(&mut run, "run_status", &json!({}))
        .await
        .unwrap();
    assert!(kept(&store, "run:big").await.is_none());
    let read = store.get("run:big").await.unwrap().unwrap();
    assert_eq!(read, fresh(&root, "run:big").await);
    assert_eq!(
        read["input"][1]["content"].as_str().unwrap().len(),
        1_100_000
    );
}

/// The tool-result list session `s` keeps, from its record of its own.
async fn list_of(store: &Store) -> Value {
    use webagent_engine::context::projection::{has_record, kept, record_key, FIELD};
    let session = store.get("session:s").await.unwrap().unwrap();
    assert!(has_record(&session) && session.get(FIELD).is_none());
    let record = store.get(&record_key("s")).await.unwrap();
    kept(&session, record.as_ref()).cloned().unwrap()
}

/// T4: an equal projection is not written again (the session counter stays put), a newer
/// one is written, and an older one is refused, as before.
#[tokio::test]
async fn an_equal_projection_is_not_written_again() {
    let (_root, store, _) = fixture().await;
    let mut run = queued_run("p");
    run["tool_result_projection"] = json!({"revision":1,"assignments":{"c1":"kept"}});
    store
        .save_run(&mut run, "run_status", &json!({}))
        .await
        .unwrap();
    assert_eq!(list_of(&store).await["revision"], 1);
    let first = document_counter(&store.pool, "session:s").await.unwrap();

    store
        .save_run(&mut run, "run_status", &json!({}))
        .await
        .unwrap();
    assert_eq!(
        document_counter(&store.pool, "session:s").await.unwrap(),
        first,
        "equal projection: no session write"
    );

    run["tool_result_projection"] = json!({"revision":2,"assignments":{"c1":"newer"}});
    store
        .save_run(&mut run, "run_status", &json!({}))
        .await
        .unwrap();
    let second = document_counter(&store.pool, "session:s").await.unwrap();
    assert!(second > first, "newer projection written");
    assert_eq!(list_of(&store).await["revision"], 2);

    run["tool_result_projection"] = json!({"revision":1,"assignments":{"c1":"older"}});
    store
        .save_run(&mut run, "run_status", &json!({}))
        .await
        .unwrap();
    assert_eq!(
        document_counter(&store.pool, "session:s").await.unwrap(),
        second
    );
    assert_eq!(list_of(&store).await["assignments"]["c1"], "newer");
}

/// The stored bytes of a document.
async fn stored_bytes(store: &Store, key: &str) -> i64 {
    sqlx::query_scalar("SELECT LENGTH(CAST(value AS BLOB)) FROM docs WHERE key=?")
        .bind(key)
        .fetch_one(&store.pool)
        .await
        .unwrap()
}

/// #503: the session record is the same size for a chat with 2 earlier tool-making runs and one
/// with 30, after the list's first save, after a save that changes nothing and after one more
/// tool output. Only the list's own record grows, and an unchanged list writes neither. A list
/// an earlier release left in the session record moves out with its next change.
#[tokio::test]
async fn a_grown_chat_saves_as_little_in_its_session_record_as_a_new_one() {
    use webagent_engine::context::projection::{record_key, FIELD};
    // Plain sizes: packed ones vary with the content.
    webagent_storage::compression::Compression::force(Default::default());
    let mut sizes = Vec::new();
    for runs in [2, 30] {
        let (_root, store, other) = fixture().await;
        let mut origins = serde_json::Map::new();
        for n in 0..runs * 4 {
            let origin = json!({"run_id":format!("run-{}", n / 4),"tool":"file_read",
                "sha256":"0".repeat(64),"previewed":false});
            origins.insert(format!("call-{n}"), origin);
        }
        let mut list = json!({"revision":5,"origins":origins});
        let mut session = store.get("session:s").await.unwrap().unwrap();
        session[FIELD] = list.clone();
        // Only a save with a newer history revision may set the list from outside a run save.
        session["history_revision"] = json!(1);
        store.put("session:s", &session).await.unwrap();
        let before = stored_bytes(&store, "session:s").await;

        let mut run = queued_run("p");
        for step in ["next output", "nothing", "one more output"] {
            let counter = document_counter(&store.pool, "session:s").await.unwrap();
            let record = store.get(&record_key("s")).await.unwrap();
            if step != "nothing" {
                list["origins"][step] = json!({"run_id":"p"});
            }
            run[FIELD] = list.clone();
            store
                .save_run(&mut run, "run_status", &json!({}))
                .await
                .unwrap();
            // Read by another process.
            assert_eq!(list_of(&other).await, list, "{step}");
            sizes.push(stored_bytes(&store, "session:s").await);
            if step == "nothing" {
                let now = document_counter(&store.pool, "session:s").await.unwrap();
                assert_eq!(now, counter, "no session write");
                assert_eq!(store.get(&record_key("s")).await.unwrap(), record);
            }
        }
        if runs == 30 {
            assert!(before > sizes[0] + 10_000, "{before} bytes before");
            assert!(stored_bytes(&store, &record_key("s")).await > 10_000);
        }
    }
    assert!(sizes.iter().all(|size| *size == sizes[0]), "{sizes:?}");
}

/// #503: a run still going when its chat was deleted for good cannot write the list again.
#[tokio::test]
async fn a_late_save_writes_no_list_for_a_deleted_chat() {
    use webagent_engine::context::projection::{record_key, FIELD};
    let (_root, store, late) = fixture().await;
    let mut run = queued_run("p");
    run[FIELD] = json!({"revision":1,"origins":{}});
    late.save_run(&mut run, "run_status", &json!({}))
        .await
        .unwrap();
    for (key, value) in [
        (
            "session:s".to_owned(),
            Some(json!({"id":"s","status":"deleted",
                "participation":{"active":true,"revision":1,"generation":1}})),
        ),
        (record_key("s"), None),
    ] {
        match value {
            Some(marker) => sqlx::query("UPDATE docs SET value=? WHERE key=?")
                .bind(store.encode_user_record(&marker).unwrap())
                .bind(key),
            None => sqlx::query("DELETE FROM docs WHERE key=?").bind(key),
        }
        .execute(&store.pool)
        .await
        .unwrap();
    }
    run[FIELD] = json!({"revision":2,"origins":{}});
    assert!(late
        .save_run(&mut run, "run_status", &json!({}))
        .await
        .is_err());
    assert!(store.get(&record_key("s")).await.unwrap().is_none());
}

/// T5: with the second session check gone, an archived session and a removed participant
/// are still refused by the save, and an active participating session saves.
#[tokio::test]
async fn the_single_session_check_still_refuses_archived_and_removed() {
    let (_root, store, api_store) = fixture().await;
    let mut run = queued_run("a");
    store
        .save_run(&mut run, "run_status", &json!({}))
        .await
        .unwrap();
    run["status"] = json!("running");
    store
        .save_run(&mut run, "run_status", &json!({}))
        .await
        .unwrap();

    // The other process takes the agent out of the conversation.
    let mut session = api_store.get("session:s").await.unwrap().unwrap();
    session["participation"] = json!({"active":false,"revision":2,"generation":2});
    api_store.put("session:s", &session).await.unwrap();
    let mut removed = run.clone();
    removed["phase"] = json!("after removal");
    let refused = store.save_run(&mut removed, "run_status", &json!({})).await;
    assert!(refused.is_err(), "removed participant refused");

    // Taken back in (a new participation generation), the run that carries it saves.
    session["participation"] = json!({"active":true,"revision":3,"generation":3});
    api_store.put("session:s", &session).await.unwrap();
    run["participation_generation"] = json!(3);
    store
        .save_run(&mut run, "run_status", &json!({}))
        .await
        .unwrap();

    // The other process archives the conversation.
    let revision = api_store.get("session:s").await.unwrap().unwrap()["revision"]
        .as_u64()
        .unwrap_or(0);
    api_store
        .lifecycle_session(
            "s",
            &SessionLifecycle {
                client_request_id: "archive".into(),
                expected_revision: revision,
            },
            false,
        )
        .await
        .unwrap();
    assert_eq!(
        store.get("session:s").await.unwrap().unwrap()["status"],
        "archived"
    );
    let refused = store.save_run(&mut run, "run_status", &json!({})).await;
    assert!(refused.is_err(), "archived session refused");
}

/// T1: a store scoped to an agent is reused for that same agent without a registry query,
/// while the agent stays registered; any other id still queries the registry, and an
/// unregistered agent is refused.
#[tokio::test]
async fn a_store_scoped_to_an_agent_is_reused_only_for_that_agent() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(root.path()).await.unwrap();
    store
        .create_admin_account("owner", "fixture-password-hash", "generation")
        .await
        .unwrap();
    let id = "run_step_t1_agent";
    let pool = crate::agent_storage::open_agent_pool(&store.root, id)
        .await
        .unwrap();
    sqlx::query("INSERT INTO agents(id,name,description,provider,model,status,metadata,revision,created_at,updated_at) VALUES(?,?,'','openai_subscription','','active',?,1,1,1)")
        .bind(id)
        .bind(id)
        .bind(store.seal(&json!({"owner_id":"admin"})).unwrap())
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;
    store.register_agent(id, "admin").await.unwrap();
    let scoped = store.for_agent(id).await.unwrap();
    // Removing the registry row by hand (no pool change) shows which calls query it.
    sqlx::query("DELETE FROM agent_directory WHERE id=?")
        .bind(id)
        .execute(&store.app_pool)
        .await
        .unwrap();
    let again = scoped
        .for_agent(id)
        .await
        .expect("same id: no registry query");
    assert_eq!(again.agent_id, id);
    assert!(
        store.for_agent(id).await.is_err(),
        "other handle queries it"
    );
    assert!(scoped.for_agent("run_step_t1_other").await.is_err());
    // The supported removal closes the pool, so the same id is checked and refused again.
    sqlx::query("INSERT INTO agent_directory(id,owner_id) VALUES(?,'admin')")
        .bind(id)
        .execute(&store.app_pool)
        .await
        .unwrap();
    store.unregister_agent(id).await.unwrap();
    store.remove_agent_files(id).await.unwrap();
    assert!(scoped.for_agent(id).await.is_err(), "deleted agent refused");
}

/// T2: a whole document is read with one plain statement; a document split into input rows
/// under any key is still rebuilt from its rows in one read transaction.
#[tokio::test]
async fn a_whole_document_reads_alone_and_a_split_one_with_its_rows() {
    let (_root, store, _) = fixture().await;
    store
        .put("turn:whole", &json!({"plain":"value"}))
        .await
        .unwrap();
    assert_eq!(
        store.get("turn:whole").await.unwrap(),
        Some(json!({"plain":"value"}))
    );
    assert_eq!(store.get("turn:missing").await.unwrap(), None);
    let mut run = queued_run("split");
    store
        .save_run(&mut run, "run_status", &json!({}))
        .await
        .unwrap();
    // The split metadata copied under a key without a counter still finds its rows.
    sqlx::query(
        "INSERT INTO docs(key,value) SELECT 'turn:split',value FROM docs WHERE key='run:split'",
    )
    .execute(&store.pool)
    .await
    .unwrap();
    let copy = store.get("turn:split").await.unwrap().unwrap();
    assert_eq!(copy["input"], run["input"]);
    assert!(copy.get("_recovery_input").is_none());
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

fn grow(run: &mut Value, text: &str) {
    run["input"].as_array_mut().unwrap().push(
        json!({"type":"message","role":"assistant","content":[{"type":"output_text","text":text}]}),
    );
}

/// Statement reduction S2, N2: a save right after this process's own save (the run counter
/// unchanged) does not read the stored rows again, and stores exactly what a full save stores.
/// Another process's write, a process start or rows changed underneath take the full read,
/// and the manifest check still refuses rows that no longer match.
#[tokio::test]
async fn a_save_reads_the_rows_again_only_when_the_counter_moved() {
    let (root, store, api) = fixture().await;
    let mut run = queued_run("r");
    store
        .save_run(&mut run, "run_status", &json!({}))
        .await
        .unwrap();
    let rows = counting(&store, "FROM recovery_input").await;
    taken(rows);
    run["status"] = json!("running");
    grow(&mut run, "one");
    store
        .save_run(&mut run, "model_output", &json!({"output":[]}))
        .await
        .unwrap();
    assert_eq!(taken(rows), 0, "own save kept: rows not read again");
    assert_eq!(
        kept(&store, "run:r").await.unwrap(),
        fresh(&root, "run:r").await
    );
    // Another process saves the run: the counter moved, the next save reads the rows.
    let mut theirs = api.get("run:r").await.unwrap().unwrap();
    grow(&mut theirs, "two");
    api.save_run(&mut theirs, "model_output", &json!({"output":[]}))
        .await
        .unwrap();
    let mut run = store.get("run:r").await.unwrap().unwrap();
    taken(rows);
    grow(&mut run, "three");
    store
        .save_run(&mut run, "model_output", &json!({"output":[]}))
        .await
        .unwrap();
    assert_eq!(
        fresh(&root, "run:r").await["input"]
            .as_array()
            .unwrap()
            .len(),
        4
    );
    // A process start keeps nothing: its first save of a run it has not read reads the rows.
    // (A read of its own keeps the run it checked against the manifest, which proves the rows
    // the same way.)
    let restarted = Store::open(root.path()).await.unwrap();
    let restarted_rows = counting(&restarted, "SELECT ordinal,item FROM recovery_input").await;
    let mut run = store.get("run:r").await.unwrap().unwrap();
    taken(restarted_rows);
    grow(&mut run, "four");
    restarted
        .save_run(&mut run, "model_output", &json!({"output":[]}))
        .await
        .unwrap();
    assert_eq!(
        taken(restarted_rows),
        1,
        "no kept copy after a start: full read"
    );
    // Rows changed underneath move the counter: the full read runs and the manifest refuses.
    sqlx::query("UPDATE recovery_input SET item=? WHERE run_id='r' AND ordinal=0")
        .bind(
            restarted
                .seal(&json!({"type":"message","role":"user","content":"swapped"}))
                .unwrap(),
        )
        .execute(&restarted.pool)
        .await
        .unwrap();
    grow(&mut run, "five");
    assert!(restarted
        .save_run(&mut run, "model_output", &json!({"output":[]}))
        .await
        .is_err());
}

/// The chat notice rows of run `r`.
async fn notices(store: &Store) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM chat WHERE id='notice:r' AND role='notice'")
        .fetch_one(&store.pool)
        .await
        .unwrap()
}

/// Statement reduction S2, T7: after every save the notice exists exactly when the run shows
/// one (`notice_shown`), and the DELETE of a notice runs only when the stored run could have
/// carried one. A writer without that stored read (`Store::put`) still deletes.
#[tokio::test]
async fn the_notice_follows_the_run_and_is_deleted_only_when_one_can_exist() {
    let (_root, store, _) = fixture().await;
    let deletes = counting(&store, "DELETE FROM chat WHERE id=? AND role='notice'").await;
    let mut run = queued_run("r");
    // (status, error, uncertain, stored run could have had a notice before this save)
    let steps: [(&str, Value, bool, bool); 8] = [
        ("queued", Value::Null, false, true), // no stored run yet: the DELETE runs
        ("running", Value::Null, false, false),
        ("running", Value::Null, false, false),
        ("paused", json!("fixture stop"), false, false),
        ("running", Value::Null, false, true),
        ("stopped", json!(""), false, false),
        ("paused", json!("again"), true, false),
        ("failed", json!("fixture failure"), false, false),
    ];
    for (status, error, uncertain, could) in steps {
        run["status"] = json!(status);
        run["error"] = error;
        run["uncertain"] = json!(uncertain);
        taken(deletes);
        store
            .save_run(&mut run, "run_status", &json!({}))
            .await
            .unwrap();
        let shown = webagent_engine::repository::notice_shown(&run);
        assert_eq!(notices(&store).await, i64::from(shown), "{status} notice");
        assert_eq!(
            taken(deletes),
            u64::from(!shown && could),
            "{status} delete"
        );
    }
    // A writer without a stored read keeps the DELETE.
    let mut other = queued_run("o");
    other["status"] = json!("running");
    store.put("run:o", &other).await.unwrap();
    assert_eq!(taken(deletes), 1);
}

/// Statement reduction S2, N2: a proven save no longer compares every stored row with the
/// manifest, so damage that does not move the counter (file damage, a write with the counter
/// trigger absent) is not refused at the next save of this process. A read in a fresh process
/// still refuses it: the authoritative read checks every row against the manifest, and a
/// started process has no kept copy to serve instead.
#[tokio::test]
async fn row_damage_that_keeps_the_counter_is_refused_at_the_next_fresh_read() {
    let (root, store, _) = fixture().await;
    let mut run = queued_run("r");
    store
        .save_run(&mut run, "run_status", &json!({}))
        .await
        .unwrap();
    run["status"] = json!("running");
    grow(&mut run, "one");
    store
        .save_run(&mut run, "model_output", &json!({"output":[]}))
        .await
        .unwrap();
    // Damage row 0 and put the counter back, as a write without the trigger would leave it.
    let counter = document_counter(&store.pool, "run:r").await.unwrap();
    sqlx::query("UPDATE recovery_input SET item=? WHERE run_id='r' AND ordinal=0")
        .bind(
            store
                .seal(&json!({"type":"message","role":"user","content":"damaged"}))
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
    assert_eq!(document_counter(&store.pool, "run:r").await, Some(counter));
    // (a) This process's next save is proven and succeeds without reading the rows.
    let rows = counting(&store, "SELECT ordinal,item FROM recovery_input").await;
    taken(rows);
    grow(&mut run, "two");
    store
        .save_run(&mut run, "model_output", &json!({"output":[]}))
        .await
        .unwrap();
    assert_eq!(taken(rows), 0);
    // (b) A started process has no kept copy and its read refuses the damaged row.
    let started = Store::open(root.path()).await.unwrap();
    let error = started.get("run:r").await.unwrap_err().to_string();
    assert!(error.contains("manifest mismatch"), "{error}");
}

/// #519 step 2: the model catalog's way to an agent database, which reuses an open one
/// without asking the application database, refuses a stopped agent too.
#[tokio::test]
async fn the_model_catalog_cannot_reuse_a_stopped_agents_database() {
    use webagent_models::storage::RuntimeStorage;
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).await.unwrap();
    sqlx::query("INSERT INTO agent_directory(id,owner_id) VALUES('agent_x','admin')")
        .execute(&store.app_pool)
        .await
        .unwrap();
    RuntimeStorage::agent_pool(&store, "agent_x").await.unwrap();
    // Set beside this handle, as another process does: its open pool is still registered.
    let root = dir.path();
    webagent_storage::agent_stop::stop(&store.app_pool, root, "agent_x", "fixture")
        .await
        .unwrap();
    assert!(store.agent_states.read().await.contains_key("agent_x"));
    let refused = RuntimeStorage::agent_pool(&store, "agent_x")
        .await
        .unwrap_err();
    assert!(webagent_storage::agent_stop::is_stopped(&refused));
}

/// #519: the ways past the stop mark have one caller each, the full check. A new caller is a
/// way around the safety check.
#[test]
fn only_the_full_check_goes_past_the_stop_mark() {
    fn count(folder: &std::path::Path, call: &str, found: &mut Vec<String>) {
        for entry in std::fs::read_dir(folder).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                if entry.file_name() != "target" {
                    count(&path, call, found);
                }
            } else if path.extension().is_some_and(|kind| kind == "rs") {
                let text = std::fs::read_to_string(&path).unwrap_or_default();
                let text = text.replace("pub(crate) mod tests", "mod tests");
                let code = text.split("#[cfg(test)]\nmod tests").next().unwrap_or("");
                for line in code.lines() {
                    let line = line.trim_start();
                    if line.contains(call) && !line.contains("fn ") && !line.starts_with("//") {
                        found.push(path.file_name().unwrap().to_string_lossy().into_owned());
                    }
                }
            }
        }
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    for (call, only) in [
        (
            concat!("open_stopped_agent", "_for_check("),
            &["agent_plane.rs"][..],
        ),
        // "Check again", and the check at start, which decides before any agent is used.
        (
            concat!(".stopped_agent", "_for_check("),
            &["lib.rs", "start.rs"],
        ),
        (concat!("clear_after", "_check("), &["lib.rs"]),
        // Read-only, and never handed on.
        (concat!("open_to", "_look("), &["agent_plane.rs"]),
        (concat!(".agent_to", "_look_at("), &["look.rs"]),
    ] {
        let mut found = Vec::new();
        for folder in ["src", "crates", "abilities"] {
            count(&root.join(folder), call, &mut found);
        }
        found.sort();
        assert_eq!(found, only, "{call}");
    }
}

/// #519: a stopped agent does not take its owner's model catalog, or their other agents, away.
#[tokio::test]
async fn a_stopped_agent_leaves_its_owners_model_catalog_working() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).await.unwrap();
    sqlx::query("INSERT INTO agent_directory(id,owner_id) VALUES('agent_x','admin')")
        .execute(&store.app_pool)
        .await
        .unwrap();
    store.stop_agent("agent_x", "fixture").await.unwrap();
    store
        .models_repository()
        .model_catalog_of("admin")
        .await
        .unwrap();
    let named = store
        .models_repository()
        .agent_model_catalog("agent_x")
        .await;
    assert!(webagent_storage::agent_stop::is_stopped(
        &named.err().unwrap()
    ));
}
