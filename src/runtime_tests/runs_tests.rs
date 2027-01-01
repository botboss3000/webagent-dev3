//! Runtime acceptance tests: Run lifecycle: queue, stops, recovery after restart, background work and late tool results.
use super::*;
use crate::store::participation::ParticipationStoreExt;
use crate::store::session::FollowupQueueStoreExt;
use crate::store::StoreRootExt;
use webagent_access_host_storage::AccessPolicyStore;

// A new message replaces paused work and releases its held queue; uncertain work stays.
#[tokio::test]
async fn new_message_supersedes_paused_run_but_not_uncertain_work() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let (_, Json(first)) = send(
        State(app.clone()),
        Path(sid.clone()),
        Json(json!({"client_message_id":"one","text":"hello"})),
    )
    .await
    .unwrap();
    let paused_id = first["run_id"].as_str().unwrap().to_owned();
    let mut paused = app.run(&paused_id).await.unwrap();
    paused["status"] = json!("paused");
    paused["error"] = json!("Context preparation failed at fixture: invalid");
    app.save(&mut paused).await.unwrap();
    app.store
        .followup_hold(&sid, "Existing work must be resolved before queue delivery")
        .await
        .unwrap();
    let (_, Json(second)) = send(
        State(app.clone()),
        Path(sid.clone()),
        Json(json!({"client_message_id":"two","text":"continue"})),
    )
    .await
    .unwrap();
    let paused = app.run(&paused_id).await.unwrap();
    assert_eq!(paused["status"], "cancelled");
    assert_eq!(paused["superseded_by_message"], true);
    assert_eq!(app.store.followup_queue(&sid).await.unwrap()["held"], false);
    let next_id = second["run_id"]
        .as_str()
        .expect("message dispatched, not held");
    let mut uncertain = app.run(next_id).await.unwrap();
    uncertain["status"] = json!("paused");
    uncertain["uncertain"] = json!(true);
    app.save(&mut uncertain).await.unwrap();
    let _ = send(
        State(app.clone()),
        Path(sid.clone()),
        Json(json!({"client_message_id":"three","text":"again"})),
    )
    .await;
    assert_eq!(app.run(next_id).await.unwrap()["status"], "paused");
}

// With no work left, the user's next message is the resume for a held queue.
#[tokio::test]
async fn new_message_resumes_held_queue_after_run_ends() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let (_, Json(first)) = send(
        State(app.clone()),
        Path(sid.clone()),
        Json(json!({"client_message_id":"one","text":"hello"})),
    )
    .await
    .unwrap();
    let mut failed = app.run(first["run_id"].as_str().unwrap()).await.unwrap();
    failed["status"] = json!("failed");
    app.save(&mut failed).await.unwrap();
    app.store
        .followup_hold(
            &sid,
            "Previous run stopped or failed; resume the queue when ready",
        )
        .await
        .unwrap();
    let (_, Json(second)) = send(
        State(app.clone()),
        Path(sid.clone()),
        Json(json!({"client_message_id":"two","text":"carry on"})),
    )
    .await
    .unwrap();
    assert_eq!(app.store.followup_queue(&sid).await.unwrap()["held"], false);
    assert!(second["run_id"].is_string(), "message dispatched, not held");
}

// A bare stop phrase stops in-flight work without recording a message; idle sessions
// receive it as an ordinary message.
#[tokio::test]
async fn typed_stop_phrase_stops_running_work_without_a_message() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let (_, Json(first)) = send(
        State(app.clone()),
        Path(sid.clone()),
        Json(json!({"client_message_id":"one","text":"hello"})),
    )
    .await
    .unwrap();
    let run_id = first["run_id"].as_str().unwrap().to_owned();
    let body = json!({"client_message_id":"two","text":"Please stop."});
    for _ in 0..2 {
        let (_, Json(stopped)) = send(State(app.clone()), Path(sid.clone()), Json(body.clone()))
            .await
            .unwrap();
        assert_eq!(stopped["stopped_run"]["id"], run_id.as_str());
    }
    assert_eq!(app.run(&run_id).await.unwrap()["status"], "cancelled");
    assert_eq!(app.store.chat_snapshot(&sid).await.unwrap().0.len(), 1);
    let (_, Json(sent)) = send(
        State(app.clone()),
        Path(sid.clone()),
        Json(json!({"client_message_id":"three","text":"stop"})),
    )
    .await
    .unwrap();
    assert!(sent["stopped_run"].is_null());
    assert_eq!(app.store.chat_snapshot(&sid).await.unwrap().0.len(), 2);
}

#[tokio::test]
async fn recovery_settles_cut_off_writes_and_requeues_safe_reads() {
    let (root, app) = fixture().await;
    let sid = conversation(&app).await;
    let id = queued(&app, &sid).await;
    running(&app, &id, "first").await;
    let mut run = app.run(&id).await.unwrap();
    run["phase"] = json!("tools");
    run["pending"] = json!({"name":"file_write","state":"executing","call_id":"c1"});
    workflow::record(
        &mut run,
        &workflow::Policy::resolve(None).unwrap(),
        &checkpoint_pre_tool("file_write"),
        workflow::Decision::Pass,
    )
    .unwrap();
    let receipt = run["workflow"]["receipts"]["pre_tool"].clone();
    app.save(&mut run).await.unwrap();
    recover(&app, true).await.unwrap();
    // A cut-off write resumes with a result asking the agent to check it; no review card.
    let run = app.run(&id).await.unwrap();
    assert_eq!(run["status"], "queued");
    assert_eq!(run["uncertain"], false);
    assert!(run.to_string().contains("unexpected stop"));
    assert_eq!(run["workflow"]["receipts"]["pre_tool"], receipt);
    let sid2 = conversation(&app).await;
    let id2 = queued(&app, &sid2).await;
    running(&app, &id2, "second").await;
    let mut read = app.run(&id2).await.unwrap();
    read["pending"] = json!({"name":"file_read","state":"executing"});
    app.save(&mut read).await.unwrap();
    recover(&app, true).await.unwrap();
    let read = app.run(&id2).await.unwrap();
    assert_eq!(read["status"], "queued");
    assert_eq!(read["pending"]["state"], "requested");
    assert_eq!(app.run(&id).await.unwrap()["status"], "queued");
    let reopened = Store::open(root.path()).await.unwrap();
    let durable = reopened.get(&key("run", &id)).await.unwrap().unwrap();
    assert_eq!(durable["workflow"]["receipts"]["pre_tool"], receipt);
}

// A context pause caused only by restart cancellation resumes at startup; a
// genuine context fault, a stale pause and uncertain work stay paused.
/// A loop restart between a reply's publication and its Run status leaves the run pending:
/// start-up records the fallback status once, clearing the chat's pending note, and a second
/// start-up (or a run whose status already arrived) writes nothing.
#[tokio::test]
async fn startup_finishes_a_run_status_cut_off_by_a_restart_once() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let id = queued(&app, &sid).await;
    running(&app, &id, "first").await;
    // Restart after the publication save, before the status task recorded anything.
    let mut run = app.run(&id).await.unwrap();
    run["status"] = json!("completed");
    run["closing_pending"] = json!({"flag": null});
    app.save(&mut run).await.unwrap();
    let wait_for_status = || async {
        for _ in 0..100 {
            let run = app.run(&id).await.unwrap();
            if run["closing"].is_object() {
                return run;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        panic!("status never recorded");
    };
    recover(&app, true).await.unwrap();
    let finished = wait_for_status().await;
    assert_eq!(finished["closing"]["fallback"], true, "{finished}");
    assert_eq!(finished["closing_late"], true);
    assert!(finished["closing_pending"].is_null(), "{finished}");
    // The restart's `closing:` row is stored with the activity rows, not on the run record.
    let closing_rows = || async {
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM interactions WHERE run_id=? AND step LIKE 'closing:status:%'",
        )
        .bind(&id)
        .fetch_one(&app.store.pool)
        .await
        .unwrap()
    };
    assert_eq!(closing_rows().await, 1);
    // Restart after the status was recorded: nothing is written again.
    recover(&app, true).await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert_eq!(app.run(&id).await.unwrap(), finished);
    assert_eq!(closing_rows().await, 1);
    // A status that arrived before the restart is kept as it is.
    let sid2 = conversation(&app).await;
    let id2 = queued(&app, &sid2).await;
    running(&app, &id2, "second").await;
    let mut answered = app.run(&id2).await.unwrap();
    answered["status"] = json!("completed");
    answered["closing"] = json!({"flag":"complete","notification":"All done"});
    app.save(&mut answered).await.unwrap();
    let before = app.run(&id2).await.unwrap();
    recover(&app, true).await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert_eq!(app.run(&id2).await.unwrap(), before);
    // What code settled before publication still counts, though the finished run has no input.
    let sid3 = conversation(&app).await;
    let id3 = queued(&app, &sid3).await;
    running(&app, &id3, "third").await;
    let mut left = app.run(&id3).await.unwrap();
    left["status"] = json!("completed");
    left["closing_pending"] = json!({"flag":"needs_input","app_left":true});
    app.save(&mut left).await.unwrap();
    recover(&app, true).await.unwrap();
    let mut closing = Value::Null;
    for _ in 0..100 {
        closing = app.run(&id3).await.unwrap()["closing"].clone();
        if closing.is_object() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(closing["flag"], "needs_input", "{closing}");
    assert_eq!(closing["suggestions"], json!(["Continue"]), "{closing}");
}

#[tokio::test]
async fn startup_requeues_restart_cancelled_context_pause_only() {
    let (_root, app) = fixture().await;
    let pause = |app: App, error: &'static str, uncertain: bool, age: u64| async move {
        let sid = conversation(&app).await;
        let id = queued(&app, &sid).await;
        let mut run = app.run(&id).await.unwrap();
        run["status"] = json!("paused");
        run["error"] = json!(error);
        run["uncertain"] = json!(uncertain);
        app.save(&mut run).await.unwrap();
        if age > 0 {
            let mut run = app.run(&id).await.unwrap();
            run["updated_at"] = json!(now() - age);
            app.store
                .save_run_override(&mut run, "run_status", &json!({"run_id":id}))
                .await
                .unwrap();
        }
        id
    };
    let cancelled = "Context preparation failed at provider_profile: Engine call cancelled";
    let resumable = pause(app.clone(), cancelled, false, 0).await;
    let fault = pause(
        app.clone(),
        "Context preparation failed at history: invalid",
        false,
        0,
    )
    .await;
    let uncertain = pause(app.clone(), cancelled, true, 0).await;
    let stale = pause(app.clone(), cancelled, false, 2 * 24 * 60 * 60).await;
    recover(&app, true).await.unwrap();
    let run = app.run(&resumable).await.unwrap();
    assert_eq!(run["status"], "queued");
    assert_eq!(run["error"], "Recovered after interruption");
    for id in [fault, uncertain, stale] {
        assert_eq!(app.run(&id).await.unwrap()["status"], "paused");
    }
}

/// Admission-lock R6 at start-up recovery: a paused run requeued at start-up takes its slot
/// back first. If that fails the recovery fails (the loop process starts again and retries) and
/// the run stays paused; the next recovery requeues it with its slot held.
#[tokio::test]
async fn startup_recovery_takes_the_slot_back_before_requeueing() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let id = queued(&app, &sid).await;
    let mut run = app.run(&id).await.unwrap();
    run["status"] = json!("paused");
    run["error"] = json!("Context preparation failed at provider_profile: Engine call cancelled");
    app.save(&mut run).await.unwrap();
    app.store.reconcile_requester_slots().await.unwrap();
    let released = || {
        let (id, app) = (&id, &app);
        async move {
            sqlx::query_scalar::<_, i64>("SELECT released FROM requester_run_slots WHERE run_id=?")
                .bind(&id)
                .fetch_one(&app.store.app_pool)
                .await
                .unwrap()
        }
    };
    assert_eq!(released().await, 2, "set aside while paused");
    crate::store::FAIL_RETAKE.lock().unwrap().insert(id.clone());
    assert!(recover(&app, true).await.is_err());
    assert_eq!(app.run(&id).await.unwrap()["status"], "paused");
    crate::store::FAIL_RETAKE.lock().unwrap().remove(&id);
    recover(&app, true).await.unwrap();
    assert_eq!(app.run(&id).await.unwrap()["status"], "queued");
    assert_eq!(
        released().await,
        0,
        "held again: counted by the next admission"
    );
}

#[tokio::test]
async fn build_waiting_run_survives_restart_while_its_model_is_unauthorized() {
    // A deploy restarts the loop under a run that is only following its build job;
    // reading the receipt needs no model, so recovery keeps following it.
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let id = queued(&app, &sid).await;
    running(&app, &id, "build-generation").await;
    let mut run = app.run(&id).await.unwrap();
    run["phase"] = json!("tools");
    run["selection_plan"] = Value::Null;
    run["pending"] = json!({"name":"v3_build_work","state":"executing",
        "call_id":"unauthorized-build-call","arguments":{"action":"finish",
            "task_id":"build-unauthorized-test","expected_inputs_sha256":"0".repeat(64)}});
    app.save(&mut run).await.unwrap();
    recover(&app, true).await.unwrap();
    let waiting = app.run(&id).await.unwrap();
    assert_eq!(waiting["status"], "waiting_external");
    assert!(waiting["error"].is_null());
}

#[tokio::test]
async fn interrupted_build_finish_waits_for_receipt_without_replaying_write() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let id = queued(&app, &sid).await;
    running(&app, &id, "build-generation").await;
    let mut run = app.run(&id).await.unwrap();
    run["phase"] = json!("tools");
    run["pending"] = json!({"name":"v3_build_work","state":"executing",
        "call_id":"original-build-call","arguments":{"action":"finish",
            "task_id":"build-recovery-test","expected_inputs_sha256":"0".repeat(64)}});
    app.save(&mut run).await.unwrap();
    recover(&app, true).await.unwrap();
    let waiting = app.run(&id).await.unwrap();
    assert_eq!(waiting["status"], "waiting_external");
    assert_eq!(waiting["uncertain"], false);
    assert_eq!(waiting["pending"]["call_id"], "original-build-call");
    assert_eq!(waiting["pending"]["external_job"]["kind"], "v3_build");
    recover(&app, false).await.unwrap();
    let repeated = app.run(&id).await.unwrap();
    assert_eq!(repeated["status"], "waiting_external");
    assert_eq!(repeated["pending"]["call_id"], "original-build-call");
    assert_eq!(repeated["call_index"], waiting["call_index"]);
    let mut stopped = repeated.clone();
    stopped["status"] = json!("stopped");
    app.save_override(&mut stopped).await.unwrap();
    let _ = command(
        State(app.clone()),
        Path((id.clone(), "resume".into())),
        Json(json!({"client_request_id":"resume-build-result"})),
    )
    .await
    .unwrap();
    let resumed = app.run(&id).await.unwrap();
    assert_eq!(resumed["status"], "waiting_external");
    assert_eq!(resumed["pending"]["state"], "executing");
    let result = json!({"status":"success","output":{"task_id":"build-recovery-test",
        "job_id":"existing-job","status":"completed","verified_healthy":true}});
    let mut settled = resumed.clone();
    agent_loop::attach_external_build_result(&mut settled, &result).unwrap();
    assert_eq!(settled["status"], "queued");
    assert!(agent_loop::attach_external_build_result(&mut settled, &result).is_err());
    app.store
        .save_run_override(&mut settled, "tool_result", &result)
        .await
        .unwrap();
    let durable = app.run(&id).await.unwrap();
    assert_eq!(durable["call_index"], json!(1));
    assert_eq!(
        durable["input"].as_array().unwrap().last().unwrap()["call_id"],
        "original-build-call"
    );
    assert_eq!(durable["pending"], Value::Null);
}

#[tokio::test]
async fn startup_resume_setting_stops_safe_runs_and_settled_writes() {
    let (_root, app) = fixture().await;
    crate::services::save_boot_orphan_resume(&app.store, "admin", false, 0)
        .await
        .unwrap();
    let sid = conversation(&app).await;
    let read_id = queued(&app, &sid).await;
    running(&app, &read_id, "read-generation").await;
    let mut read = app.run(&read_id).await.unwrap();
    read["pending"] = json!({"name":"file_read","state":"executing"});
    app.save(&mut read).await.unwrap();
    let sid2 = conversation(&app).await;
    let write_id = queued(&app, &sid2).await;
    running(&app, &write_id, "write-generation").await;
    let mut write = app.run(&write_id).await.unwrap();
    write["pending"] = json!({"name":"file_write","state":"executing","call_id":"c1"});
    app.save(&mut write).await.unwrap();
    recover(&app, true).await.unwrap();
    let stopped = app.run(&read_id).await.unwrap();
    assert_eq!(stopped["status"], "stopped");
    assert_eq!(stopped["pending"]["state"], "requested");
    assert!(stopped["error"].as_str().unwrap().contains("disabled"));
    let settled = app.run(&write_id).await.unwrap();
    assert_eq!(settled["status"], "stopped");
    assert_eq!(settled["uncertain"], false);
    // Non-startup recovery leaves a running run alone while its lease is held by a live loop
    // (another loop process is executing it) and repairs it once the lease expired.
    sqlx::query("INSERT INTO loop_members(idx,n,owner,started_at,updated_at,serving) VALUES(1,2,'fixture-loop',unixepoch(),unixepoch(),1)")
        .execute(&app.store.app_pool)
        .await
        .unwrap();
    let sid3 = conversation(&app).await;
    let lease_id = queued(&app, &sid3).await;
    running(&app, &lease_id, "lease-generation").await;
    recover(&app, false).await.unwrap();
    assert_eq!(app.run(&lease_id).await.unwrap()["status"], "running");
    // Start-up recovery of loop 0 also leaves another live loop's run alone.
    recover(&app, true).await.unwrap();
    assert_eq!(app.run(&lease_id).await.unwrap()["status"], "running");
    sqlx::query("UPDATE run_index SET lease_expires_at=lease_expires_at-120 WHERE id=?")
        .bind(&lease_id)
        .execute(&app.store.pool)
        .await
        .unwrap();
    recover(&app, false).await.unwrap();
    assert_eq!(app.run(&lease_id).await.unwrap()["status"], "queued");
    // A run whose loop is no longer a live member is taken back before its lease lapses.
    let sid4 = conversation(&app).await;
    let orphan_id = queued(&app, &sid4).await;
    running(&app, &orphan_id, "orphan-generation").await;
    sqlx::query("UPDATE loop_members SET updated_at=updated_at-60")
        .execute(&app.store.app_pool)
        .await
        .unwrap();
    recover(&app, false).await.unwrap();
    assert_eq!(app.run(&orphan_id).await.unwrap()["status"], "queued");
    // Corrupt optional configuration must not suppress mandatory classification.
    sqlx::query("UPDATE docs SET value=? WHERE key='service:boot_orphan_resume'")
        .bind(
            app.store
                .seal(&json!({"enabled":"invalid","revision":2}))
                .unwrap(),
        )
        .execute(&app.store.app_pool)
        .await
        .unwrap();
    for (name, expected) in [("file_read", "stopped"), ("file_write", "stopped")] {
        let sid = conversation(&app).await;
        let id = queued(&app, &sid).await;
        running(&app, &id, "corrupt-config-generation").await;
        let mut run = app.run(&id).await.unwrap();
        run["pending"] = json!({"name":name,"state":"executing","call_id":"c1"});
        app.save(&mut run).await.unwrap();
        recover(&app, true).await.unwrap();
        assert_eq!(app.run(&id).await.unwrap()["status"], expected);
    }
}

#[tokio::test]
async fn shutoff_survives_storage_reopen_and_clear_requires_explicit_resume() {
    let (root, app) = fixture().await;
    let sid = conversation(&app).await;
    let id = queued(&app, &sid).await;
    assert_eq!(
        control(
            State(app.clone()),
            Json(json!({"client_request_id":"off","shutoff":true}))
        )
        .await
        .unwrap()
        .0["shutoff"],
        true
    );
    let reopened = Store::open(root.path()).await.unwrap();
    assert_eq!(
        reopened.get("control").await.unwrap().unwrap()["shutoff"],
        true
    );
    assert_eq!(
        reopened.get(&key("run", &id)).await.unwrap().unwrap()["status"],
        "stopped"
    );
    assert_eq!(
        std::fs::read(app.control_dir.join("shutoff")).unwrap(),
        b"1"
    );
    assert_eq!(
        control(
            State(app.clone()),
            Json(json!({"client_request_id":"on","shutoff":false}))
        )
        .await
        .unwrap()
        .0["shutoff"],
        false
    );
    assert_eq!(app.run(&id).await.unwrap()["status"], "stopped");
    assert_eq!(
        command(
            State(app.clone()),
            Path((id.clone(), "resume".into())),
            Json(json!({"client_request_id":"resume"}))
        )
        .await
        .unwrap()
        .0["status"],
        "queued"
    );
    assert_eq!(app.run(&id).await.unwrap()["status"], "queued");
}

#[tokio::test]
async fn stale_generation_cannot_execute_or_commit_failure() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let id = queued(&app, &sid).await;
    running(&app, &id, "current").await;
    execute_run(
        app.clone(),
        id.clone(),
        "stale".into(),
        CancellationToken::new(),
    )
    .await
    .unwrap();
    let run = app.run(&id).await.unwrap();
    assert_eq!(run["generation"], "current");
    assert_eq!(run["status"], "running");
    assert_eq!(run["attempt"], 0);
    assert!(run["error"].is_null());
}

/// "Send now" cancels only the model call: the run continues with the message.
#[tokio::test]
async fn send_now_replaces_the_model_call_and_continues_the_run() {
    use axum::routing::post;
    let (_root, mut app) = fixture().await;
    let requests = Arc::new(Mutex::new(Vec::<Value>::new()));
    let captured = requests.clone();
    let mock = Router::new()
        .route(
            "/responses",
            post(
                |AxumState(requests): AxumState<Arc<Mutex<Vec<Value>>>>,
                 Json(body): Json<Value>| async move {
                    let first = {
                        let mut requests = requests.lock().await;
                        requests.push(body);
                        requests.len() == 1
                    };
                    if first {
                        // Hold the first call open until the forced message replaces it.
                        tokio::time::sleep(Duration::from_secs(600)).await;
                    }
                    let output = json!([{"type":"message","role":"assistant",
                        "content":[{"type":"output_text","text":"Answered the new message."}]}]);
                    let event = json!({"type":"response.completed",
                        "response":{"status":"completed","output":output}});
                    (
                        [("content-type", "text/event-stream")],
                        format!("data: {event}\n\n"),
                    )
                },
            ),
        )
        .with_state(captured);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, mock).await.unwrap();
    });
    app.provider = provider::Provider::for_test(format!("http://{address}/responses"));
    let sid = conversation(&app).await;
    let id = queued(&app, &sid).await;
    running(&app, &id, "send-now").await;
    let cancel = CancellationToken::new();
    let task = tokio::spawn(execute_run(
        app.clone(),
        id.clone(),
        "send-now".into(),
        cancel.clone(),
    ));
    tokio::time::timeout(TEST_TIMEOUT, async {
        while requests.lock().await.is_empty() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("first model call must start");
    let entry = json!({"id":"forced","message_id":"user:forced","session_id":sid,
        "agent_id":"shared_default","revision":0,"choice":"steer","status":"pending",
        "review_status":"acceptable","content":"switch topic","context_content":"switch topic",
        "attachments":[]});
    app.store
        .followup_submit(&sid, entry, vec![], "forced", "digest", &json!({}))
        .await
        .unwrap();
    app.store
        .followup_choice(&sid, Some("forced"), 0, "now", &json!({"choice":"now"}))
        .await
        .unwrap();
    tokio::time::timeout(TEST_TIMEOUT, task)
        .await
        .expect("run must continue after send now")
        .unwrap()
        .unwrap();
    assert!(!cancel.is_cancelled());
    let run = app.run(&id).await.unwrap();
    assert_eq!(run["status"], "completed");
    let requests = requests.lock().await;
    assert_eq!(requests.len(), 2);
    assert!(requests[1]["input"].to_string().contains("switch topic"));
    let q = app.store.followup_queue(&sid).await.unwrap();
    assert_eq!(q["entries"][0]["status"], "delivered");
    assert_eq!(q["entries"][0]["consuming_run_id"], json!(id));
    server.abort();
}

#[tokio::test]
async fn shutoff_cancels_midstream_model_without_waiting_for_eof() {
    use axum::{
        response::{sse::Event, Sse},
        routing::post,
    };
    let (_root, mut app) = fixture().await;
    let started = Arc::new(tokio::sync::Notify::new());
    let signal = started.clone();
    let mock = Router::new().route(
        "/responses",
        post(move || {
            let signal = signal.clone();
            async move {
                signal.notify_one();
                let first = futures_util::stream::once(async {
                    Ok::<Event, Infallible>(
                        Event::default()
                            .data(r#"{"type":"response.output_text.delta","delta":"partial"}"#),
                    )
                });
                Sse::new(first.chain(futures_util::stream::pending()))
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, mock).await.unwrap();
    });
    app.provider = provider::Provider::for_test(format!("http://{address}/responses"));
    let sid = conversation(&app).await;
    let id = queued(&app, &sid).await;
    running(&app, &id, "generation").await;
    let cancel = CancellationToken::new();
    app.active.lock().await.insert(id.clone(), cancel.clone());
    let executing = tokio::spawn(execute_run(
        app.clone(),
        id.clone(),
        "generation".into(),
        cancel,
    ));
    // Catalog assembly is setup; the cancellation deadline below remains two seconds.
    tokio::time::timeout(TEST_TIMEOUT, started.notified())
        .await
        .unwrap();
    assert_eq!(
        control(
            State(app.clone()),
            Json(json!({"client_request_id":"stop","shutoff":true}))
        )
        .await
        .unwrap()
        .0["shutoff"],
        true
    );
    tokio::time::timeout(TEST_TIMEOUT, executing)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(app.run(&id).await.unwrap()["status"], "stopped");
    let (chat, _) = app.store.chat_snapshot(&sid).await.unwrap();
    // The stop leaves a run-status notice, but no published reply.
    let chat: Vec<_> = chat
        .into_iter()
        .filter(|row| row["role"] != "notice")
        .collect();
    assert_eq!(chat.len(), 1);
    assert_eq!(chat[0]["role"], "user");
    server.abort();
}

// Exercise shutdown during a real streaming dispatch, then reopen durable state.
#[tokio::test]
async fn runtime_restart_resumes_model_once_but_preserves_intentional_stops() {
    use axum::response::{sse::Event, Sse};
    for action in ["restart", "disabled", "cancel", "shutoff", "lease_cancel"] {
        let (root, mut app) = fixture().await;
        let started = Arc::new(tokio::sync::Notify::new());
        let signal = started.clone();
        let mock =
            Router::new().route(
                "/responses",
                post(move || {
                    let signal = signal.clone();
                    async move {
                        signal.notify_one();
                        Sse::new(
                            futures_util::stream::once(async {
                                Ok::<Event, Infallible>(Event::default().data(
                                    r#"{"type":"response.output_text.delta","delta":"partial"}"#,
                                ))
                            })
                            .chain(futures_util::stream::pending()),
                        )
                    }
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, mock).await.unwrap();
        });
        app.provider = provider::Provider::for_test(format!("http://{address}/responses"));
        let sid = conversation(&app).await;
        let id = queued(&app, &sid).await;
        running(&app, &id, "before-restart").await;
        let original = app.run(&id).await.unwrap()["input"].clone();
        let cancel = app.stop.child_token();
        app.active.lock().await.insert(id.clone(), cancel.clone());
        let executing = tokio::spawn(execute_run(
            app.clone(),
            id.clone(),
            "before-restart".into(),
            cancel.clone(),
        ));
        tokio::time::timeout(TEST_TIMEOUT, started.notified())
            .await
            .unwrap();
        match action {
            "restart" | "disabled" => {
                app.stop.cancel();
            }
            "cancel" => {
                let _ = command(
                    State(app.clone()),
                    Path((id.clone(), action.into())),
                    Json(json!({"client_request_id":uuid()})),
                )
                .await
                .unwrap();
                app.stop.cancel(); // A concurrent deployment must not undo the user's choice.
            }
            "shutoff" => {
                let _ = control(
                    State(app.clone()),
                    Json(json!({"client_request_id":uuid(),"shutoff":true})),
                )
                .await
                .unwrap();
                app.stop.cancel();
            }
            _ => cancel.cancel(),
        }
        tokio::time::timeout(TEST_TIMEOUT, executing)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        app.active.lock().await.remove(&id);
        let interrupted = app.run(&id).await.unwrap();
        // The first step adds the session's starting set_execution_mode entry; everything
        // else in the input is unchanged by the interruption.
        assert_eq!(
            without_mode_entries(&interrupted["input"]),
            without_mode_entries(&original),
            "{action}"
        );
        let published = app.store.chat_snapshot(&sid).await.unwrap().0;
        // The user's Stop keeps what the model had streamed as an "after the stop" bubble
        // (chat only); no other stop does.
        let after_stop = |row: &&Value| row["id"].as_str().unwrap_or("").starts_with("after_stop:");
        assert_eq!(
            published
                .iter()
                .filter(|row| row["role"] != "notice" && !after_stop(row))
                .count(),
            1,
            "{action}"
        );
        assert!(
            published.iter().filter(after_stop).count() <= usize::from(action == "cancel"),
            "{action}"
        );
        if matches!(action, "restart" | "disabled") {
            assert_eq!(interrupted["status"], "running");
            assert_eq!(
                interrupted["restart_interruption"]["kind"],
                "runtime_restart"
            );
        } else {
            assert!(interrupted["restart_interruption"].is_null(), "{action}");
        }
        server.abort();
        let mut restarted = app.clone();
        restarted.stop = CancellationToken::new();
        restarted.store = Store::open(root.path()).await.unwrap();
        if action == "disabled" {
            services::save_boot_orphan_resume(&restarted.store, "admin", false, 0)
                .await
                .unwrap();
        }
        recover(&restarted, true).await.unwrap();
        let expected = match action {
            "restart" => "queued",
            "cancel" => "cancelled",
            _ => "stopped",
        };
        assert_eq!(
            restarted.run(&id).await.unwrap()["status"],
            expected,
            "{action}"
        );
        if action == "restart" {
            let mock = Router::new().route("/responses", post(|| async {
                let event = json!({"type":"response.completed","response":{"status":"completed",
                    "output":[{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Recovered reply"}]}]}});
                ([("content-type", "text/event-stream")], format!("data: {event}\n\n"))
            }));
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            let server = tokio::spawn(async move {
                axum::serve(listener, mock).await.unwrap();
            });
            restarted.provider =
                provider::Provider::for_test(format!("http://{address}/responses"));
            running(&restarted, &id, "after-restart").await;
            execute_run(
                restarted.clone(),
                id.clone(),
                "after-restart".into(),
                restarted.stop.child_token(),
            )
            .await
            .unwrap();
            assert_eq!(restarted.run(&id).await.unwrap()["status"], "completed");
            recover(&restarted, true).await.unwrap();
            execute_run(
                restarted.clone(),
                id.clone(),
                "after-restart".into(),
                CancellationToken::new(),
            )
            .await
            .unwrap();
            let messages = restarted.store.chat_snapshot(&sid).await.unwrap().0;
            assert_eq!(
                messages.iter().filter(|m| m["role"] == "assistant").count(),
                1
            );
            assert_eq!(messages.last().unwrap()["content"], "Recovered reply");
            server.abort();
        }
    }
}

#[tokio::test]
async fn runtime_restart_retains_pending_read_for_startup_retry() {
    use tokio::io::{AsyncBufReadExt, BufReader};
    let (root, mut app) = fixture().await;
    let mock = Router::new().route("/responses", post(|| async {
        let event = json!({"type":"response.completed","response":{"status":"completed",
            "output":[{"type":"function_call","call_id":"restart-read","name":"file_read",
                "arguments":json!({"path":"web/app.js","offset":1,"limit":5,"task_id":null}).to_string()}]}});
        ([("content-type", "text/event-stream")], format!("data: {event}\n\n"))
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, mock).await.unwrap();
    });
    app.provider = provider::Provider::for_test(format!("http://{address}/responses"));
    let sid = conversation(&app).await;
    activate_codebase(&app, &sid).await;
    let started = Arc::new(tokio::sync::Notify::new());
    let signal = started.clone();
    let listener = tokio::net::UnixListener::bind(&app.tool_socket).unwrap();
    let worker = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        signal.notify_one();
        std::future::pending::<()>().await;
    });
    let id = queued(&app, &sid).await;
    running(&app, &id, "before-read-restart").await;
    let executing = tokio::spawn(execute_run(
        app.clone(),
        id.clone(),
        "before-read-restart".into(),
        app.stop.child_token(),
    ));
    tokio::time::timeout(TEST_TIMEOUT, started.notified())
        .await
        .unwrap();
    app.stop.cancel();
    tokio::time::timeout(TEST_TIMEOUT, executing)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let interrupted = app.run(&id).await.unwrap();
    assert_eq!(interrupted["status"], "running");
    assert_eq!(interrupted["pending"]["call_id"], "restart-read");
    assert_eq!(interrupted["pending"]["state"], "executing");
    assert_eq!(interrupted["uncertain"], false);
    assert!(!interrupted["input"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["type"] == "function_call_output" && !mode_entry(item)));
    let mut restarted = app.clone();
    restarted.stop = CancellationToken::new();
    restarted.store = Store::open(root.path()).await.unwrap();
    recover(&restarted, true).await.unwrap();
    let recovered = restarted.run(&id).await.unwrap();
    assert_eq!(recovered["status"], "queued");
    assert_eq!(recovered["pending"]["state"], "requested");
    assert_eq!(recovered["pending"]["call_id"], "restart-read");
    assert_eq!(
        restarted.store.chat_snapshot(&sid).await.unwrap().0.len(),
        1
    );
    server.abort();
    worker.abort();
}

#[tokio::test]
async fn legacy_run_binds_selection_once_and_invalid_selection_pauses_before_dispatch() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let id = queued(&app, &sid).await;
    let mut run = app.run(&id).await.unwrap();
    run.as_object_mut().unwrap().remove("provider_selection");
    // Exceeding the turn limit stops before HTTP, after the legacy binding checkpoint.
    run["turns"] = json!(50);
    app.save(&mut run).await.unwrap();
    running(&app, &id, "legacy").await;
    execute_run(
        app.clone(),
        id.clone(),
        "legacy".into(),
        CancellationToken::new(),
    )
    .await
    .unwrap();
    let pinned = app.run(&id).await.unwrap()["provider_selection"].clone();
    assert_eq!(pinned["provider"], "openai_subscription");
    let sid2 = conversation(&app).await;
    let id2 = queued(&app, &sid2).await;
    let mut invalid = app.run(&id2).await.unwrap();
    invalid["provider_selection"] = json!({"provider":"not a provider","model":"valid"});
    app.save(&mut invalid).await.unwrap();
    running(&app, &id2, "invalid").await;
    execute_run(
        app.clone(),
        id2.clone(),
        "invalid".into(),
        CancellationToken::new(),
    )
    .await
    .unwrap();
    let paused = app.run(&id2).await.unwrap();
    assert_eq!(paused["status"], "paused");
    assert_eq!(paused["attempt"], 0);
}

#[tokio::test]
/// Verify uncertain-checkpoint reconciliation persists the accepted result idempotently and publishes only one final reply.
async fn uncertain_write_recovery_decisions_preserve_effects_and_publish_once() {
    use axum::routing::post;
    let (root, mut app) = fixture().await;
    let mock = Router::new().route(
        "/responses",
        post(|| async {
            let event = json!({"type":"response.completed","response":{"status":"completed",
            "output":[{"type":"message","role":"assistant",
                "content":[{"type":"output_text","text":"Recovered reply."}]}]}});
            (
                [("content-type", "text/event-stream")],
                format!("data: {event}\n\n"),
            )
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, mock).await.unwrap() });
    app.provider = provider::Provider::for_test(format!("http://{address}/responses"));

    for decision in ["accept", "retry", "abandon"] {
        let sid = conversation(&app).await;
        let id = queued(&app, &sid).await;
        let mut run = app.run(&id).await.unwrap();
        run["status"] = json!("recovery");
        run["phase"] = json!("tools");
        run["uncertain"] = json!(true);
        run["calls"] = json!([{"type":"function_call","call_id":"effect-call",
            "name":"file_write","arguments":"{\"path\":\"effect.txt\",\"content\":\"content\"}"}]);
        let calls = run["calls"].as_array().unwrap().clone();
        run["input"].as_array_mut().unwrap().extend(calls);
        run["pending"] = json!({"id":"effect-approval","name":"file_write",
            "call_id":"effect-call","state":"executing","decision":"consumed"});
        workflow::record(
            &mut run,
            &workflow::Policy::resolve(None).unwrap(),
            &checkpoint_pre_tool("file_write"),
            workflow::Decision::Pass,
        )
        .unwrap();
        app.save(&mut run).await.unwrap();

        let mut body =
            json!({"client_request_id":format!("review-{decision}"),"decision":decision});
        if decision == "accept" {
            body["output"] = json!("confirmed effect");
        }
        let first = command(
            State(app.clone()),
            Path((id.clone(), "recovery".into())),
            Json(body.clone()),
        )
        .await
        .unwrap()
        .0;
        assert_eq!(
            first["status"],
            match decision {
                "accept" | "retry" => "queued",
                _ => "cancelled",
            }
        );
        assert_eq!(first["uncertain"], false);
        let again = command(
            State(app.clone()),
            Path((id.clone(), "recovery".into())),
            Json(body),
        )
        .await
        .unwrap()
        .0;
        assert_eq!(again, first);
        let reviewed = app.run(&id).await.unwrap();
        let (chat, _) = app.store.chat_snapshot(&sid).await.unwrap();
        assert_eq!(chat.len(), 1);
        assert_eq!(chat[0]["role"], "user");

        match decision {
            "accept" => {
                assert!(reviewed["pending"].is_null());
                assert_eq!(reviewed["call_index"], 1);
                assert_eq!(
                    reviewed["input"].as_array().unwrap().last().unwrap()["call_id"],
                    "effect-call"
                );
                assert_eq!(
                    reviewed["workflow"]["receipts"]["tool_result"]["result"]["decision"],
                    "pass"
                );
                running(&app, &id, "recovered-generation").await;
                execute_run(
                    app.clone(),
                    id.clone(),
                    "recovered-generation".into(),
                    CancellationToken::new(),
                )
                .await
                .unwrap();
                assert_eq!(app.run(&id).await.unwrap()["status"], "completed");
                let (chat, _) = app.store.chat_snapshot(&sid).await.unwrap();
                assert_eq!(
                    chat.iter()
                        .filter(|item| item["role"] == "assistant")
                        .count(),
                    1
                );
                assert_eq!(chat[1]["content"], "Recovered reply.");
                let reopened = Store::open(root.path()).await.unwrap();
                let (durable_chat, _) = reopened.chat_snapshot(&sid).await.unwrap();
                assert_eq!(
                    durable_chat
                        .iter()
                        .filter(|item| item["role"] == "assistant")
                        .count(),
                    1
                );
            }
            "retry" => {
                assert_eq!(reviewed["pending"]["state"], "requested");
                assert!(reviewed["pending"]["decision"].is_null());
                assert_eq!(reviewed["call_index"], 0);
            }
            _ => {
                assert_eq!(reviewed["status"], "cancelled");
                assert_eq!(reviewed["call_index"], 0);
            }
        }
    }
    server.abort();
}

#[test]
fn late_known_write_result_resolves_cancel_and_shutoff_without_replay() {
    let policy = workflow::Policy::resolve(None).unwrap();
    for (status, error, expected) in [
        ("recovery", "Cancelled by user", "cancelled"),
        ("stopped", "Stopped by global shutoff", "stopped"),
    ] {
        let mut run = json!({"status":status,"uncertain":true,"error":error,
            "generation":"dispatch","turns":1,"call_index":0,"input":[],
            "pending":{"call_id":"effect-call","name":"file_write","state":"executing"}});
        workflow::record(
            &mut run,
            &policy,
            &checkpoint_pre_tool("file_write"),
            workflow::Decision::Pass,
        )
        .unwrap();
        let result = json!({"status":"success","output":"known effect"});
        assert!(reconcile_late_tool_result(&mut run, Ok(result)).unwrap());
        assert_eq!(run["status"], expected);
        assert_eq!(run["uncertain"], false);
        assert!(run["pending"].is_null());
        assert_eq!(run["input"].as_array().unwrap().len(), 1);
        assert_eq!(run["input"][0]["call_id"], "effect-call");
        assert!(!reconcile_late_tool_result(
            &mut run,
            Ok(json!({"status":"success","output":"duplicate"}))
        )
        .unwrap());
        assert_eq!(run["input"].as_array().unwrap().len(), 1);
    }

    let mut unknown = json!({"status":"recovery","uncertain":true,
        "error":"Cancelled by user","input":[],"pending":{"call_id":"effect-call"}});
    assert!(!reconcile_late_tool_result(
        &mut unknown,
        Ok(json!({"status":"uncertain","output":"unknown"}))
    )
    .unwrap());
    assert_eq!(unknown["status"], "recovery");
    assert_eq!(unknown["uncertain"], true);
}

#[tokio::test]
async fn lightweight_queue_keeps_history_durable_and_fifo_across_updates() {
    let (root, app) = fixture().await;
    let a = conversation(&app).await;
    let b = conversation(&app).await;
    let first = queued(&app, &a).await;
    let second = queued(&app, &b).await;
    let mut run = app.run(&first).await.unwrap();
    assert_eq!(run["input"], json!([]));
    assert_eq!(run["context_hydration_pending"], true);
    assert_eq!(app.store.context(&a).await.unwrap().len(), 1);
    run["updated_at"] = json!(now() + 500);
    app.save(&mut run).await.unwrap();
    let rows = app.store.active_runs().await.unwrap();
    assert_eq!(rows[0]["id"], first);
    assert_eq!(rows[1]["id"], second);
    let reopened = Store::open(root.path()).await.unwrap();
    assert_eq!(reopened.active_runs().await.unwrap()[0]["id"], first);
}
#[tokio::test]
async fn single_slot_blocks_queue_without_hydration() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let id = queued(&app, &sid).await;
    let slot = app.slots.clone().acquire_owned().await.unwrap();
    assert!(app.slots.clone().try_acquire_owned().is_err());
    let task = tokio::spawn(scheduler(app.clone()));
    tokio::time::sleep(Duration::from_millis(350)).await;
    assert_eq!(status(&app.run(&id).await.unwrap()), "queued");
    assert_eq!(app.run(&id).await.unwrap()["input"], json!([]));
    app.stop.cancel();
    task.await.unwrap();
    drop(slot);
    assert_eq!(app.slots.available_permits(), 1);
}
#[tokio::test]
async fn a_waiting_run_starts_as_soon_as_a_slot_frees() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let id = queued(&app, &sid).await;
    let slot = app.slots.clone().acquire_owned().await.unwrap();
    let task = tokio::spawn(scheduler(app.clone()));
    // Passes while the only run slot is taken: the run waits and its account stays unchanged,
    // so later passes offer it from what the first pass found.
    for _ in 0..3 {
        crate::wake::notify(&app).await;
        tokio::time::sleep(Duration::from_millis(120)).await;
    }
    assert_eq!(status(&app.run(&id).await.unwrap()), "queued");
    // A run ends elsewhere: its slot is given back and its end sends a hint. The waiting run
    // starts on that hint, well before the 5 s fallback pass.
    drop(slot);
    crate::wake::notify(&app).await;
    let freed = std::time::Instant::now();
    while status(&app.run(&id).await.unwrap()) == "queued" {
        assert!(
            freed.elapsed() < Duration::from_millis(2500),
            "the waiting run did not start when the slot freed"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    app.stop.cancel();
    task.await.unwrap();
}
/// P1: an account the loop found with nothing to do is passed over without its gate; work
/// written to it afterwards (a message's queued run and its loop command) is handled on a
/// following pass: the run starts and the command is acknowledged.
#[tokio::test]
async fn an_account_passed_over_as_idle_handles_new_work_on_a_later_pass() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let task = tokio::spawn(scheduler(app.clone()));
    // Passes over the idle account (the first one also scans its sessions for old queues).
    for _ in 0..3 {
        crate::wake::notify(&app).await;
        tokio::time::sleep(Duration::from_millis(120)).await;
    }
    let id = queued(&app, &sid).await;
    crate::wake::notify(&app).await;
    let sent = std::time::Instant::now();
    loop {
        let unacknowledged: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM loop_commands WHERE acknowledged_at IS NULL")
                .fetch_one(&app.store.pool)
                .await
                .unwrap();
        if status(&app.run(&id).await.unwrap()) != "queued" && unacknowledged == 0 {
            break;
        }
        assert!(
            sent.elapsed() < Duration::from_secs(15),
            "new work on an account passed over as idle was not handled"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    app.stop.cancel();
    task.await.unwrap();
}
/// P1: a run left `running` by a loop that is gone (its owner is not a live loop member) is
/// taken back by the loop's recovery, which lists and opens accounts itself before the walk
/// (`recover_with`), so the gate skip cannot leave it waiting: the run is taken back and started
/// again by this loop.
#[tokio::test]
async fn a_run_orphaned_by_a_gone_loop_is_recovered_while_idle_accounts_are_skipped() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let id = queued(&app, &sid).await;
    running(&app, &id, "orphan-generation").await;
    let task = tokio::spawn(scheduler(app.clone()));
    let started = std::time::Instant::now();
    while app.run(&id).await.unwrap()["generation"] == json!("orphan-generation") {
        assert!(
            started.elapsed() < Duration::from_secs(90),
            "the orphaned run was not taken back"
        );
        crate::wake::notify(&app).await;
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    app.stop.cancel();
    task.await.unwrap();
}

/// P1 cross-check: an account kept in the scan's busy list by a naming job (work for another
/// service, nothing for the scheduler's own-work steps) is found idle by the plain read, and
/// the full walk the cross-check still makes on each such pass finds nothing either. A follow-up ledger that is
/// not idle, a staged notice and a queued-message marker written after those idle verdicts
/// are each read as work on a later pass, and that pass's walk finds them.
#[tokio::test]
async fn idle_verdicts_agree_with_a_full_walk() {
    use webagent_engine::runtime::scheduler::{DISPATCH_CROSS_CHECK, DISPATCH_CROSS_CHECKS};
    let (_root, app) = fixture().await;
    conversation(&app).await;
    // A pending naming job keeps the account in the periodic scan's list; the scheduler's
    // pass does not act on it. (A run claimed under a made-up loop owner would not do: the
    // loop's recovery takes such a run back, which is real work.)
    app.store
        .put("session_naming:cross-check", &json!({}))
        .await
        .unwrap();
    let file = app
        .store
        .pool
        .connect_options()
        .get_filename()
        .to_path_buf();
    DISPATCH_CROSS_CHECK.store(true, std::sync::atomic::Ordering::Relaxed);
    let task = tokio::spawn(scheduler(app.clone()));
    // This account's cross-checked walks: (the read found work, the walk found work).
    let own = || -> Vec<(bool, bool)> {
        DISPATCH_CROSS_CHECKS
            .lock()
            .unwrap()
            .iter()
            .filter(|(checked, _, _)| *checked == file)
            .map(|(_, read, found)| (*read, *found))
            .collect()
    };
    // Each wait has its own limit: a pass can take several seconds on a loaded test machine.
    let wait_for = |after: usize, want: (bool, bool), what: &'static str| {
        let app = app.clone();
        let own = &own;
        async move {
            let started = std::time::Instant::now();
            while !own()[after..].contains(&want) {
                if started.elapsed() >= Duration::from_secs(90) {
                    let mut seen = std::collections::BTreeMap::new();
                    for walk in &own()[after..] {
                        *seen.entry(*walk).or_insert(0) += 1;
                    }
                    let runs: Vec<(String, String)> =
                        sqlx::query_as("SELECT id,status FROM run_index")
                            .fetch_all(&app.store.pool)
                            .await
                            .unwrap();
                    let commands: i64 = sqlx::query_scalar(
                        "SELECT COUNT(*) FROM loop_commands WHERE acknowledged_at IS NULL",
                    )
                    .fetch_one(&app.store.pool)
                    .await
                    .unwrap();
                    let keys: Vec<String> = sqlx::query_scalar(
                        "SELECT key FROM docs WHERE key LIKE 'message_queued:%' OR key LIKE 'followup_queue:%' OR key LIKE 'background_notice:%' LIMIT 5",
                    )
                    .fetch_all(&app.store.pool)
                    .await
                    .unwrap();
                    let pending = app.store.dispatch_work_pending().await;
                    panic!(
                        "{what}: no walk {want:?}; walks since (read, found) -> count: {seen:?}; runs {runs:?}; unacknowledged commands {commands}; keys {keys:?}; key read {pending:?}"
                    );
                }
                crate::wake::notify(&app).await;
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
    };
    wait_for(0, (false, false), "idle account").await;
    // Walks while nothing is written to the account; a write racing a pass (between its read
    // and its walk) is not a mismatch, so only these stretches are judged.
    let mut quiet = vec![(0, 0)];
    for (key, value) in [
        (
            "followup_queue:cross-check-ledger",
            json!({"schema_version":1,"session_id":"cross-check-ledger","revision":0,"held":true,"entries":[]}),
        ),
        (
            "background_notice:cross-check-parent:event",
            json!({"session_id":"cross-check-parent"}),
        ),
        ("message_queued:cross-check-queue", json!({})),
    ] {
        let after = own().len();
        quiet.last_mut().unwrap().1 = after;
        app.store.put(key, &value).await.unwrap();
        wait_for(after, (true, true), key).await;
        let _ = app.store.delete(key).await;
        let after = own().len();
        wait_for(after, (false, false), key).await;
        let settled = own()[after..]
            .iter()
            .position(|walk| *walk == (false, false))
            .unwrap();
        quiet.push((after + settled + 1, usize::MAX));
    }
    app.stop.cancel();
    task.await.unwrap();
    DISPATCH_CROSS_CHECK.store(false, std::sync::atomic::Ordering::Relaxed);
    let walks = own();
    for (from, to) in quiet {
        let to = to.min(walks.len());
        assert!(
            !walks[from.min(to)..to].contains(&(false, true)),
            "a full walk found work the read missed"
        );
    }
}

#[tokio::test]
async fn background_read_overlaps_model_and_delivers_at_next_boundary() {
    background_execution_journey("overlap").await;
}

#[tokio::test]
async fn background_read_outliving_its_run_reports_as_a_waking_notice() {
    background_execution_journey("wake").await;
}

#[tokio::test]
async fn background_reclaimed_submission_preserves_original_task_and_receipt() {
    for batched in [false, true] {
        let (_root, app) = fixture().await;
        let sid = conversation(&app).await;
        activate_codebase(&app, &sid).await;
        let rid = queued(&app, &sid).await;
        running(&app, &rid, "first-background-generation").await;
        let mut run = app.run(&rid).await.unwrap();
        run["loaded_abilities"] = json!(["codebase_admin"]);
        let args = json!({"path":"fixture"});
        let (mode_revision, visibility, state) = ability_controls(&app, &sid).await.unwrap();
        let access = app
            .store
            .live_access(app.store.current_user_id(), "shared_default")
            .await
            .unwrap();
        let pending = json!({
            "id":"first-pending","name":"file_read","call_id":"stable-background-call",
            "arguments":args,"digest":digest(&args),
            "mode_revision":mode_revision,"visibility_revision":visibility["revision"],
            "ability_state_revision":state["revision"],"access_revision":access.revision,
            "state":"executing","decision":"consumed","human_approved":false
        });
        if batched {
            run["pending"] = Value::Null;
            run["batch"] = json!([{"state":"executing","pending":pending}]);
        } else {
            run["pending"] = pending;
        }
        app.save(&mut run).await.unwrap();
        let settings = tool_execution::resolve(&visibility, "file_read").unwrap();
        let handle = background_tasks::submit(
            &app,
            &sid,
            &rid,
            "first-background-generation",
            "file_read",
            &args,
            "first-pending",
            0,
            &settings,
        )
        .await
        .unwrap();
        let task_id = handle["call_id"].as_str().unwrap();
        let original = app.store.background_get(task_id).await.unwrap().unwrap();
        set_tool_permission(&app, "file_read", access::Permission::Ask).await;
        let mut visibility = app.store.agent_abilities().await.unwrap();
        let revision = visibility["revision"].as_u64().unwrap();
        visibility["revision"] = json!(revision + 1);
        visibility["tool_execution"]["file_read"] = json!({
            "mode":"model","max_concurrency":1
        });
        app.store
            .save_agent_abilities(&visibility, revision)
            .await
            .unwrap();
        let (mode_revision, visibility, state) = ability_controls(&app, &sid).await.unwrap();
        let access = app
            .store
            .live_access(app.store.current_user_id(), "shared_default")
            .await
            .unwrap();
        run["generation"] = json!("reclaimed-background-generation");
        run["loaded_abilities"] = json!(["codebase_admin", "later-activation"]);
        let mut pending = json!({
            "id":"reclaimed-pending","name":"file_read","call_id":"stable-background-call",
            "arguments":args,"digest":digest(&args),
            "mode_revision":mode_revision,"visibility_revision":visibility["revision"],
            "ability_state_revision":state["revision"],"access_revision":access.revision,
            "state":"executing","decision":"consumed","human_approved":true
        });
        if batched {
            run["batch"][0]["pending"] = pending.clone();
        } else {
            run["pending"] = pending.clone();
        }
        app.store.put(&key("run", &rid), &run).await.unwrap();
        let settings = tool_execution::resolve(&visibility, "file_read").unwrap();
        let version = 0;
        assert_eq!(
            background_tasks::submit(
                &app,
                &sid,
                &rid,
                "reclaimed-background-generation",
                "file_read",
                &args,
                "reclaimed-pending",
                version,
                &settings
            )
            .await
            .unwrap(),
            handle
        );
        assert_eq!(
            app.store.background_get(task_id).await.unwrap().unwrap(),
            original
        );
        assert!(!background_tasks::permitted(&app, &original).await.unwrap());
        let mut completed = original.clone();
        completed["status"] = json!("completed");
        completed["result"] = json!({"status":"success","output":"original read result"});
        assert!(app.store.background_cas(&completed, Some(0)).await.unwrap());
        let completed = app.store.background_get(task_id).await.unwrap().unwrap();
        assert_eq!(
            background_tasks::submit(
                &app,
                &sid,
                &rid,
                "reclaimed-background-generation",
                "file_read",
                &args,
                "reclaimed-pending",
                version,
                &settings
            )
            .await
            .unwrap(),
            handle
        );
        assert_eq!(
            app.store.background_get(task_id).await.unwrap().unwrap(),
            completed
        );
        assert_eq!(
            app.store.background_scan(Some(&sid)).await.unwrap().len(),
            1
        );
        let different_args = json!({"path":"different"});
        pending["arguments"] = different_args.clone();
        pending["digest"] = json!(digest(&different_args));
        if batched {
            run["batch"][0]["pending"] = pending;
        } else {
            run["pending"] = pending;
        }
        app.store.put(&key("run", &rid), &run).await.unwrap();
        assert!(background_tasks::submit(
            &app,
            &sid,
            &rid,
            "reclaimed-background-generation",
            "file_read",
            &different_args,
            "reclaimed-pending",
            version,
            &settings
        )
        .await
        .is_err());
        if batched {
            run["batch"][0]["pending"]["arguments"] = args.clone();
            run["batch"][0]["pending"]["digest"] = json!(digest(&args));
        } else {
            run["pending"]["arguments"] = args.clone();
            run["pending"]["digest"] = json!(digest(&args));
        }
        app.store.put(&key("run", &rid), &run).await.unwrap();
        set_tool_permission(&app, "file_read", access::Permission::Off).await;
        assert!(background_tasks::submit(
            &app,
            &sid,
            &rid,
            "reclaimed-background-generation",
            "file_read",
            &args,
            "reclaimed-pending",
            version,
            &settings
        )
        .await
        .is_err());
        assert_eq!(
            app.store.background_get(task_id).await.unwrap().unwrap(),
            completed
        );
    }
}

#[tokio::test]
async fn consolidated_build_finish_waits_for_receipt_without_replaying_write() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let id = queued(&app, &sid).await;
    running(&app, &id, "build-generation").await;
    let mut run = app.run(&id).await.unwrap();
    run["phase"] = json!("tools");
    run["pending"] = json!({"name":"build_work","state":"executing",
        "call_id":"original-build-call","arguments":{"action":"finish",
            "task_id":"build-recovery-test","expected_inputs_sha256":"0".repeat(64)}});
    app.save(&mut run).await.unwrap();
    recover(&app, true).await.unwrap();
    let waiting = app.run(&id).await.unwrap();
    assert_eq!(waiting["status"], "waiting_external");
    assert_eq!(waiting["uncertain"], false);
    assert_eq!(waiting["pending"]["call_id"], "original-build-call");
    assert_eq!(waiting["pending"]["external_job"]["kind"], "v3_build");
    recover(&app, false).await.unwrap();
    let repeated = app.run(&id).await.unwrap();
    assert_eq!(repeated["status"], "waiting_external");
    assert_eq!(repeated["pending"]["call_id"], "original-build-call");
    assert_eq!(repeated["call_index"], waiting["call_index"]);
    let mut stopped = repeated.clone();
    stopped["status"] = json!("stopped");
    app.save_override(&mut stopped).await.unwrap();
    let _ = command(
        State(app.clone()),
        Path((id.clone(), "resume".into())),
        Json(json!({"client_request_id":"resume-build-result"})),
    )
    .await
    .unwrap();
    let resumed = app.run(&id).await.unwrap();
    assert_eq!(resumed["status"], "waiting_external");
    assert_eq!(resumed["pending"]["state"], "executing");
    let result = json!({"status":"success","output":{"task_id":"build-recovery-test",
        "job_id":"existing-job","status":"completed","verified_healthy":true}});
    let mut settled = resumed.clone();
    agent_loop::attach_external_build_result(&mut settled, &result).unwrap();
    assert_eq!(settled["status"], "queued");
    assert!(agent_loop::attach_external_build_result(&mut settled, &result).is_err());
    app.store
        .save_run_override(&mut settled, "tool_result", &result)
        .await
        .unwrap();
    let durable = app.run(&id).await.unwrap();
    assert_eq!(durable["call_index"], json!(1));
    assert_eq!(
        durable["input"].as_array().unwrap().last().unwrap()["call_id"],
        "original-build-call"
    );
    assert_eq!(durable["pending"], Value::Null);
}

#[tokio::test]
#[cfg(feature = "administrator")]
async fn workspace_host_uses_scoped_host_socket_and_rejects_missing_envelope() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::UnixListener;
    let (_root, app) = fixture().await;
    let listener = UnixListener::bind(&app.build_socket).unwrap();
    let sid = conversation(&app).await;
    let expected = sid.clone();
    let server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        let call: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(call["workspace"], expected);
        assert_eq!(call["trusted"]["session_id"], expected);
        assert!(call["trusted"]["lease_until"].as_u64().unwrap() > now());
        assert_eq!(call["name"], "source_review");
        let reply = json!({"id":call["id"],"status":"success","diff":"unwrapped"});
        let reply = test_rpc_reply(&call, reply);
        reader
            .get_mut()
            .write_all(format!("{reply}\n").as_bytes())
            .await
            .unwrap();
    });
    let result = tools::administrator::workspace_host(
        &app,
        &sid,
        "source_review",
        &json!({}),
        None,
        CancellationToken::new(),
    )
    .await;
    assert!(result.is_err());
    assert!(!app.tool_socket.exists());
    server.await.unwrap();
}

/// API-only replacement must restore persisted enablement without clearing an intentional global stop.
#[tokio::test]
async fn worker_control_restores_saved_state_after_launcher_reset() {
    let (_root, app) = fixture().await;
    for shutoff in [false, true] {
        app.store
            .put("control", &json!({"shutoff":shutoff}))
            .await
            .unwrap();
        std::fs::write(app.control_dir.join("shutoff"), b"1").unwrap();
        restore_worker_control(&app).await.unwrap();
        assert_eq!(
            std::fs::read(app.control_dir.join("shutoff")).unwrap(),
            if shutoff { b"1" } else { b"0" }
        );
    }
}

/// Exercise normal encrypted run-view storage before bounded public pause projection.
/// Modern views omit private markers; all registered component kinds and manual pauses stay distinct.
#[tokio::test]
async fn background_component_pause_survives_modern_persisted_view() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let id = queued(&app, &sid).await;
    for component in engine_components::WORKING_COMPONENTS
        .into_iter()
        .map(Some)
        .chain([None])
    {
        let mut run = app.run(&id).await.unwrap();
        run["status"] = json!("paused");
        run["component_pause"] = component
            .map(|id| json!({"version":1,"component":id,"private_field":"must-not-project"}))
            .unwrap_or(Value::Null);
        app.save(&mut run).await.unwrap();
        let views = app.store.recent_runs(Some(&sid)).await.unwrap();
        assert_eq!(views.len(), 1);
        assert!(views[0]["model"].is_object());
        assert!(
            views[0]["component_pause"].is_null(),
            "fixture must traverse a modern stored view without its private marker"
        );
        let projected = public_runs(&app, views).await.unwrap();
        assert_eq!(projected.len(), 1);
        let expected = component
            .map(|id| json!({"version":1,"component":id,"reason":"component_unavailable"}))
            .unwrap_or(Value::Null);
        assert_eq!(projected[0]["component_pause"], expected);
        assert_eq!(projected[0]["status"], "paused");
    }
}

/// The chat's run rows take who may decide an approval from the run view; a view written
/// before it carried `requester_user_id` reads the full run instead. Both give the same bytes
/// for every caller, and the view keeps the field through later saves.
#[tokio::test]
async fn run_rows_project_alike_from_a_view_with_or_without_its_requester() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let base = app.run(&queued(&app, &sid).await).await.unwrap();
    let owner = app.store.current_user_id().to_owned();
    let save = |run: Value| {
        let app = app.clone();
        async move {
            let id = run["id"].as_str().unwrap().to_owned();
            app.store.put(&format!("run:{id}"), &run).await.unwrap();
            id
        }
    };
    let variant = |requester: &str, fields: Value| {
        let mut run = base.clone();
        run["id"] = json!(uuid());
        run["requester_user_id"] = json!(requester);
        for (key, value) in fields.as_object().unwrap() {
            run[key] = value.clone();
        }
        run
    };
    // A pending approval of another participant, a failed run with a private error and a
    // finished run with attachments.
    let pending = save(variant(
        "alice",
        json!({"status":"waiting_approval",
        "pending":{"id":"owner-approval","state":"waiting","arguments":{"private":"owner-only"},
        "authorization":{"owner_user_id":"alice"}}}),
    ))
    .await;
    let failed = save(variant(
        &owner,
        json!({"status":"failed",
        "error":"Tool input had a private path"}),
    ))
    .await;
    let attached = save(variant(
        &owner,
        json!({"status":"completed",
        "attachments":[{"id":"attachment-1","name":"shot.png","media_type":"image/png"}]}),
    ))
    .await;
    // A later save keeps the field in the view.
    let mut again = app
        .store
        .get(&format!("run:{pending}"))
        .await
        .unwrap()
        .unwrap();
    again["updated_at"] = json!(again["updated_at"].as_i64().unwrap_or(0) + 1);
    save(again).await;
    let views = app.store.recent_runs(Some(&sid)).await.unwrap();
    for view in &views {
        let id = view["id"].as_str().unwrap();
        let run = app.store.get(&format!("run:{id}")).await.unwrap().unwrap();
        assert!(
            view.get("requester_user_id").is_some(),
            "view {id} carries the requester"
        );
        assert_eq!(view["requester_user_id"], run["requester_user_id"]);
    }
    let older: Vec<Value> = views
        .iter()
        .map(|view| {
            let mut view = view.clone();
            view.as_object_mut().unwrap().remove("requester_user_id");
            view
        })
        .collect();
    let as_actor = |actor: &str| {
        let mut caller = app.clone();
        caller.chat_actor = Some(actor.into());
        caller
    };
    let mut staff = as_actor("carol");
    staff.chat_access = Some(crate::shared_chat::SessionAccess {
        actor_id: "carol".into(),
        owner_id: owner.clone(),
        session_id: sid.clone(),
        agent_id: "shared_default".into(),
        kind: crate::shared_chat::AccessKind::Staff,
        viewer: webagent_chat::controls::Viewer::level("operator"),
        history: webagent_access::chat_people::HistoryFrom::Whole,
    });
    let callers = [
        ("owner", app.clone()),
        ("alice", as_actor("alice")),
        ("bob", as_actor("bob")),
        ("staff", staff),
    ];
    let row = |rows: &[Value], id: &str| rows.iter().find(|r| r["id"] == id).unwrap().clone();
    for (name, caller) in &callers {
        let with = public_runs(caller, views.clone()).await.unwrap();
        let without = public_runs(caller, older.clone()).await.unwrap();
        assert_eq!(
            serde_json::to_string(&with).unwrap(),
            serde_json::to_string(&without).unwrap(),
            "{name}"
        );
        assert!(with.iter().all(|r| r.get("requester_user_id").is_none()));
        let approval = row(&with, &pending);
        // Only the chat's owner decides; the input of a call with Alice's credential is hers.
        assert_eq!(approval["can_decide"], *name == "owner", "{name}");
        assert_eq!(
            approval["can_stop"],
            matches!(*name, "owner" | "alice"),
            "{name}"
        );
        if *name != "alice" {
            assert!(!approval.to_string().contains("owner-only"), "{name}");
        }
        let failure = row(&with, &failed);
        assert_eq!(failure["error"].is_null(), *name != "owner", "{name}");
        let files = row(&with, &attached);
        assert_eq!(files["attachments"].as_array().unwrap().len(), 1, "{name}");
    }
}

#[tokio::test]
async fn late_single_tool_failure_survives_stop_and_reopen() {
    for name in ["file_list", "file_write"] {
        late_single_tool_case(name, "cancel", "none", false).await;
    }
}

#[tokio::test]
async fn late_single_tool_rejects_stale_attempts_and_keeps_known_write_result() {
    for mutation in ["generation", "pending", "requested"] {
        late_single_tool_case("file_write", "cancel", mutation, false).await;
        late_single_tool_case("file_write", "cancel", mutation, true).await;
    }
    late_single_tool_case("file_write", "cancel", "none", true).await;
}

#[tokio::test]
#[cfg_attr(not(administrator_pack), ignore = "needs the Administrator pack")]
async fn late_single_tool_broker_finish_keeps_receipt_reconciliation() {
    late_single_tool_case("build_work", "cancel", "none", false).await;
}

/// Terminal storage accepts a safe diagnostic attachment, never a state/result edit.
#[tokio::test]
async fn late_single_tool_terminal_storage_keeps_control_fences() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let id = queued(&app, &sid).await;
    running(&app, &id, "terminal-diagnostic").await;
    let mut run = app.run(&id).await.unwrap();
    run["pending"] = json!({"id":"terminal-attempt","call_id":"terminal-call","name":"file_list","state":"executing"});
    app.save(&mut run).await.unwrap();
    let _ = command(
        State(app.clone()),
        Path((id.clone(), "cancel".into())),
        Json(json!({"client_request_id":"terminal-diagnostic-control"})),
    )
    .await
    .unwrap();
    let previous = app.run(&id).await.unwrap();
    let mut next = previous.clone();
    let error = tools::failure::Failure::new(
        tools::failure::Stage::ResponseRead,
        tools::failure::Code::DisconnectedResponse,
        tools::failure::Delivery::PossiblySent,
    )
    .into();
    tools::failure::record(&mut next, &error, None);
    for (pointer, value) in [
        ("/status", json!("running")),
        ("/error", json!("changed")),
        ("/uncertain", json!(true)),
        ("/generation", json!("replacement")),
        ("/lease_epoch", json!(999)),
        ("/run_revision", json!(999)),
        ("/pending/state", json!("requested")),
        ("/pending/id", json!("replacement")),
        (
            "/input",
            json!([{"type":"function_call_output","call_id":"terminal-call","output":"invented"}]),
        ),
    ] {
        let mut invalid = next.clone();
        *invalid.pointer_mut(pointer).unwrap() = value;
        assert!(
            app.store
                .save_run(&mut invalid, "run_status", &json!({}))
                .await
                .is_err(),
            "{pointer}"
        );
        assert_eq!(app.run(&id).await.unwrap(), previous);
    }
    let mut wrong_event = next.clone();
    assert!(app
        .store
        .save_run(&mut wrong_event, "tool_result", &json!({}))
        .await
        .is_err());
    app.store
        .save_run_observed(&mut next, "run_status", &json!({"run_id":id}))
        .await
        .unwrap();
    assert_eq!(
        app.run(&id).await.unwrap()["latest_tool_failure"],
        next["latest_tool_failure"]
    );
}

#[tokio::test]
async fn cancelling_a_finished_run_is_a_conflict_not_a_storage_failure() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let id = queued(&app, &sid).await;
    let mut run = app.run(&id).await.unwrap();
    run["status"] = json!("completed");
    app.save(&mut run).await.unwrap();
    for action in ["cancel", "pause"] {
        // "pause" is no longer a run action; a finished run rejects "cancel" as a conflict.
        let expected = if action == "pause" {
            StatusCode::NOT_FOUND
        } else {
            StatusCode::CONFLICT
        };
        let error = command(
            State(app.clone()),
            Path((id.clone(), action.into())),
            Json(json!({"client_request_id":uuid()})),
        )
        .await
        .unwrap_err();
        assert_eq!(error.0, expected, "{action}");
    }
    assert_eq!(app.run(&id).await.unwrap()["status"], "completed");
}

#[tokio::test]
async fn recovery_sorts_calls_a_restart_left_executing() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let id = queued(&app, &sid).await;
    let mut run = app.run(&id).await.unwrap();
    run["status"] = json!("recovery");
    run["uncertain"] = json!(true);
    run["batch"] = json!([
        {"state":"executing","pending":{"id":"p1","call_id":"c1","name":"shell","arguments":{"command":"x"}}},
        {"state":"executing","pending":{"id":"p2","call_id":"c2","name":"file_read","arguments":{}}}
    ]);
    app.save(&mut run).await.unwrap();
    // Low-risk writes and reads need no review: any decision resumes the run.
    let _ = command(
        State(app.clone()),
        Path((id.clone(), "recovery".into())),
        Json(json!({"client_request_id":"sort-executing","decision":"retry"})),
    )
    .await
    .unwrap();
    let run = app.run(&id).await.unwrap();
    assert_eq!(run["status"], "queued");
    assert_eq!(run["uncertain"], false);
    assert_eq!(run["batch"][0]["state"], "done");
    assert_eq!(run["batch"][0]["result"]["error_kind"], "outcome_unknown");
    assert_eq!(run["batch"][1]["state"], "requested");
}

#[tokio::test]
async fn a_loop_started_with_another_count_waits_until_the_other_loops_are_gone() {
    use webagent_engine::partition::{Member, MemberState};
    const SERVING: MemberState = MemberState::Serving;
    let (_root, app) = fixture().await;
    let single = Member::new(0, 1).unwrap();
    // A loop past the fence but still in its start-up recovery does not make readiness yet.
    assert!(app
        .store
        .beat_loop_member(single, "single", MemberState::Starting)
        .await
        .unwrap());
    assert_eq!(app.store.loops_ready().await.unwrap(), None);
    let (first, second) = (Member::new(0, 2).unwrap(), Member::new(1, 2).unwrap());
    assert!(app
        .store
        .beat_loop_member(single, "single", SERVING)
        .await
        .unwrap());
    assert_eq!(app.store.loops_ready().await.unwrap(), Some(1));
    // Loop 1 of 2 is refused while the single loop lives.
    assert!(!app
        .store
        .beat_loop_member(second, "pair-1", SERVING)
        .await
        .unwrap());
    assert_eq!(app.store.loops_ready().await.unwrap(), Some(1));
    // Loop 0 of 2 holds index 0's lock, so the single loop's row is a dead process's: replaced.
    assert!(app
        .store
        .beat_loop_member(first, "pair-0", SERVING)
        .await
        .unwrap());
    // Not ready until loop 1 of 2 is live too.
    assert_eq!(app.store.loops_ready().await.unwrap(), None);
    assert!(app
        .store
        .beat_loop_member(second, "pair-1", SERVING)
        .await
        .unwrap());
    assert_eq!(app.store.loops_ready().await.unwrap(), Some(2));
    let repository = app.store.engine_repository();
    assert_eq!(
        repository.live_loop_owners(Some(0)).await.unwrap(),
        vec!["pair-1".to_owned()]
    );
    // A one-loop process starting now is refused while loop 1 of 2 lives.
    assert!(!app
        .store
        .beat_loop_member(single, "single-again", SERVING)
        .await
        .unwrap());
    // Stale rows do not count: the loops stopped renewing more than 10 s ago.
    sqlx::query("UPDATE loop_members SET updated_at=updated_at-60")
        .execute(&app.store.app_pool)
        .await
        .unwrap();
    assert_eq!(app.store.loops_ready().await.unwrap(), None);
    assert!(repository.live_loop_owners(None).await.unwrap().is_empty());
    assert!(app
        .store
        .beat_loop_member(single, "single-again", SERVING)
        .await
        .unwrap());
    assert_eq!(app.store.loops_ready().await.unwrap(), Some(1));
    // Leaving at the end of a drain removes only the leaver's own row.
    app.store
        .leave_loop_members(single, "someone-else")
        .await
        .unwrap();
    assert_eq!(app.store.loops_ready().await.unwrap(), Some(1));
    app.store
        .leave_loop_members(single, "single-again")
        .await
        .unwrap();
    assert_eq!(app.store.loops_ready().await.unwrap(), None);
}

#[tokio::test]
async fn loop_liveness_does_not_wait_for_the_shared_application_pool() {
    let (_root, app) = fixture().await;
    // Every slot of the shared application pool is busy, as under heavy load.
    let mut held = Vec::new();
    for _ in 0..4 {
        held.push(app.store.app_pool.acquire().await.unwrap());
    }
    let limit = std::time::Duration::from_secs(10);
    let member = webagent_engine::partition::Member::default();
    let serving = webagent_engine::partition::MemberState::Serving;
    assert!(tokio::time::timeout(
        limit,
        app.store
            .beat_loop_member(member, "liveness-owner", serving)
    )
    .await
    .expect("heartbeat waited for the shared pool")
    .unwrap());
    assert_eq!(
        tokio::time::timeout(limit, app.store.loops_ready())
            .await
            .expect("readiness waited for the shared pool")
            .unwrap(),
        Some(1)
    );
    drop(held);
}

/// A claim wait sends the task's refused edit again through the file tool's own path (same
/// request ID, admitted again) instead of a bare reservation: while the task is queued that
/// renews the request, and at its turn the broker's stored-patch apply answers with the
/// receipt, so the agent is told the edit was applied. With the tool denied since, nothing
/// reaches the broker and the agent is told to redo the edit.
#[tokio::test]
#[cfg(feature = "administrator")]
#[cfg_attr(not(administrator_pack), ignore = "needs the Administrator pack")]
async fn a_claim_wait_sends_the_refused_edit_and_reports_its_receipt() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::UnixListener;
    for denied in [false, true] {
        let (_root, app) = fixture().await;
        let sid = conversation(&app).await;
        activate_codebase(&app, &sid).await;
        // The wait is a build_work call, the Host Admin ability's tool.
        grant_host_admin(&app).await;
        if denied {
            set_tool_permission(&app, "file_edit", access::Permission::Off).await;
        }
        let id = queued(&app, &sid).await;
        let mut run = app.run(&id).await.unwrap();
        run["loaded_abilities"] = json!(["codebase_admin"]);
        run["pending"] = json!({"id":"wait-pending","call_id":"wait-call","name":"build_work",
            "state":"executing","arguments":{"action":"wait","broker_id":"queued-task-1"}});
        app.save(&mut run).await.unwrap();
        let edit = json!({"broker_id":"queued-task-1","path":"docs/a.md","old_text":"a",
            "new_text":"b","expected_inputs_sha256":"d1"});
        let external = json!({"name":"build_work","external_job":{"kind":"v3_build",
            "claims_for":"queued-task-1","submitted_at":now(),
            "replay":{"name":"file_edit","arguments":edit,"pending_id":"edit-pending"}}});
        // The background record a `wait` call detaches (engine `background_detach_record`).
        let task_id = format!("claim-wait-{id}");
        let task = json!({"id":task_id,"user_id":app.store.current_user_id(),
            "agent_id":run["agent_id"],"session_id":sid,"run_id":id,"call_id":"wait-call",
            "name":"build_work","arguments":{"action":"wait"},"detached":true,
            "external_pending":external,"parked_approval":false,"status":"running",
            "revision":0,"created_at":now(),"created_at_ms":now() * 1000,"lease_until":now() + 30});
        assert!(app.store.background_cas(&task, None).await.unwrap());
        // The broker double: the task waits for one path; the first edit is still queued, the
        // second is applied at the task's turn (rebased onto current source).
        let listener = UnixListener::bind(&app.build_socket).unwrap();
        let (seen, mut requests) = tokio::sync::mpsc::unbounded_channel::<Value>();
        let server = tokio::spawn(async move {
            let mut edits = 0;
            loop {
                let (stream, _) = listener.accept().await.unwrap();
                let mut reader = BufReader::new(stream);
                let mut line = String::new();
                reader.read_line(&mut line).await.unwrap();
                let call: Value = serde_json::from_str(&line).unwrap();
                seen.send(call.clone()).unwrap();
                let reply = if call["name"] == "file_edit" {
                    edits += 1;
                    if edits == 1 {
                        json!({"id":call["id"],"status":"failed","output":{"kind":"ownership_conflict",
                            "queued_patch":{"request_id":call["arguments"]["request_id"]}}})
                    } else {
                        json!({"id":call["id"],"status":"success","output":{"status":"success",
                            "request_id":call["arguments"]["request_id"],"paths":["docs/a.md"],
                            "rebased":true,"base_changed_paths":["docs/a.md"],
                            "workspace_inputs_sha256":"d2"}})
                    }
                } else if call["arguments"]["action"] != "reservations" {
                    json!({"id":call["id"],"status":"success","output":{"acquired":false}})
                } else {
                    json!({"id":call["id"],"status":"success","output":{"tasks":[{
                        "label":"queued-task-1","owned_by_caller":true,"state":"waiting",
                        "requested":["path:docs/a.md"],"heartbeat":0,"revision":3,"epoch":1}]}})
                };
                let reply = test_rpc_reply(&call, reply);
                reader
                    .get_mut()
                    .write_all(format!("{reply}\n").as_bytes())
                    .await
                    .unwrap();
            }
        });
        recover(&app, false).await.unwrap();
        let first = app.store.background_get(&task_id).await.unwrap().unwrap();
        if denied {
            // Refused at admission: the wait keeps the request alive with a reservation and
            // sends no edit; once granted it reports the edit as not applied.
            assert_eq!(first["status"], "running");
            let mut names = Vec::new();
            while let Ok(call) = requests.try_recv() {
                names.push((call["name"].clone(), call["arguments"]["action"].clone()));
            }
            assert!(
                names.iter().all(|(name, _)| name != "file_edit"),
                "{names:?}"
            );
            assert!(
                names.contains(&(json!("build_work"), json!("reserve"))),
                "{names:?}"
            );
            server.abort();
            continue;
        }
        assert_eq!(
            first["status"], "running",
            "still queued after the first send"
        );
        recover(&app, false).await.unwrap();
        let done = app.store.background_get(&task_id).await.unwrap().unwrap();
        server.abort();
        assert_eq!(done["status"], "completed");
        let output = &done["result"]["output"];
        assert_eq!(output["status"], "claims_granted");
        assert_eq!(output["edit"], "applied");
        assert_eq!(output["receipt"]["rebased"], true);
        assert!(output["message"]
            .as_str()
            .unwrap()
            .contains("Do not apply it again"));
        let mut sent = Vec::new();
        while let Ok(call) = requests.try_recv() {
            if call["name"] == "file_edit" {
                sent.push(call);
            } else {
                // While the edit stays queued the wait also retries the reservation, which
                // takes a claim freed meanwhile.
                assert!(
                    matches!(
                        call["arguments"]["action"].as_str(),
                        Some("reservations" | "reserve")
                    ),
                    "{call}"
                );
            }
        }
        assert_eq!(sent.len(), 2);
        let request_id = webagent_administration::arguments::retry_id(&sid, "edit-pending");
        for call in &sent {
            // The original tool call exactly: same arguments and broker request ID, with a
            // fresh access fingerprint from the file tool's own admission.
            assert_eq!(call["arguments"]["request_id"], request_id);
            assert_eq!(call["arguments"]["path"], "docs/a.md");
            assert_eq!(call["arguments"]["expected_inputs_sha256"], "d1");
            assert!(call["trusted"]["access_fingerprint"].is_string());
        }
    }
}

/// #440: recovery taking back a member's run whose person is refused for a passing reason
/// (the member's account is Pending) keeps it queued and starts counting `refused_since`; once
/// the refusal has lasted past `refused_run_expiry_seconds`, recovery stops it with the plain
/// access-lost text; and a refused run whose access comes back is queued again with no stop.
#[tokio::test]
async fn recovery_keeps_a_passing_refused_run_queued_until_the_expiry() {
    use webagent_access_host_storage::AccessRepositoryStore;
    use webagent_accounts_host::AccountsStore;
    let (_root, app) = fixture().await;
    let account = |name: &'static str| {
        let app = app.clone();
        async move {
            let id = app
                .store
                .create_user_account(name, "fixture-only-password-hash")
                .await
                .unwrap()["user_id"]
                .as_str()
                .unwrap()
                .to_owned();
            app.store
                .update_account_access(&id, 1, crate::access::AccountStatus::Active, "free")
                .await
                .unwrap();
            id
        }
    };
    // The fixture's default agent has a model, so the run is authorized once access is back.
    let member = account("refused_member").await;
    let agent = "shared_default".to_owned();
    // Added the way other tests add a person who can use the default agent (an appointed
    // member), so their message is admitted while the account is active.
    app.store
        .assign_agent_membership(
            "admin",
            &member,
            &agent,
            crate::access::Relationship::Member,
            true,
            0,
        )
        .await
        .unwrap();
    let mut caller = app.clone();
    caller.store = app.store.for_user(&member).await.unwrap();
    let set_member = |status: crate::access::AccountStatus| {
        let (app, member) = (app.clone(), member.clone());
        async move {
            let revision = app.store.account_by_id(&member).await.unwrap().unwrap()
                ["access_revision"]
                .as_u64()
                .unwrap();
            app.store
                .update_account_access(&member, revision, status, "free")
                .await
                .unwrap();
        }
    };
    let Json(session) = create_session(
        State(caller.clone()),
        Json(json!({"client_request_id":uuid(),"agent_id":agent})),
    )
    .await
    .unwrap();
    let sid = session["id"].as_str().unwrap().to_owned();

    // (1) A running run; the member's account turns Pending (a passing refusal); start-up
    // recovery takes the run back: queued, with the refusal's start recorded.
    let id = queued(&caller, &sid).await;
    running(&caller, &id, "refused-one").await;
    set_member(crate::access::AccountStatus::Pending).await;
    recover(&app, true).await.unwrap();
    let waiting = caller.run(&id).await.unwrap();
    assert_eq!(waiting["status"], "queued", "{waiting}");
    assert!(waiting["refused_since"].as_u64().is_some(), "{waiting}");

    // (2) The refusal began longer ago than the expiry (default one day): the next take-back
    // stops the run with the access-lost text.
    let mut old = caller.run(&id).await.unwrap();
    old["refused_since"] = json!(crate::now().saturating_sub(2 * 86_400));
    caller.save(&mut old).await.unwrap();
    running(&caller, &id, "refused-two").await;
    recover(&app, true).await.unwrap();
    let stopped = caller.run(&id).await.unwrap();
    assert_eq!(stopped["status"], "stopped", "{stopped}");
    assert_eq!(
        stopped["error"],
        "You no longer have access to this agent, so this run was stopped."
    );

    // (3) A fresh refused run waits; access comes back; the next take-back queues it with no
    // stop text.
    // The member is active while sending (a pending account cannot send), then turns Pending.
    set_member(crate::access::AccountStatus::Active).await;
    let fresh = queued(&caller, &sid).await;
    running(&caller, &fresh, "refused-three").await;
    set_member(crate::access::AccountStatus::Pending).await;
    recover(&app, true).await.unwrap();
    assert_eq!(caller.run(&fresh).await.unwrap()["status"], "queued");
    set_member(crate::access::AccountStatus::Active).await;
    running(&caller, &fresh, "refused-four").await;
    recover(&app, true).await.unwrap();
    let resumed = caller.run(&fresh).await.unwrap();
    assert_eq!(resumed["status"], "queued", "{resumed}");
    assert!(resumed["error"].is_null(), "{resumed}");
}

/// #432: a member's run on an agent owned by an ordinary account is claimed when the owner is
/// suspended; taking it up again is refused before any step, so nothing reaches the model.
#[tokio::test]
async fn a_suspended_owner_refuses_a_members_claimed_run() {
    use webagent_access_host_storage::AccessRepositoryStore;
    use webagent_accounts_host::AccountsStore;
    let (_root, app) = fixture().await;
    let account = |name: &'static str| {
        let app = app.clone();
        async move {
            let id = app
                .store
                .create_user_account(name, "fixture-only-password-hash")
                .await
                .unwrap()["user_id"]
                .as_str()
                .unwrap()
                .to_owned();
            app.store
                .update_account_access(&id, 1, crate::access::AccountStatus::Active, "free")
                .await
                .unwrap();
            id
        }
    };
    let owner = account("unavailable_owner").await;
    // A Plus owner (a Plus tier with no model policy, as the billing tests add): their plan
    // includes the catalog model the fixture serves.
    {
        use webagent_access_host_storage::AccessPolicyStore;
        app.store
            .save_entitlement_tier(
                crate::access::Tier {
                    id: "plus".into(),
                    revision: 0,
                    model_policy: None,
                    max_sessions: 100,
                    max_active_runs: 9,
                    daily_turns: None,
                    owner_limits: Default::default(),
                },
                0,
            )
            .await
            .unwrap();
    }
    let revision = app.store.account_by_id(&owner).await.unwrap().unwrap()["access_revision"]
        .as_u64()
        .unwrap();
    app.store
        .update_account_access(
            &owner,
            revision,
            crate::access::AccountStatus::Active,
            "plus",
        )
        .await
        .unwrap();
    let member = account("unavailable_member").await;
    let Json(created) = crate::agents_api::create_agent(
        State(app.clone()),
        axum::Extension(json!({"_user_id":owner})),
        Json(crate::agents_api::NewAgent {
            client_request_id: "unavailable-agent-request".into(),
            name: "Unavailable agent".into(),
            description: None,
        }),
    )
    .await
    .unwrap();
    let agent = created["id"].as_str().unwrap().to_owned();
    app.store
        .assign_agent_membership(
            &owner,
            &member,
            &agent,
            crate::access::Relationship::Member,
            true,
            0,
        )
        .await
        .unwrap();
    let mut caller = app.clone();
    caller.store = app.store.for_user(&member).await.unwrap();
    let Json(session) = create_session(
        State(caller.clone()),
        Json(json!({"client_request_id":uuid(),"agent_id":agent})),
    )
    .await
    .unwrap();
    let sid = session["id"].as_str().unwrap().to_owned();
    // The owner's new agent has no model of its own in the fixture, so message admission would
    // refuse it ("can't reply"). The run is queued on the default agent, where the member is
    // appointed, and then moved to this agent's chat: the access checks under test read the
    // run's own agent and chat.
    app.store
        .assign_agent_membership(
            "admin",
            &member,
            "shared_default",
            crate::access::Relationship::Member,
            true,
            0,
        )
        .await
        .unwrap();
    let Json(carrier) = create_session(
        State(caller.clone()),
        Json(json!({"client_request_id":uuid(),"agent_id":"shared_default"})),
    )
    .await
    .unwrap();
    let id = queued(&caller, carrier["id"].as_str().unwrap()).await;
    // Claimed where it was queued (the run's reservation names that chat), then moved.
    running(&caller, &id, "owner-block").await;
    let mut moved = caller.run(&id).await.unwrap();
    moved["agent_id"] = json!(agent);
    moved["session_id"] = json!(sid);
    caller.save(&mut moved).await.unwrap();

    // Control: while the owner is active, the member's access to this agent admits
    // them, so the stop below comes from the suspension alone.
    let active = app.store.live_access(&member, &agent).await.unwrap();
    assert!(active.admitted() && active.blocked.is_none());
    // Between steps: the owner's account is suspended.
    let revision = app.store.account_by_id(&owner).await.unwrap().unwrap()["access_revision"]
        .as_u64()
        .unwrap();
    app.store
        .update_account_access(
            &owner,
            revision,
            crate::access::AccountStatus::Suspended,
            "plus",
        )
        .await
        .unwrap();

    // Taking the claimed run up again is refused before any step: execution resolves the chat
    // first, and the blocked access admits nobody, so nothing reaches the model. (A run already
    // inside its loop meets the same block at its next step check, which stops it with the
    // plain notice; that check reads the same blocked access the dispatch test below drives.)
    let refused = execute_run(
        caller.clone(),
        id.clone(),
        "owner-block".into(),
        CancellationToken::new(),
    )
    .await;
    assert!(refused.is_err());
    let run = caller.run(&id).await.unwrap();
    assert!(run["status"] != "completed", "{run}");
    assert_eq!(run["calls"], json!([]), "{run}");
}

/// #624: the owner is suspended while a member's run is inside its loop, here during its first
/// model call. The run stops with the plain notice, and neither the tool that call asked for nor
/// another model call starts.
#[tokio::test]
async fn a_suspended_owner_stops_a_members_run_inside_its_loop() {
    use crate::access::{AccountStatus, Relationship};
    use crate::agent_storage::AgentStorageStoreExt;
    use crate::model_selection::ModelSelectionStoreExt;
    use model_selection::*;
    use std::collections::{BTreeMap, BTreeSet};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use webagent_access_host_storage::AccessRepositoryStore;
    use webagent_accounts_host::AccountsStore;
    let (_root, mut app) = fixture().await;
    let account = |name: &'static str| {
        let app = app.clone();
        async move {
            let id = app
                .store
                .create_user_account(name, "fixture-only-password-hash")
                .await
                .unwrap()["user_id"]
                .as_str()
                .unwrap()
                .to_owned();
            app.store
                .update_account_access(&id, 1, AccountStatus::Active, "free")
                .await
                .unwrap();
            id
        }
    };
    let owner = account("suspended_inside_owner").await;
    let member = account("suspended_inside_member").await;
    let agent = "agent-inside";
    let pool = crate::agent_storage::open_agent_pool(&app.store.root, agent)
        .await
        .unwrap();
    sqlx::query("INSERT INTO agents(id,name,description,provider,model,status,metadata,revision,created_at,updated_at) VALUES(?,'Inside','','openai_subscription','fixture','active',?,1,0,0)")
        .bind(agent)
        .bind(app.store.seal(&json!({"owner_id":owner})).unwrap())
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;
    app.store.register_agent(agent, &owner).await.unwrap();
    app.store
        .set_agent_membership(&owner, agent, Relationship::Owner, 0)
        .await
        .unwrap();
    app.store
        .assign_agent_membership(&owner, &member, agent, Relationship::Member, true, 0)
        .await
        .unwrap();
    // The owner's own model answers for the agent.
    app.store
        .put_model_credential(
            &owner,
            "credential:inside",
            &json!({"access_token":concat!("fixture", "-", "inside"),"expires_at":now()+3600}),
        )
        .await
        .unwrap();
    let mut catalog = app.store.model_catalog_of(&owner).await.unwrap();
    let revision = catalog.revision;
    let id = || "inside".to_owned();
    catalog.connections.insert(
        id(),
        Connection {
            id: id(),
            owner_id: owner.clone(),
            transport: Transport::OpenaiSubscription,
            credential_ref: "credential:inside".into(),
            allowed_agents: BTreeSet::from([agent.into()]),
            revision: 1,
            revoked: false,
        },
    );
    catalog.entries.insert(
        id(),
        ModelEntry {
            id: id(),
            owner_id: owner.clone(),
            connection_id: id(),
            upstream_model: "fixture".into(),
            display_name: "fixture".into(),
            capabilities: BTreeSet::from(["text".into(), "tools".into()]),
            allowed_agents: BTreeSet::from([agent.into()]),
            bridge_clients: Vec::new(),
            bridge_route: None,
            auto_resume_on_usage_reset: false,
            revision: 1,
        },
    );
    catalog.agent_models.insert(
        agent.into(),
        AgentModels {
            retired_limits: Default::default(),
            efforts: BTreeMap::new(),
            agent_id: agent.into(),
            owner_id: owner.clone(),
            entry_ids: vec![id()],
            revision: 1,
            roles: BTreeMap::from([(ModelRole::Standard, RoleAssignment::new("inside"))]),
            mode_models: Default::default(),
            compaction: BTreeMap::new(),
            aliases: BTreeMap::new(),
        },
    );
    app.store
        .save_model_catalog(&catalog, revision)
        .await
        .unwrap();

    let model_calls = Arc::new(AtomicUsize::new(0));
    let (counted, store, suspended) = (model_calls.clone(), app.store.clone(), owner.clone());
    let mock = Router::new().route(
        "/responses",
        axum::routing::post(move || {
            let (counted, store, owner) = (counted.clone(), store.clone(), suspended.clone());
            async move {
                counted.fetch_add(1, Ordering::SeqCst);
                let account = store.account_by_id(&owner).await.unwrap().unwrap();
                let revision = account["access_revision"].as_u64().unwrap();
                store
                    .update_account_access(&owner, revision, AccountStatus::Suspended, "free")
                    .await
                    .unwrap();
                let event = json!({"type":"response.completed",
                    "response":{"status":"completed","output":[{"type":"function_call",
                        "call_id":"late","name":"load_skill",
                        "arguments":"{\"skill\":\"file_read\"}"}]}});
                (
                    [("content-type", "text/event-stream")],
                    format!("data: {event}\n\n"),
                )
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, mock).await.unwrap();
    });
    app.provider = provider::Provider::for_test(format!("http://{address}/responses"));

    let mut caller = app.clone();
    caller.store = app.store.for_user(&member).await.unwrap();
    let Json(session) = create_session(
        State(caller.clone()),
        Json(json!({"client_request_id":uuid(),"agent_id":agent})),
    )
    .await
    .unwrap();
    let run = queued(&caller, session["id"].as_str().unwrap()).await;
    running(&caller, &run, "inside").await;
    execute_run(
        caller.clone(),
        run.clone(),
        "inside".into(),
        CancellationToken::new(),
    )
    .await
    .unwrap();
    let run = caller.run(&run).await.unwrap();
    assert_eq!(model_calls.load(Ordering::SeqCst), 1, "{run}");
    assert_eq!(run["status"], "stopped", "{run}");
    assert_eq!(run["error"], "This agent is not available right now");
    server.abort();
}

/// #432: a member's run is queued (not yet claimed) on an agent owned by an ordinary account
/// when the owner is suspended; the loop's dispatch pass refuses to start it and ends it
/// "stopped" with the plain "agent not available" notice (not "failed"), giving back its
/// server run place and run slot.
#[tokio::test]
async fn a_suspended_owner_stops_a_members_queued_run_at_dispatch() {
    refused_at_dispatch(false).await;
}

/// #519: the same when the safety check stopped the agent, whose database then cannot say who
/// may use it.
#[tokio::test]
async fn a_stopped_agent_ends_a_members_queued_run_at_dispatch() {
    refused_at_dispatch(true).await;
}

async fn refused_at_dispatch(stopped_by_check: bool) {
    use webagent_access_host_storage::AccessRepositoryStore;
    use webagent_accounts_host::AccountsStore;
    let (_root, app) = fixture().await;
    let account = |name: &'static str| {
        let app = app.clone();
        async move {
            let id = app
                .store
                .create_user_account(name, "fixture-only-password-hash")
                .await
                .unwrap()["user_id"]
                .as_str()
                .unwrap()
                .to_owned();
            app.store
                .update_account_access(&id, 1, crate::access::AccountStatus::Active, "free")
                .await
                .unwrap();
            id
        }
    };
    let owner = account("dispatch_owner").await;
    // A Plus owner (a Plus tier with no model policy, as the billing tests add): their plan
    // includes the catalog model the fixture serves.
    {
        use webagent_access_host_storage::AccessPolicyStore;
        app.store
            .save_entitlement_tier(
                crate::access::Tier {
                    id: "plus".into(),
                    revision: 0,
                    model_policy: None,
                    max_sessions: 100,
                    max_active_runs: 9,
                    daily_turns: None,
                    owner_limits: Default::default(),
                },
                0,
            )
            .await
            .unwrap();
    }
    let revision = app.store.account_by_id(&owner).await.unwrap().unwrap()["access_revision"]
        .as_u64()
        .unwrap();
    app.store
        .update_account_access(
            &owner,
            revision,
            crate::access::AccountStatus::Active,
            "plus",
        )
        .await
        .unwrap();
    let member = account("dispatch_member").await;
    let Json(created) = crate::agents_api::create_agent(
        State(app.clone()),
        axum::Extension(json!({"_user_id":owner})),
        Json(crate::agents_api::NewAgent {
            client_request_id: "dispatch-agent-request".into(),
            name: "Dispatch agent".into(),
            description: None,
        }),
    )
    .await
    .unwrap();
    let agent = created["id"].as_str().unwrap().to_owned();
    app.store
        .assign_agent_membership(
            &owner,
            &member,
            &agent,
            crate::access::Relationship::Member,
            true,
            0,
        )
        .await
        .unwrap();
    let mut caller = app.clone();
    caller.store = app.store.for_user(&member).await.unwrap();
    let Json(session) = create_session(
        State(caller.clone()),
        Json(json!({"client_request_id":uuid(),"agent_id":agent})),
    )
    .await
    .unwrap();
    let sid = session["id"].as_str().unwrap().to_owned();
    // The owner's new agent has no model of its own in the fixture, so message admission would
    // refuse it ("can't reply"). The run is queued on the default agent, where the member is
    // appointed, and then moved to this agent's chat: the access checks under test read the
    // run's own agent and chat.
    app.store
        .assign_agent_membership(
            "admin",
            &member,
            "shared_default",
            crate::access::Relationship::Member,
            true,
            0,
        )
        .await
        .unwrap();
    let Json(carrier) = create_session(
        State(caller.clone()),
        Json(json!({"client_request_id":uuid(),"agent_id":"shared_default"})),
    )
    .await
    .unwrap();
    let id = queued(&caller, carrier["id"].as_str().unwrap()).await;
    let mut moved = caller.run(&id).await.unwrap();
    moved["agent_id"] = json!(agent);
    moved["session_id"] = json!(sid);
    caller.save(&mut moved).await.unwrap();
    // Control: while the owner is active, the member's access to this agent admits
    // them, so the stop below comes from the suspension alone.
    let active = app.store.live_access(&member, &agent).await.unwrap();
    assert!(active.admitted() && active.blocked.is_none());
    let revision = app.store.account_by_id(&owner).await.unwrap().unwrap()["access_revision"]
        .as_u64()
        .unwrap();
    if stopped_by_check {
        app.store.stop_agent(&agent, "fixture").await.unwrap();
    } else {
        app.store
            .update_account_access(
                &owner,
                revision,
                crate::access::AccountStatus::Suspended,
                "plus",
            )
            .await
            .unwrap();
    }

    let slots = app.slots.available_permits();
    let task = tokio::spawn(scheduler(app.clone()));
    let started = std::time::Instant::now();
    while status(&caller.run(&id).await.unwrap()) == "queued" {
        assert!(
            started.elapsed() < Duration::from_secs(15),
            "the dispatch pass did not take the queued run"
        );
        crate::wake::notify(&app).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    app.stop.cancel();
    task.await.unwrap();
    let stopped = caller.run(&id).await.unwrap();
    assert_eq!(stopped["status"], "stopped", "{stopped}");
    assert_eq!(stopped["error"], "This agent is not available right now");
    let places: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM running_runs WHERE run_id=?")
        .bind(&id)
        .fetch_one(&app.store.app_pool)
        .await
        .unwrap();
    assert_eq!(places, 0);
    assert_eq!(app.slots.available_permits(), slots);
}

/// A visitor (a widget guest with a stored Caller membership) of the default agent, which takes
/// visitors, with a provider that counts its calls and answers each with `answer`; with `close`
/// the owner chooses Registered during the call.
async fn visitor_of(
    app: &mut App,
    answer: Value,
    close: bool,
) -> (
    App,
    Arc<std::sync::atomic::AtomicUsize>,
    tokio::task::JoinHandle<()>,
) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use webagent_access_host_storage::{AccessRepositoryStore, AccountsInit};
    use webagent_accounts_host::AccountsStore;
    set_member_access(app, "shared_default", json!({"visitor_access":true})).await;
    app.store.set_registration_policy("open").unwrap();
    let guest = app.store.create_guest_account().await.unwrap();
    let guest = guest["user_id"].as_str().unwrap().to_owned();
    app.store
        .set_agent_membership(
            &guest,
            "shared_default",
            crate::access::Relationship::Caller,
            0,
        )
        .await
        .unwrap();
    let model_calls = Arc::new(AtomicUsize::new(0));
    let (counted, owner) = (model_calls.clone(), app.clone());
    let mock = Router::new().route(
        "/responses",
        axum::routing::post(move || {
            let (counted, owner, answer) = (counted.clone(), owner.clone(), answer.clone());
            async move {
                counted.fetch_add(1, Ordering::SeqCst);
                if close {
                    // The owner chooses Registered while the model is answering.
                    let registered = json!({"visitor_access":false});
                    set_member_access(&owner, "shared_default", registered).await;
                }
                let event = json!({"type":"response.completed",
                    "response":{"status":"completed","output":[answer]}});
                (
                    [("content-type", "text/event-stream")],
                    format!("data: {event}\n\n"),
                )
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, mock).await.unwrap();
    });
    app.provider = provider::Provider::for_test(format!("http://{address}/responses"));
    let mut caller = app.clone();
    caller.store = app.store.for_user(&guest).await.unwrap();
    (caller, model_calls, server)
}

/// Who can use an agent (docs/person-limits.md): the owner chooses Registered while a visitor's
/// reply is running. The run stops at its next step: neither the tool the model asked for nor
/// another model call starts.
#[tokio::test]
async fn choosing_registered_stops_a_visitors_running_reply_at_its_next_step() {
    let (_root, mut app) = fixture().await;
    let call = json!({"type":"function_call","call_id":"late","name":"load_skill",
        "arguments":"{\"skill\":\"file_read\"}"});
    let (caller, model_calls, server) = visitor_of(&mut app, call, true).await;
    let sid = conversation(&caller).await;
    let id = queued(&caller, &sid).await;
    running(&caller, &id, "visitor-inside").await;
    execute_run(
        caller.clone(),
        id.clone(),
        "visitor-inside".into(),
        CancellationToken::new(),
    )
    .await
    .unwrap();
    let run = caller.run(&id).await.unwrap();
    assert_eq!(
        model_calls.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "{run}"
    );
    assert_eq!(run["status"], "stopped", "{run}");
    assert_eq!(run["error"], "Access changed during model call");
    server.abort();
}

/// The same for a visitor's message still waiting in line: under Registered it does not start
/// and reaches no model; recovery puts it back in line, and it is answered when the owner
/// chooses Visitors again.
#[tokio::test]
async fn choosing_registered_holds_a_visitors_waiting_message_until_visitors_again() {
    use std::sync::atomic::Ordering;
    let (_root, mut app) = fixture().await;
    let answer = json!({"type":"message","role":"assistant",
        "content":[{"type":"output_text","text":"Hello visitor"}]});
    let (caller, model_calls, server) = visitor_of(&mut app, answer, false).await;
    let sid = conversation(&caller).await;
    let id = queued(&caller, &sid).await;
    set_member_access(&app, "shared_default", json!({"visitor_access":false})).await;
    let task = tokio::spawn(scheduler(app.clone()));
    let started = std::time::Instant::now();
    while caller.run(&id).await.unwrap()["refused_since"].is_null() {
        assert!(
            started.elapsed() < Duration::from_secs(15),
            "the dispatch pass did not refuse the visitor's waiting run"
        );
        crate::wake::notify(&app).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    // The refused run is out of the dispatcher's hands before it is taken back.
    while !app.active.lock().await.is_empty() {
        assert!(started.elapsed() < Duration::from_secs(15));
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    task.abort();
    let _ = task.await;
    recover(&app, true).await.unwrap();
    let waiting = caller.run(&id).await.unwrap();
    assert_eq!(waiting["status"], "queued", "{waiting}");
    assert!(waiting["refused_since"].as_u64().is_some(), "{waiting}");
    assert_eq!(model_calls.load(Ordering::SeqCst), 0, "{waiting}");
    set_member_access(&app, "shared_default", json!({"visitor_access":true})).await;
    let task = tokio::spawn(scheduler(app.clone()));
    let reopened = std::time::Instant::now();
    while status(&caller.run(&id).await.unwrap()) != "completed" {
        assert!(
            reopened.elapsed() < Duration::from_secs(30),
            "the visitor's message was not answered after Visitors was chosen again: {}",
            caller.run(&id).await.unwrap()
        );
        crate::wake::notify(&app).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    app.stop.cancel();
    task.await.unwrap();
    assert!(model_calls.load(Ordering::SeqCst) >= 1);
    server.abort();
}
