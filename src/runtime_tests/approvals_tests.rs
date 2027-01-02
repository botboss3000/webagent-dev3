//! Runtime acceptance tests: Approvals, saved approvals, tool policy gates, parallel batches and the critical tool guard.
use super::*;
use crate::store::session::ChatSessionStoreExt;
use crate::store::session::FollowupQueueStoreExt;
use crate::store::StoreRootExt;
use webagent_access_host_storage::AccessPolicyStore;
use webagent_access_host_storage::AccessRepositoryStore;
use webagent_access_host_storage::CapabilityStore;
use webagent_actions_host_storage::ActionStore;
use webagent_chat_host_storage::{ArtifactStore, TaskListStore};

#[tokio::test]
#[cfg(feature = "administrator")]
async fn tool_reply_must_match_the_dispatched_request() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::UnixListener;

    let (_root, app) = fixture().await;
    let listener = UnixListener::bind(&app.build_socket).unwrap();
    let worker = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        reader
            .get_mut()
            .write_all(b"{\"id\":\"wrong\",\"status\":\"success\",\"diff\":\"wrong patch\"}\n")
            .await
            .unwrap();
    });
    let result = tools::administrator::workspace_host(
        &app,
        &uuid(),
        "source_review",
        &json!({}),
        None,
        CancellationToken::new(),
    )
    .await;
    assert!(result.is_err());
    worker.await.unwrap();
}

/// "Remember this approval": approving a call with `remember` saves it, and later calls of the
/// tool with the same short arguments run without asking, alone or in a parallel batch, each
/// with an activity row. A Deny or an ineligible call cannot save one.
#[tokio::test]
async fn saved_approval_lets_matching_calls_run_without_asking() {
    use axum::routing::post;
    let (_root, mut app) = fixture().await;
    let _ = settings(State(app.clone()), Json(json!({"model":"pinned-model"})))
        .await
        .unwrap();
    fixture_model(&app, "pinned-model").await;
    enable_ability(&app, "utilities").await;
    set_tool_permission(&app, "get_time", access::Permission::Ask).await;
    let requests = Arc::new(Mutex::new(Vec::<Value>::new()));
    let captured = requests.clone();
    let mock = Router::new().route("/responses", post(|AxumState(requests): AxumState<Arc<Mutex<Vec<Value>>>>, Json(body): Json<Value>| async move {
        let mut requests = requests.lock().await;
        requests.push(body);
        let call = |id: &str| json!({"type":"function_call","call_id":id,"name":"get_time","arguments":"{}"});
        let output = match requests.len() {
            1 => json!([call("first")]),
            2 => json!([call("pair-a"), call("pair-b")]),
            3 => json!([call("single")]),
            _ => json!([{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Done."}]}]),
        };
        let event = json!({"type":"response.completed","response":{"status":"completed","output":output}});
        ([("content-type","text/event-stream")], format!("data: {event}\n\n"))
    })).with_state(captured);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, mock).await.unwrap();
    });
    app.provider = provider::Provider::for_test(format!("http://{address}/responses"));
    let sid = conversation(&app).await;
    assert_eq!(
        session_mode(&app, &sid).await.unwrap()["execution_mode"],
        "ask"
    );
    let id = queued(&app, &sid).await;
    running(&app, &id, "first").await;
    execute_run(
        app.clone(),
        id.clone(),
        "first".into(),
        CancellationToken::new(),
    )
    .await
    .unwrap();
    let waiting = app.run(&id).await.unwrap();
    assert_eq!(waiting["status"], "waiting_approval");
    assert_eq!(waiting["pending"]["name"], "get_time");
    assert_eq!(waiting["pending"]["remember"]["agent_wide"], true);
    let approval_id = waiting["pending"]["id"].as_str().unwrap().to_owned();
    let remember = json!({"match":"values","reach":"chat"});
    for refused in [
        json!({"client_request_id":"deny","decision":"deny","remember":remember}),
        json!({"client_request_id":"shape","decision":"approve","remember":{"match":"values"}}),
    ] {
        assert!(
            approval(State(app.clone()), Path(approval_id.clone()), Json(refused))
                .await
                .is_err()
        );
    }
    let _ = approval(
        State(app.clone()),
        Path(approval_id),
        Json(json!({"client_request_id":"save","decision":"approve","remember":remember})),
    )
    .await
    .unwrap();
    let saved = app
        .store
        .get(&access::saved_approvals::key("shared_default"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(saved["revision"], 1);
    assert_eq!(saved["entries"][0]["tool"], "get_time");
    assert_eq!(saved["entries"][0]["reach"], "chat");
    assert_eq!(saved["entries"][0]["fixed"], json!({}));
    running(&app, &id, "second").await;
    execute_run(
        app.clone(),
        id.clone(),
        "second".into(),
        CancellationToken::new(),
    )
    .await
    .unwrap();
    let done = app.run(&id).await.unwrap();
    assert_eq!(done["status"], "completed", "{done}");
    assert_eq!(requests.lock().await.len(), 4);
    let activity = app
        .store
        .private_run_activity(&sid, &id, 0)
        .await
        .unwrap()
        .to_string();
    assert_eq!(activity.matches("\"saved_approval\"").count(), 3);
    // Activity-only rows never reach the model.
    assert!(!json!(app.store.context(&sid).await.unwrap())
        .to_string()
        .contains("saved_approval"));
    // The ended run added its tool use once: four calls, one approval asked, three saved.
    let agent = done["agent_id"].as_str().unwrap_or("shared_default");
    let counted = app.store.tool_use(agent).await.unwrap();
    assert_eq!(
        counted,
        vec![json!({"tool":"get_time","calls":4,"asked":1,"saved":3,
            "repeats":{"held":0,"low":0,"asked":0,"approved":0,"declined":0,"expired":0},
            "last_used_at":counted[0]["last_used_at"]})]
    );
    assert!(counted[0]["last_used_at"].as_i64().unwrap() > 0);
    server.abort();
    // The same call answers itself for the person's own run, never for an outside agent's.
    let engine = app.engine();
    let access = app
        .store
        .live_access(app.store.current_user_id(), agent)
        .await
        .unwrap();
    let mode = engine.session_mode(&sid).await.unwrap();
    let (_, visibility, state) = engine.ability_controls(&sid).await.unwrap();
    let mut run = done.clone();
    for outside in [Value::Null, json!({"kind":"ask","connection_id":"c"})] {
        run["outside"] = outside.clone();
        let mut pending = json!({"id":"next","call_id":"next","name":"get_time","arguments":{}});
        let answered = engine
            .saved_approval(&access, &run, &mut pending, &mode, &visibility, &state)
            .await
            .unwrap();
        assert_eq!(answered.is_some(), outside.is_null());
        assert_eq!(pending["remember"].is_object(), outside.is_null());
    }
}
/// An outside agent waits for the result of its own run, so the person's message does not move
/// the run aside; its question is stored with the run and settled with the decision, while an
/// ordinary run touches no request row.
#[tokio::test]
async fn an_outside_agents_run_waits_unparked_with_its_question_stored() {
    use std::sync::atomic::{AtomicU64, Ordering};
    use webagent_storage::statement_trace;
    async fn wait(app: &App, outside: Value) -> (String, String) {
        let sid = conversation(app).await;
        let id = queued(app, &sid).await;
        let mut run = app.run(&id).await.unwrap();
        run["outside"] = outside;
        run["phase"] = json!("tools");
        run["status"] = json!("waiting_approval");
        run["calls"] = json!([{"call_id":"c1","name":"file_write","arguments":"{}"}]);
        run["call_index"] = json!(0);
        run["input"] =
            json!([{"type":"function_call","call_id":"c1","name":"file_write","arguments":"{}"}]);
        run["pending"] = json!({"id":format!("approval-{id}"),"name":"file_write","call_id":"c1",
            "arguments":{"path":"a.txt"},"state":"waiting","decision":null});
        app.save(&mut run).await.unwrap();
        (sid, id)
    }
    async fn state(app: &App, id: &str) -> Option<String> {
        sqlx::query_scalar("SELECT state FROM person_requests WHERE run_id=?")
            .bind(id)
            .fetch_optional(&app.store.pool)
            .await
            .unwrap()
    }
    let (_root, app) = fixture().await;
    let counter: &'static AtomicU64 = statement_trace::counter();
    statement_trace::attach_pool_matching(&app.store.pool, counter, "person_requests")
        .await
        .unwrap();
    let (_, ordinary) = wait(&app, Value::Null).await;
    assert_eq!(counter.swap(0, Ordering::Relaxed), 0);
    assert_eq!(state(&app, &ordinary).await, None);
    let outside = json!({"kind":"ask","connection_id":"c","way":"a2a"});
    let (sid, id) = wait(&app, outside).await;
    assert_eq!(state(&app, &id).await.as_deref(), Some("waiting"));
    let entry = json!({"id":"m1","message_id":"user:m1","session_id":sid,
        "agent_id":"shared_default","revision":0,"choice":"steer","status":"pending",
        "review_status":"acceptable","content":"meanwhile","context_content":"meanwhile",
        "attachments":[]});
    app.store
        .followup_submit(&sid, entry, vec![], "m1", "digest", &json!({}))
        .await
        .unwrap();
    requeue_auto_approval(&app, &id).await.unwrap();
    let mut run = app.run(&id).await.unwrap();
    assert!(run["parked"].is_null());
    assert_eq!(run["status"], "waiting_approval");
    run["pending"]["decision"] = json!("deny");
    run["status"] = json!("queued");
    app.save(&mut run).await.unwrap();
    assert_eq!(state(&app, &id).await.as_deref(), Some("denied"));
}

/// Leaving Plan needs the agreed plan: without one the call is refused before any approval
/// card, even inside a multi-call step. With one, "Continue in Ask mode" approves the call
/// with Ask as the target, and the plan is saved as a session artifact.
#[tokio::test]
async fn plan_exit_needs_a_plan_and_can_continue_in_ask_mode() {
    use axum::routing::post;
    let (_root, mut app) = fixture().await;
    let _ = settings(State(app.clone()), Json(json!({"model":"pinned-model"})))
        .await
        .unwrap();
    fixture_model(&app, "pinned-model").await;
    let requests = Arc::new(Mutex::new(Vec::<Value>::new()));
    let captured = requests.clone();
    let mock = Router::new().route("/responses", post(|AxumState(requests): AxumState<Arc<Mutex<Vec<Value>>>>, Json(body): Json<Value>| async move {
        let mut requests = requests.lock().await;
        requests.push(body);
        let plan = json!({"title":"Standup note","goal":"Write a daily note",
            "checklist":[{"label":"Write the note"},{"label":"Schedule it"}]});
        let output = match requests.len() {
            1 => json!([{"type":"function_call","call_id":"load","name":"get_time","arguments":"{}"}]),
            2 => json!([{"type":"function_call","call_id":"noplan","name":"set_execution_mode","arguments":"{\"mode\":\"auto\"}"},
                {"type":"function_call","call_id":"time","name":"get_time","arguments":"{}"}]),
            3 => json!([{"type":"function_call","call_id":"call","name":"set_execution_mode",
                "arguments":json!({"mode":"auto","plan":plan}).to_string()}]),
            _ => json!([{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Executing in Ask mode."}]}]),
        };
        let event = json!({"type":"response.completed","response":{"status":"completed","output":output}});
        ([("content-type","text/event-stream")], format!("data: {event}\n\n"))
    })).with_state(captured);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, mock).await.unwrap();
    });
    app.provider = provider::Provider::for_test(format!("http://{address}/responses"));
    let sid = conversation(&app).await;
    let _ = session_mode_set(
        State(app.clone()),
        Path(sid.clone()),
        Json(SessionModeBody {
            mode: "plan".into(),
            expected_revision: Some(0),
            confirm_write: true,
        }),
    )
    .await
    .unwrap();
    let id = queued(&app, &sid).await;
    running(&app, &id, "first").await;
    execute_run(
        app.clone(),
        id.clone(),
        "first".into(),
        CancellationToken::new(),
    )
    .await
    .unwrap();
    let waiting = app.run(&id).await.unwrap();
    assert_eq!(waiting["status"], "waiting_approval");
    assert_eq!(waiting["pending"]["name"], "set_execution_mode");
    assert_eq!(waiting["pending"]["call_id"], "call");
    assert!(app
        .store
        .base_chat_components(&sid)
        .await
        .unwrap()
        .is_empty());
    let approval_id = waiting["pending"]["id"].as_str().unwrap().to_owned();
    // The Ask alternative only applies to approving the switch.
    assert!(approval(
        State(app.clone()),
        Path(approval_id.clone()),
        Json(json!({"client_request_id":"bad","decision":"deny","alternate_mode":"ask"}))
    )
    .await
    .is_err());
    let _ = approval(
        State(app.clone()),
        Path(approval_id),
        Json(json!({"client_request_id":"ask","decision":"approve","alternate_mode":"ask"})),
    )
    .await
    .unwrap();
    running(&app, &id, "second").await;
    execute_run(
        app.clone(),
        id.clone(),
        "second".into(),
        CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(app.run(&id).await.unwrap()["status"], "completed");
    let mode = session_mode(&app, &sid).await.unwrap();
    assert_eq!(
        (&mode["execution_mode"], &mode["revision"]),
        (&json!("ask"), &json!(2))
    );
    // The plan is a session artifact, not a transcript card, and goes with its session.
    assert!(app
        .store
        .base_chat_components(&sid)
        .await
        .unwrap()
        .is_empty());
    let artifacts = app.store.session_artifacts(&sid).await.unwrap();
    assert_eq!(artifacts.len(), 1);
    assert_eq!(
        (
            &artifacts[0]["id"],
            &artifacts[0]["kind"],
            &artifacts[0]["title"]
        ),
        (&json!("plan-1"), &json!("plan"), &json!("Standup note"))
    );
    assert_eq!(artifacts[0]["sections"][0]["value"], "Write a daily note");
    // The approved plan's checklist became the session task list's first section.
    let tasks = app
        .store
        .get(&format!("base_tasks:{sid}"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(tasks["list"]["sections"][0]["origin"], "user");
    assert_eq!(tasks["list"]["sections"][0]["plan"], true);
    assert_eq!(tasks["list"]["sections"][0]["plan_id"], "plan-1");
    let requests = requests.lock().await;
    // The final reply left the plan's steps open and named no blocker, so it was reminded
    // twice before the turn ended (docs/task-progress.md). Each reminder is a task_list_read
    // row in that call's history; per-step guidance follows it.
    assert_eq!(requests.len(), 6);
    let last = |n: usize| requests[n]["input"].to_string();
    assert!(last(4).contains("Reminder 1 of 2"), "{}", last(4));
    assert!(last(5).contains("Reminder 2 of 2"), "{}", last(5));
    let output = |n: usize, call: &str| {
        requests[n]["input"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["type"] == "function_call_output" && v["call_id"] == call)
            .map(|v| v["output"].as_str().unwrap().to_owned())
            .unwrap()
    };
    assert!(output(2, "noplan").contains("plan_required"));
    assert!(
        output(3, "call").contains("chose Ask mode"),
        "{}",
        output(3, "call")
    );
    assert!(
        output(3, "call").contains("task_list"),
        "{}",
        output(3, "call")
    );
    drop(requests);
    app.store.delete_agent_session(&sid).await.unwrap();
    assert!(app.store.session_artifacts(&sid).await.unwrap().is_empty());
    server.abort();
}

#[tokio::test]
async fn agent_loop_gates_tool_and_denial_continues_without_worker() {
    use axum::routing::post;
    let (_root, mut app) = fixture().await;
    assert_eq!(
        settings(State(app.clone()), Json(json!({"model":"pinned-model"})))
            .await
            .unwrap()
            .0["provider"],
        "openai_subscription"
    );
    fixture_model(&app, "pinned-model").await;
    let requests = Arc::new(Mutex::new(Vec::<Value>::new()));
    let captured = requests.clone();
    let mock = Router::new().route("/responses", post(|AxumState(requests): AxumState<Arc<Mutex<Vec<Value>>>>, Json(body): Json<Value>| async move {
        let mut requests = requests.lock().await;
        requests.push(body);
        let output = if requests.len() == 1 {
            json!([{"type":"function_call","call_id":"call","name":"shell","arguments":"{\"command\":\"printf hello\"}"}])
        } else {
            json!([{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Action denied."}]}])
        };
        let event = json!({"type":"response.completed","response":{"status":"completed","output":output}});
        ([("content-type","text/event-stream")], format!("data: {event}\n\n"))
    })).with_state(captured);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, mock).await.unwrap();
    });
    app.provider = provider::Provider::for_test(format!("http://{address}/responses"));
    let sid = conversation(&app).await;
    let _ = session_mode_set(
        State(app.clone()),
        Path(sid.clone()),
        Json(SessionModeBody {
            mode: "ask".into(),
            expected_revision: Some(
                session_mode(&app, &sid).await.unwrap()["revision"]
                    .as_u64()
                    .unwrap(),
            ),
            confirm_write: true,
        }),
    )
    .await
    .unwrap();
    activate_codebase(&app, &sid).await;
    // The shell tool is denied by default; this journey needs one that waits for approval.
    set_tool_permission(&app, "shell", access::Permission::Ask).await;
    let id = queued(&app, &sid).await;
    let mut run = app.run(&id).await.unwrap();
    run["loaded_abilities"] = json!(["codebase_admin"]);
    app.save(&mut run).await.unwrap();
    running(&app, &id, "first").await;
    execute_run(
        app.clone(),
        id.clone(),
        "first".into(),
        CancellationToken::new(),
    )
    .await
    .unwrap();
    let waiting = app.run(&id).await.unwrap();
    assert_eq!(waiting["status"], "waiting_approval");
    assert_eq!(waiting["provider_selection"]["model"], "pinned-model");
    assert_eq!(waiting["pending"]["arguments"]["command"], "printf hello");
    let approval_id = waiting["pending"]["id"].as_str().unwrap().to_owned();
    assert_eq!(
        approval(
            State(app.clone()),
            Path(approval_id),
            Json(json!({"client_request_id":"deny","decision":"deny"}))
        )
        .await
        .unwrap()
        .0["status"],
        "queued"
    );
    running(&app, &id, "second").await;
    execute_run(
        app.clone(),
        id.clone(),
        "second".into(),
        CancellationToken::new(),
    )
    .await
    .unwrap();
    let completed = app.run(&id).await.unwrap();
    assert_eq!(completed["status"], "completed");
    let pre_tool = &completed["workflow"]["receipts"]["pre_tool"];
    let tool_result = &completed["workflow"]["receipts"]["tool_result"];
    assert_eq!(pre_tool["result"]["decision"], "reject");
    assert_eq!(tool_result["result"]["decision"], "reject");
    assert_eq!(pre_tool["generation"], "second");
    assert_eq!(tool_result["generation"], pre_tool["generation"]);
    assert_eq!(tool_result["policy_revision"], pre_tool["policy_revision"]);
    let requests = requests.lock().await;
    assert_eq!(requests.len(), 2);
    assert!(requests
        .iter()
        .all(|request| request["model"] == "pinned-model"));
    assert_eq!(
        settings(
            State(app.clone()),
            Json(json!({"model":"replacement-model","provider":"openai_subscription"}))
        )
        .await
        .unwrap()
        .0["model"],
        "replacement-model"
    );
    fixture_model(&app, "replacement-model").await;
    let next_sid = conversation(&app).await;
    let next_id = queued(&app, &next_sid).await;
    assert_eq!(
        app.run(&next_id).await.unwrap()["provider_selection"]["model"],
        "replacement-model"
    );
    let tool_output = requests[1]["input"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["type"] == "function_call_output" && !mode_entry(v))
        .unwrap();
    assert_eq!(tool_output["call_id"], "call");
    assert!(tool_output["output"].as_str().unwrap().contains("denied"));
    server.abort();
}

#[tokio::test]
async fn prompt_slot_tool_in_auto_writes_once_without_approval() {
    use axum::routing::post;

    let (_root, mut app) = fixture().await;
    let args = json!({"action":"put","slot_name":"coding","content":"Use checked patches.","expected_revision":0});
    let call = json!({"type":"function_call","call_id":"slot-call",
        "name":"prompt_slot_write","arguments":args.to_string()});
    let requests = Arc::new(Mutex::new(Vec::<Value>::new()));
    let captured = requests.clone();
    let mock = Router::new().route(
        "/responses",
        post(move |Json(body): Json<Value>| {
            let requests = captured.clone();
            let call = call.clone();
            async move {
                let mut requests = requests.lock().await;
                requests.push(body);
                let output = if requests.len() == 1 {
                    json!([call])
                } else {
                    json!([{"type":"message","role":"assistant",
                        "content":[{"type":"output_text","text":"Slot updated."}]}])
                };
                let event = json!({"type":"response.completed",
                    "response":{"status":"completed","output":output}});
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
    let sid = conversation(&app).await;
    let _ = session_mode_set(
        State(app.clone()),
        Path(sid.clone()),
        Json(SessionModeBody {
            mode: "auto".into(),
            expected_revision: Some(
                session_mode(&app, &sid).await.unwrap()["revision"]
                    .as_u64()
                    .unwrap(),
            ),
            confirm_write: true,
        }),
    )
    .await
    .unwrap();
    activate_codebase(&app, &sid).await;
    let id = queued(&app, &sid).await;
    let mut run = app.run(&id).await.unwrap();
    run["loaded_abilities"] = json!(["codebase_admin"]);
    app.save(&mut run).await.unwrap();
    running(&app, &id, "slot-first").await;
    execute_run(
        app.clone(),
        id.clone(),
        "slot-first".into(),
        CancellationToken::new(),
    )
    .await
    .unwrap();
    // Auto crosses the policy's Ask threshold without a per-tool decision.
    assert_eq!(app.run(&id).await.unwrap()["status"], "completed");
    let slot = app.store.get_prompt_slot("coding").await.unwrap().unwrap();
    assert_eq!(slot["content"], "Use checked patches.");
    assert_eq!(slot["revision"], 1);
    let requests = requests.lock().await;
    assert_eq!(requests.len(), 2);
    let output = requests[1]["input"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["type"] == "function_call_output" && !mode_entry(item))
        .unwrap();
    let result: Value = serde_json::from_str(output["output"].as_str().unwrap()).unwrap();
    assert_eq!(result["status"], "success");
    assert_eq!(result["output"]["slot"]["revision"], 1);
    server.abort();
}

#[tokio::test]
async fn task_gate_files_the_request_before_the_first_change_without_an_extra_call() {
    use axum::routing::post;

    let (_root, mut app) = fixture().await;
    set_task_gate(&app, true).await;
    let args = json!({"action":"put","slot_name":"coding","content":"Use checked patches.","expected_revision":0});
    let call = json!({"type":"function_call","call_id":"slot-call",
        "name":"prompt_slot_write","arguments":args.to_string()});
    let requests = Arc::new(Mutex::new(Vec::<Value>::new()));
    let captured = requests.clone();
    let mock = Router::new().route(
        "/responses",
        post(move |Json(body): Json<Value>| {
            let requests = captured.clone();
            let call = call.clone();
            async move {
                let mut requests = requests.lock().await;
                requests.push(body);
                let output = if requests.len() == 1 {
                    json!([call])
                } else {
                    json!([{"type":"message","role":"assistant",
                        "content":[{"type":"output_text","text":"Slot updated."}]}])
                };
                let event = json!({"type":"response.completed",
                    "response":{"status":"completed","output":output}});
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
    let sid = conversation(&app).await;
    let _ = session_mode_set(
        State(app.clone()),
        Path(sid.clone()),
        Json(SessionModeBody {
            mode: "auto".into(),
            expected_revision: Some(
                session_mode(&app, &sid).await.unwrap()["revision"]
                    .as_u64()
                    .unwrap(),
            ),
            confirm_write: true,
        }),
    )
    .await
    .unwrap();
    activate_codebase(&app, &sid).await;
    let id = queued(&app, &sid).await;
    // Fixtures do not count messages as requests; count this one as the app would.
    let mut tx = app.store.pool.begin().await.unwrap();
    app.store
        .record_task_request(&mut tx, &sid, &format!("user:{id}"), "hello")
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let mut run = app.run(&id).await.unwrap();
    run["loaded_abilities"] = json!(["codebase_admin"]);
    app.save(&mut run).await.unwrap();
    running(&app, &id, "slot-first").await;
    execute_run(
        app.clone(),
        id.clone(),
        "slot-first".into(),
        CancellationToken::new(),
    )
    .await
    .unwrap();
    // Auto crosses the policy's Ask threshold without a per-tool decision.
    assert_eq!(app.run(&id).await.unwrap()["status"], "completed");
    let slot = app.store.get_prompt_slot("coding").await.unwrap().unwrap();
    assert_eq!(slot["content"], "Use checked patches.");
    assert_eq!(slot["revision"], 1);
    // The change ran: with no section open the gate opened one citing the user's message,
    // with no steps, and the turn cost no call beyond the tool call and the reply.
    let document = app.store.task_list_current(&sid).await.unwrap().unwrap();
    let section = &document["list"]["sections"][0];
    assert_eq!(section["requests"], json!(["u1"]));
    assert_eq!(section["title"], "hello");
    assert_eq!(section["steps"], json!([]));
    // The reply closed it: it had no unfinished step.
    assert_eq!(section["status"], "done");
    let requests = requests.lock().await;
    assert_eq!(requests.len(), 2);
    // The second call carries the filing as a delivered list change.
    assert!(
        requests[1]["input"].to_string().contains("The app filed"),
        "the filing reaches the agent"
    );
    let output = requests[1]["input"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["type"] == "function_call_output" && !mode_entry(item))
        .unwrap();
    let result: Value = serde_json::from_str(output["output"].as_str().unwrap()).unwrap();
    assert_eq!(result["status"], "success");
    assert_eq!(result["output"]["slot"]["revision"], 1);
    server.abort();
}

#[tokio::test]
/// A settings change leaves a waiting approval open (user decision 2026-12-11): the approval
/// takes the current revisions when it is given, and dispatch decides the call against the
/// current settings and access.
async fn ability_changes_keep_waiting_approvals_open_for_both_scopes() {
    use axum::http::Method;
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let cookie = ability_auth(&app).await;
    let level_uri = "/api/v3/agents/shared_default/capability-levels/operator";
    let session_uri = format!("/api/v3/sessions/{sid}/abilities/codebase_admin");
    let levels = app.store.capability_levels("shared_default").await.unwrap();
    let mut operator = levels.levels["operator"].clone();
    operator.ability_exposure.insert(
        "codebase_admin".into(),
        crate::access::capabilities::Exposure::OnRequest,
    );
    let (status, _) = ability_request(
        &app,
        Method::PUT,
        level_uri,
        Some(json!({
            "expected_revision": levels.revision,
            "level": serde_json::to_value(&operator).unwrap(),
        })),
        Some(&cookie),
        Some("ability-fixture"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (mode_revision, visibility, state) = ability_controls(&app, &sid).await.unwrap();
    let old_access = app
        .store
        .live_access("admin", "shared_default")
        .await
        .unwrap()
        .revision;
    let rid = queued(&app, &sid).await;
    let args = json!({"path":"notes.txt","content":"test"});
    let mut run = app.run(&rid).await.unwrap();
    run["status"] = json!("waiting_approval");
    run["phase"] = json!("tools");
    run["calls"] = json!([{"type":"function_call","call_id":"test-call",
        "name":"file_write","arguments":args.to_string()}]);
    run["pending"] = json!({"id":"old-visibility-approval","name":"file_write",
        "arguments":args,"call_id":"test-call","digest":digest(&args),
        "access_revision":old_access,"mode_revision":mode_revision,
        "visibility_revision":visibility["revision"],
        "ability_state_revision":state["revision"],"state":"waiting","decision":null});
    app.save(&mut run).await.unwrap();
    let levels = app.store.capability_levels("shared_default").await.unwrap();
    let mut operator = levels.levels["operator"].clone();
    operator.ability_exposure.insert(
        "codebase_admin".into(),
        crate::access::capabilities::Exposure::Loaded,
    );
    let (status, _) = ability_request(
        &app,
        Method::PUT,
        level_uri,
        Some(json!({
            "expected_revision": levels.revision,
            "level": serde_json::to_value(&operator).unwrap(),
        })),
        Some(&cookie),
        Some("ability-fixture"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let new_access = app
        .store
        .live_access("admin", "shared_default")
        .await
        .unwrap()
        .revision;
    assert_eq!(new_access.agent, old_access.agent + 1);
    assert_eq!(new_access.capability_level, old_access.capability_level + 1);
    assert_eq!(app.run(&rid).await.unwrap()["status"], "waiting_approval");
    let _accepted = approval(
        State(app.clone()),
        Path("old-visibility-approval".into()),
        Json(json!({"client_request_id":uuid(),"decision":"approve"})),
    )
    .await
    .expect("an approval given after a settings change is accepted");
    let approved = app.run(&rid).await.unwrap();
    assert_eq!(
        approved["pending"]["access_revision"],
        serde_json::to_value(&new_access).unwrap(),
        "{approved}"
    );

    let (status, _) = ability_request(
        &app,
        Method::PUT,
        &session_uri,
        Some(json!({"state":"active","expected_revision":0})),
        Some(&cookie),
        Some("ability-fixture"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let mut run = app.run(&rid).await.unwrap();
    run["status"] = json!("waiting_approval");
    run["pending"]["id"] = json!("old-session-approval");
    run["pending"]["state"] = json!("waiting");
    run["pending"]["decision"] = Value::Null;
    run["pending"]["visibility_revision"] = json!(2);
    run["pending"]["ability_state_revision"] = json!(1);
    app.save(&mut run).await.unwrap();
    let (status, _) = ability_request(
        &app,
        Method::PUT,
        &session_uri,
        Some(json!({"state":"suppressed","expected_revision":1})),
        Some(&cookie),
        Some("ability-fixture"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(app.run(&rid).await.unwrap()["status"], "waiting_approval");
    let _accepted = approval(
        State(app.clone()),
        Path("old-session-approval".into()),
        Json(json!({"client_request_id":uuid(),"decision":"approve"})),
    )
    .await
    .expect("an approval given after a session ability change is accepted");
    assert_eq!(
        app.run(&rid).await.unwrap()["pending"]["ability_state_revision"],
        2
    );
}

#[tokio::test]
async fn phase3_http_tier_tools_and_agent_disable_reject_stale_approval() {
    let (_root, app) = fixture().await;
    let account = app
        .store
        .create_user_account("phase3_tier", "fixture-only-password-hash")
        .await
        .unwrap();
    let user_id = account["user_id"].as_str().unwrap().to_owned();
    app.store
        .update_account_access(&user_id, 1, access::AccountStatus::Active, "free")
        .await
        .unwrap();
    app.store
        .set_agent_membership(&user_id, "shared_default", access::Relationship::Member, 0)
        .await
        .unwrap();
    let admin_token = crate::runtime_tests::new_cookie();
    let user_token = crate::runtime_tests::new_cookie();
    let admin_generation =
        app.store.account_by_id("admin").await.unwrap().unwrap()["generation"].clone();
    let user_generation =
        app.store.account_by_id(&user_id).await.unwrap().unwrap()["generation"].clone();
    app.store.put_account_doc(&format!("auth:{}",digest(&json!(admin_token))),
        &json!({"user_id":"admin","generation":admin_generation,"csrf":"admin-csrf","expires":now()+3600})).await.unwrap();
    app.store.put_account_doc(&format!("auth:{}",digest(&json!(user_token))),
        &json!({"user_id":user_id,"generation":user_generation,"csrf":"user-csrf","expires":now()+3600})).await.unwrap();
    let request = |token: &str, csrf: &str, method: &str, path: &str, body: Value| {
        Request::builder()
            .method(method)
            .uri(path)
            .header("content-type", "application/json")
            .header("cookie", format!("v3_session={token}"))
            .header("x-csrf-token", csrf)
            .body(Body::from(body.to_string()))
            .unwrap()
    };
    let response = router(app.clone())
        .oneshot(request(
            &user_token,
            "user-csrf",
            "POST",
            "/api/v3/sessions",
            json!({"client_request_id":"tier-session"}),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let session: Value = serde_json::from_slice(
        &axum::body::to_bytes(response.into_body(), 65536)
            .await
            .unwrap(),
    )
    .unwrap();
    let sid = session["id"].as_str().unwrap();
    let message_path = format!("/api/v3/sessions/{sid}/messages");
    // Models follow the agent owner's tier (here the administrator's), not the caller's: the
    // refused side is `plus_tier_tests::the_owners_tier_decides_which_models_run_on_its_agent…`.
    let response = router(app.clone())
        .oneshot(request(
            &admin_token,
            "admin-csrf",
            "PUT",
            "/api/v3/admin/access/tiers/free",
            json!({"expected_revision":1,"tier":{"id":"free","revision":1,
            "max_sessions":10,"max_active_runs":2}}),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let access = app
        .store
        .live_access(&user_id, "shared_default")
        .await
        .unwrap();
    // Administrator abilities need an administrator caller, whatever the agent grants.
    for (name, _is_read) in [("file_read", true), ("file_write", false), ("shell", false)] {
        let decision =
            access.tool_decision_for_abilities(name, &["codebase_admin".into()], true, true);
        assert_eq!(decision.permission, access::Permission::Off, "{name}");
        // Hidden from non-administrators rather than offered with a tier error.
        assert_eq!(decision.reason, access::Reason::CallerDenied, "{name}");
    }
    let host = access.tool_decision("build_work", true, true);
    assert_eq!(host.permission, access::Permission::Off);
    assert_eq!(host.reason, access::Reason::CallerDenied);
    // The runtime refuses every Administrator tool to a non-administrator, whatever the
    // tier grants above.
    for name in ["file_read", "file_write", "shell", "terminal_open"] {
        let decision = live_tool_decision(&app, &access, name, &json!({}), &json!({}), &json!({}));
        assert_eq!(decision.permission, access::Permission::Off, "{name}");
        assert_eq!(decision.reason, access::Reason::CallerDenied, "{name}");
    }
    let user_generation =
        app.store.account_by_id(&user_id).await.unwrap().unwrap()["generation"].clone();
    app.store
        .put_account_doc(
            &format!("auth:{}", digest(&json!(user_token))),
            &json!({"user_id":user_id,"generation":user_generation,
            "csrf":"user-csrf","expires":now()+3600}),
        )
        .await
        .unwrap();
    let response = router(app.clone())
        .oneshot(request(
            &user_token,
            "user-csrf",
            "POST",
            &message_path,
            json!({"client_message_id":"accepted","text":"hello"}),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::ACCEPTED);
    let accepted: Value = serde_json::from_slice(
        &axum::body::to_bytes(response.into_body(), 65536)
            .await
            .unwrap(),
    )
    .unwrap();
    let run_id = accepted["run_id"].as_str().unwrap();
    let mut user_app = app.clone();
    user_app.store = app.store.for_user(&user_id).await.unwrap();
    let mut run = user_app.run(run_id).await.unwrap();
    let args = json!({"path":"notes.txt","content":"test"});
    run["status"] = json!("waiting_approval");
    run["phase"] = json!("tools");
    run["calls"] = json!([{"type":"function_call","call_id":"c",
        "name":"file_write","arguments":args.to_string()}]);
    run["pending"] = json!({"id":"tier-stale-approval","name":"file_write","arguments":args,
        "digest":digest(&args),"call_id":"c","state":"waiting","decision":null,
        "access_revision":access.revision,"mode_revision":0,
        "visibility_revision":0,"ability_state_revision":0});
    user_app.save(&mut run).await.unwrap();
    let status = crate::agents_api::status_value(&app.store, "shared_default")
        .await
        .unwrap();
    let response = router(app.clone())
        .oneshot(request(
            &admin_token,
            "admin-csrf",
            "PUT",
            "/api/v3/admin/access/agents/shared_default/status",
            json!({"expected_revision":status["revision"],"status":"disabled"}),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(user_app.run(run_id).await.unwrap()["status"], "stopped");
    let response = router(app.clone())
        .oneshot(request(
            &user_token,
            "user-csrf",
            "POST",
            "/api/v3/approvals/tier-stale-approval/decision",
            json!({"client_request_id":"stale","decision":"approve"}),
        ))
        .await
        .unwrap();
    assert_ne!(response.status(), StatusCode::OK);
    // A disabled agent refuses the full snapshot and the open-time summary alike.
    for path in [
        format!("/api/v3/sessions/{sid}"),
        format!("/api/v3/sessions/{sid}?view=summary"),
    ] {
        assert_eq!(
            router(app.clone())
                .oneshot(request(&user_token, "user-csrf", "GET", &path, Value::Null))
                .await
                .unwrap()
                .status(),
            StatusCode::FORBIDDEN,
            "{path}"
        );
    }
}

#[tokio::test]
async fn parallel_batch_overlaps_reads_denies_write_by_policy_and_preserves_result_order() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::UnixListener;
    let (_root, app) = fixture().await;
    set_tool_permission(&app, "file_write", access::Permission::Off).await;
    let mut visibility = app.store.agent_abilities().await.unwrap();
    let revision = visibility["revision"].as_u64().unwrap();
    visibility["tool_execution"] = json!({"file_list":{
        "mode":"foreground","max_concurrency":2}});
    visibility["revision"] = json!(revision + 1);
    app.store
        .save_agent_abilities(&visibility, revision)
        .await
        .unwrap();
    let sid = conversation(&app).await;
    activate_codebase(&app, &sid).await;
    let id = queued(&app, &sid).await;
    let mut run = app.run(&id).await.unwrap();
    run["phase"] = json!("tools");
    run["loaded_abilities"] = json!(["codebase_admin"]);
    run["calls"] = json!([
        {"type":"function_call","call_id":"read-one","name":"file_list","arguments":"{\"path\":\"one\"}"},
        {"type":"function_call","call_id":"read-two","name":"file_list","arguments":"{\"path\":\"two\"}"},
        {"type":"function_call","call_id":"write-rejected","name":"file_write","arguments":"{\"path\":\"x\",\"content\":\"y\"}"}
    ]);
    for call in run["calls"].as_array().unwrap().clone() {
        run["input"].as_array_mut().unwrap().push(call);
    }
    app.save(&mut run).await.unwrap();
    running(&app, &id, "batch-generation").await;
    let listener = UnixListener::bind(&app.tool_socket).unwrap();
    // Neither connection gets a reply until both arrive: serial dispatch times out.
    let worker = tokio::spawn(async move {
        let (first, _) = listener.accept().await.unwrap();
        let (second, _) = listener.accept().await.unwrap();
        let mut requests = Vec::new();
        for stream in [first, second] {
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            reader.read_line(&mut line).await.unwrap();
            requests.push((reader, serde_json::from_str::<Value>(&line).unwrap()));
        }
        for (mut reader, request) in requests.into_iter().rev() {
            let reply = json!({"id":request["id"],"status":"success",
                "output":{"path":request["arguments"]["path"]}});
            let reply = test_rpc_reply(&request, reply);
            reader
                .get_mut()
                .write_all(format!("{reply}\n").as_bytes())
                .await
                .unwrap();
        }
    });
    let policy = current_workflow_policy(&app).await.unwrap();
    let access = app
        .store
        .live_access(app.store.current_user_id(), "shared_default")
        .await
        .unwrap();
    let guard = app.gate.lock().await;
    // Hang guard only: the assertions check dispatch order, so a generous bound
    // absorbs build-server load without hiding a stalled batch.
    tokio::time::timeout(
        TEST_TIMEOUT,
        parallel_batch::execute_parallel_batch(
            &app,
            &id,
            "batch-generation",
            &CancellationToken::new(),
            &policy,
            &access,
            app.run(&id).await.unwrap(),
            guard,
        ),
    )
    .await
    .unwrap()
    .unwrap();
    worker.await.unwrap();
    let after = app.run(&id).await.unwrap();
    assert_eq!(after["batch"][0]["state"], "done");
    assert_eq!(after["batch"][1]["state"], "done");
    assert_eq!(after["batch"][2]["result"]["status"], "denied");
    let guard = app.gate.lock().await;
    parallel_batch::execute_parallel_batch(
        &app,
        &id,
        "batch-generation",
        &CancellationToken::new(),
        &policy,
        &access,
        after,
        guard,
    )
    .await
    .unwrap();
    let finished = app.run(&id).await.unwrap();
    assert_eq!(finished["phase"], "model");
    assert_eq!(finished["call_index"], 3);
    let outputs = finished["input"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| item["type"] == "function_call_output")
        .map(|item| item["call_id"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(outputs, vec!["read-one", "read-two", "write-rejected"]);
    let history = app.store.context(&sid).await.unwrap();
    assert_eq!(
        history
            .iter()
            .filter(|item| item["type"] == "function_call_output")
            .count(),
        3
    );
}

#[tokio::test]
async fn parallel_batch_rejects_duplicate_provider_call_ids_before_dispatch() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let id = queued(&app, &sid).await;
    let mut run = app.run(&id).await.unwrap();
    run["phase"] = json!("tools");
    run["calls"] = json!([
        {"type":"function_call","call_id":"duplicate","name":"file_list","arguments":"{}"},
        {"type":"function_call","call_id":"duplicate","name":"file_list","arguments":"{}"}
    ]);
    app.save(&mut run).await.unwrap();
    running(&app, &id, "batch-duplicate").await;
    let policy = current_workflow_policy(&app).await.unwrap();
    let access = app
        .store
        .live_access(app.store.current_user_id(), "shared_default")
        .await
        .unwrap();
    let guard = app.gate.lock().await;
    parallel_batch::execute_parallel_batch(
        &app,
        &id,
        "batch-duplicate",
        &CancellationToken::new(),
        &policy,
        &access,
        app.run(&id).await.unwrap(),
        guard,
    )
    .await
    .unwrap();
    let failed = app.run(&id).await.unwrap();
    assert_eq!(failed["status"], "failed");
    assert!(failed["error"].as_str().unwrap().contains("duplicate"));
}
#[tokio::test]
async fn parallel_writes_need_independent_approvals_and_return_uncertain_call_to_agent() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::UnixListener;
    let (_root, app) = fixture().await;
    let mut config = loop_runtime::Config::read(&app.runtime_path).unwrap();
    config
        .tools
        .parallel_modes
        .insert("file_write".into(), "concurrent".into());
    config.persist(&app.runtime_path).unwrap();
    let sid = conversation(&app).await;
    let _ = session_mode_set(
        State(app.clone()),
        Path(sid.clone()),
        Json(SessionModeBody {
            mode: "ask".into(),
            expected_revision: Some(
                session_mode(&app, &sid).await.unwrap()["revision"]
                    .as_u64()
                    .unwrap(),
            ),
            confirm_write: true,
        }),
    )
    .await
    .unwrap();
    activate_codebase(&app, &sid).await;
    let id = queued(&app, &sid).await;
    let mut run = app.run(&id).await.unwrap();
    run["phase"] = json!("tools");
    run["loaded_abilities"] = json!(["codebase_admin"]);
    run["calls"] = json!([
        {"type":"function_call","call_id":"write-one","name":"file_write",
            "arguments":"{\"path\":\"/workspaces/parallel-approval/one\",\"content\":\"first\"}"},
        {"type":"function_call","call_id":"write-two","name":"file_write",
            "arguments":"{\"path\":\"/workspaces/parallel-approval/two\",\"content\":\"second\"}"}
    ]);
    for call in run["calls"].as_array().unwrap().clone() {
        run["input"].as_array_mut().unwrap().push(call);
    }
    app.save(&mut run).await.unwrap();
    let policy = current_workflow_policy(&app).await.unwrap();
    let access = app
        .store
        .live_access(app.store.current_user_id(), "shared_default")
        .await
        .unwrap();
    let listener = UnixListener::bind(&app.tool_socket).unwrap();
    let worker = tokio::spawn(async move {
        for _ in 0..2 {
            let (stream, _) = listener.accept().await.unwrap();
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            reader.read_line(&mut line).await.unwrap();
            let request: Value = serde_json::from_str(&line).unwrap();
            let status = if request["arguments"]["path"] == "/workspaces/parallel-approval/two" {
                "uncertain"
            } else {
                "success"
            };
            let reply = json!({"id":request["id"],"status":status,
                "output":{"path":request["arguments"]["path"]}});
            let reply = test_rpc_reply(&request, reply);
            reader
                .get_mut()
                .write_all(format!("{reply}\n").as_bytes())
                .await
                .unwrap();
        }
    });
    running(&app, &id, "first").await;
    for generation in ["first", "second"] {
        let guard = app.gate.lock().await;
        parallel_batch::execute_parallel_batch(
            &app,
            &id,
            generation,
            &CancellationToken::new(),
            &policy,
            &access,
            app.run(&id).await.unwrap(),
            guard,
        )
        .await
        .unwrap();
        let waiting = app.run(&id).await.unwrap();
        assert_eq!(waiting["status"], "waiting_approval");
        if generation == "second" {
            assert_eq!(waiting["batch"][0]["state"], "done");
            assert_eq!(waiting["batch"][0]["result"]["status"], "success");
            assert_eq!(waiting["batch"][0]["pending"]["human_approved"], true);
            assert_eq!(waiting["batch"][1]["state"], "waiting");
        }
        let approval_id = waiting["pending"]["id"].as_str().unwrap().to_owned();
        let _ = approval(
            State(app.clone()),
            Path(approval_id),
            Json(json!({
                "client_request_id":format!("approve-{generation}"),"decision":"approve"
            })),
        )
        .await
        .unwrap();
        if generation == "first" {
            running(&app, &id, "second").await;
        }
    }
    running(&app, &id, "third").await;
    let guard = app.gate.lock().await;
    tokio::time::timeout(
        TEST_TIMEOUT,
        parallel_batch::execute_parallel_batch(
            &app,
            &id,
            "third",
            &CancellationToken::new(),
            &policy,
            &access,
            app.run(&id).await.unwrap(),
            guard,
        ),
    )
    .await
    .unwrap()
    .unwrap();
    tokio::time::timeout(TEST_TIMEOUT, worker)
        .await
        .expect("Fake worker did not receive both approved workspace writes")
        .unwrap();
    // The uncertain write settles as its result; the repeat guard remembers it.
    let done = app.run(&id).await.unwrap();
    assert_ne!(done["status"], "recovery");
    assert_eq!(done["batch"][1]["state"], "done");
    assert_eq!(done["batch"][1]["result"]["status"], "uncertain");
    let guarded = done["retry_guard"]["actions"].as_object().unwrap();
    assert!(guarded
        .values()
        .any(|entry| entry["call_id"] == "write-two" && entry["state"] == "uncertain"));
    // The run stays claimed; the same generation's next pass hands both results to the model.
    let guard = app.gate.lock().await;
    parallel_batch::execute_parallel_batch(
        &app,
        &id,
        "third",
        &CancellationToken::new(),
        &policy,
        &access,
        app.run(&id).await.unwrap(),
        guard,
    )
    .await
    .unwrap();
    let done = app.run(&id).await.unwrap();
    assert_eq!(done["phase"], "model");
    assert_eq!(done["call_index"], 2);
    let outputs = done["input"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| item["type"] == "function_call_output")
        .map(|item| item["call_id"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(outputs, vec!["write-one", "write-two"]);
    assert!(done["workflow"]["batch_receipts"]["write-one"].is_object());
    assert!(done["workflow"]["batch_receipts"]["write-two"].is_object());
    assert_eq!(
        app.store
            .context(&sid)
            .await
            .unwrap()
            .iter()
            .filter(|item| item["type"] == "function_call_output")
            .count(),
        2
    );
}
#[tokio::test]
async fn existing_auto_approval_is_requeued_without_reusing_its_decision() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let _ = session_mode_set(
        State(app.clone()),
        Path(sid.clone()),
        Json(SessionModeBody {
            mode: "auto".into(),
            expected_revision: Some(0),
            confirm_write: true,
        }),
    )
    .await
    .unwrap();
    let id = queued(&app, &sid).await;
    let mut run = app.run(&id).await.unwrap();
    run["phase"] = json!("tools");
    run["status"] = json!("waiting_approval");
    run["pending"] = json!({"id":"old-auto-approval","name":"file_write",
        "state":"waiting","decision":null});
    app.save(&mut run).await.unwrap();
    requeue_auto_approval(&app, &id).await.unwrap();
    let queued = app.run(&id).await.unwrap();
    assert_eq!(queued["status"], "queued");
    assert_eq!(queued["pending"]["state"], "requested");
    assert_ne!(queued["pending"]["id"], "old-auto-approval");
    assert!(queued["pending"]["decision"].is_null());
}
#[tokio::test]
async fn a_message_parks_a_waiting_approval_and_the_decided_call_reports_as_a_notice() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let id = queued(&app, &sid).await;
    let mut run = app.run(&id).await.unwrap();
    run["phase"] = json!("tools");
    run["status"] = json!("waiting_approval");
    run["calls"] = json!([{"call_id":"c1","name":"file_write","arguments":"{}"},
        {"call_id":"c2","name":"file_read","arguments":"{}"}]);
    run["call_index"] = json!(0);
    run["input"] = json!([{"type":"function_call","call_id":"c1","name":"file_write","arguments":"{}"},
        {"type":"function_call","call_id":"c2","name":"file_read","arguments":"{}"}]);
    run["pending"] = json!({"id":"approval-1","name":"file_write","call_id":"c1",
        "arguments":{"path":"a.txt"},"state":"waiting","decision":null});
    app.save(&mut run).await.unwrap();
    // Without a waiting message nothing changes.
    requeue_auto_approval(&app, &id).await.unwrap();
    assert!(app.run(&id).await.unwrap()["parked"].is_null());
    let entry = json!({"id":"m1","message_id":"user:m1","session_id":sid,
        "agent_id":"shared_default","revision":0,"choice":"steer","status":"pending",
        "review_status":"acceptable","content":"meanwhile","context_content":"meanwhile",
        "attachments":[]});
    app.store
        .followup_submit(&sid, entry, vec![], "m1", "digest", &json!({}))
        .await
        .unwrap();
    requeue_auto_approval(&app, &id).await.unwrap();
    let parked = app.run(&id).await.unwrap();
    assert_eq!(parked["parked"], true);
    assert_eq!(parked["status"], "waiting_approval");
    assert_eq!(parked["pending"]["id"], "approval-1");
    let task_id = parked["parked_tasks"][0]["task_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let task = app.store.background_get(&task_id).await.unwrap().unwrap();
    assert_eq!(task["status"], "running");
    assert_eq!(task["parked_approval"], true);
    // Every call of the turn has a recorded result; the waiting one names its task.
    let outputs: Vec<&Value> = parked["input"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| item["type"] == "function_call_output")
        .collect();
    assert_eq!(outputs.len(), 2);
    assert!(outputs[0]["output"].as_str().unwrap().contains(&task_id));
    assert!(outputs[1]["output"].as_str().unwrap().contains("not_run"));
    // The conversation is free for its next run; the parked run takes no messages.
    let views = app.store.active_runs().await.unwrap();
    assert!(views
        .iter()
        .any(|view| view["id"] == id.as_str() && view["parked"] == true));
    assert!(!app.engine().message_pending(&parked).await.unwrap());
    // Cancelling the parked task declines its approval.
    let mut cancelled = task.clone();
    cancelled["status"] = json!("cancelled");
    let revision = task["revision"].as_u64();
    assert!(app
        .store
        .background_cas(&cancelled, revision)
        .await
        .unwrap());
    requeue_auto_approval(&app, &id).await.unwrap();
    let declined = app.run(&id).await.unwrap();
    assert_eq!(declined["status"], "queued");
    assert_eq!(declined["pending"]["decision"], "deny");
    // Once the declined call has its result the run ends and reports it as a notice.
    let mut done = declined.clone();
    done["status"] = json!("running");
    done["pending"] = Value::Null;
    done["input"]
        .as_array_mut()
        .unwrap()
        .push(json!({"type":"function_call_output",
        "call_id":"c1","output":json!({"status":"denied","output":"Declined"}).to_string()}));
    app.engine().finish_parked(done).await.unwrap();
    assert_eq!(app.run(&id).await.unwrap()["status"], "completed");
    let notice = app
        .store
        .get(&format!("background_notice:{sid}:tool:{task_id}"))
        .await
        .unwrap()
        .expect("the decided call reports as a background notice");
    assert_eq!(notice["status"], "denied");
}
#[tokio::test]
async fn switching_waiting_parallel_writes_to_auto_runs_without_approval() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::UnixListener;
    let (_root, app) = fixture().await;
    let mut config = loop_runtime::Config::read(&app.runtime_path).unwrap();
    config
        .tools
        .parallel_modes
        .insert("file_write".into(), "concurrent".into());
    config.persist(&app.runtime_path).unwrap();
    let sid = conversation(&app).await;
    let _ = session_mode_set(
        State(app.clone()),
        Path(sid.clone()),
        Json(SessionModeBody {
            mode: "ask".into(),
            expected_revision: Some(0),
            confirm_write: true,
        }),
    )
    .await
    .unwrap();
    activate_codebase(&app, &sid).await;
    let id = queued(&app, &sid).await;
    let mut run = app.run(&id).await.unwrap();
    run["phase"] = json!("tools");
    run["loaded_abilities"] = json!(["codebase_admin"]);
    run["calls"] = json!([
        {"type":"function_call","call_id":"auto-one","name":"file_write",
            "arguments":"{\"path\":\"/workspaces/parallel-auto/one\",\"content\":\"first\"}"},
        {"type":"function_call","call_id":"auto-two","name":"file_write",
            "arguments":"{\"path\":\"/workspaces/parallel-auto/two\",\"content\":\"second\"}"}
    ]);
    app.save(&mut run).await.unwrap();
    let policy = current_workflow_policy(&app).await.unwrap();
    let access = app
        .store
        .live_access(app.store.current_user_id(), "shared_default")
        .await
        .unwrap();
    running(&app, &id, "before-auto").await;
    let guard = app.gate.lock().await;
    parallel_batch::execute_parallel_batch(
        &app,
        &id,
        "before-auto",
        &CancellationToken::new(),
        &policy,
        &access,
        app.run(&id).await.unwrap(),
        guard,
    )
    .await
    .unwrap();
    assert_eq!(app.run(&id).await.unwrap()["status"], "waiting_approval");
    let old_approval = app.run(&id).await.unwrap()["pending"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let revision = session_mode(&app, &sid).await.unwrap()["revision"]
        .as_u64()
        .unwrap();
    let _ = session_mode_set(
        State(app.clone()),
        Path(sid.clone()),
        Json(SessionModeBody {
            mode: "auto".into(),
            expected_revision: Some(revision),
            confirm_write: true,
        }),
    )
    .await
    .unwrap();
    assert_eq!(app.run(&id).await.unwrap()["status"], "queued");
    assert!(approval(
        State(app.clone()),
        Path(old_approval),
        Json(json!({
            "client_request_id":"old-mode-approval","decision":"approve"
        }))
    )
    .await
    .is_err());
    running(&app, &id, "after-auto").await;
    let listener = UnixListener::bind(&app.tool_socket).unwrap();
    let worker = tokio::spawn(async move {
        for _ in 0..2 {
            let (stream, _) = listener.accept().await.unwrap();
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            reader.read_line(&mut line).await.unwrap();
            let request: Value = serde_json::from_str(&line).unwrap();
            let reply = json!({"id":request["id"],"status":"success","output":"written"});
            let reply = test_rpc_reply(&request, reply);
            reader
                .get_mut()
                .write_all(format!("{reply}\n").as_bytes())
                .await
                .unwrap();
        }
    });
    let guard = app.gate.lock().await;
    tokio::time::timeout(
        TEST_TIMEOUT,
        parallel_batch::execute_parallel_batch(
            &app,
            &id,
            "after-auto",
            &CancellationToken::new(),
            &policy,
            &access,
            app.run(&id).await.unwrap(),
            guard,
        ),
    )
    .await
    .unwrap()
    .unwrap();
    let after = app.run(&id).await.unwrap();
    for item in after["batch"].as_array().unwrap() {
        assert_eq!(
            item["result"]["status"], "success",
            "Parallel write failed before worker dispatch: {}",
            item["result"]
        );
    }
    tokio::time::timeout(TEST_TIMEOUT, worker)
        .await
        .expect("Fake worker did not receive both parallel writes")
        .unwrap();
    assert_ne!(after["status"], "waiting_approval");
    assert_eq!(after["batch"][0]["state"], "done");
    assert_eq!(after["batch"][1]["state"], "done");
}

/// A loop that dies while a parallel turn has a write and a read open: recovery settles the
/// write and requests the read again, so the run reaches its next model step. The read used to
/// stay marked as running, and every step ended at once without changing anything.
#[tokio::test]
async fn a_write_and_a_read_cut_off_together_reach_the_next_model_step() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::UnixListener;
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let _ = session_mode_set(
        State(app.clone()),
        Path(sid.clone()),
        Json(SessionModeBody {
            mode: "auto".into(),
            expected_revision: Some(0),
            confirm_write: true,
        }),
    )
    .await
    .unwrap();
    activate_codebase(&app, &sid).await;
    let id = queued(&app, &sid).await;
    let mut run = app.run(&id).await.unwrap();
    run["phase"] = json!("tools");
    run["loaded_abilities"] = json!(["codebase_admin"]);
    run["calls"] = json!([
        {"type":"function_call","call_id":"cut-write","name":"file_write",
            "arguments":json!({"path":"/workspaces/cut-off/a","content":"value"}).to_string()},
        {"type":"function_call","call_id":"cut-read","name":"file_list",
            "arguments":json!({"path":"read"}).to_string()}
    ]);
    for call in run["calls"].as_array().unwrap().clone() {
        run["input"].as_array_mut().unwrap().push(call);
    }
    app.save(&mut run).await.unwrap();
    let policy = current_workflow_policy(&app).await.unwrap();
    let access = app
        .store
        .live_access(app.store.current_user_id(), "shared_default")
        .await
        .unwrap();
    let listener = UnixListener::bind(&app.tool_socket).unwrap();
    running(&app, &id, "before-crash").await;
    let step = {
        let (app, id) = (app.clone(), id.clone());
        let (policy, access) = (policy.clone(), access.clone());
        tokio::spawn(async move {
            let guard = app.gate.lock().await;
            let run = app.run(&id).await.unwrap();
            let cancel = CancellationToken::new();
            parallel_batch::execute_parallel_batch(
                &app,
                &id,
                "before-crash",
                &cancel,
                &policy,
                &access,
                run,
                guard,
            )
            .await
        })
    };
    // Both calls are saved as running before either starts. The write excludes the read, so
    // one of them reaches the worker, which never answers; then the loop dies.
    let open = tokio::time::timeout(TEST_TIMEOUT, listener.accept())
        .await
        .unwrap()
        .unwrap();
    step.abort();
    let _ = step.await;
    drop(open);
    let cut = app.run(&id).await.unwrap();
    assert_eq!(cut["batch"][0]["state"], "executing");
    assert_eq!(cut["batch"][1]["state"], "executing");
    recover(&app, true).await.unwrap();
    let recovered = app.run(&id).await.unwrap();
    assert_eq!(recovered["status"], "queued");
    assert_eq!(recovered["batch"][0]["state"], "done");
    assert_eq!(
        recovered["batch"][0]["result"]["error_kind"],
        "outcome_unknown"
    );
    assert_eq!(recovered["batch"][1]["state"], "requested");
    // Only the read is sent again.
    let worker = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        let request: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(request["arguments"]["path"], "read");
        let reply = json!({"id":request["id"],"status":"success","output":"read completed"});
        let reply = test_rpc_reply(&request, reply);
        reader
            .get_mut()
            .write_all(format!("{reply}\n").as_bytes())
            .await
            .unwrap();
    });
    running(&app, &id, "after-crash").await;
    for _ in 0..2 {
        let guard = app.gate.lock().await;
        tokio::time::timeout(
            TEST_TIMEOUT,
            parallel_batch::execute_parallel_batch(
                &app,
                &id,
                "after-crash",
                &CancellationToken::new(),
                &policy,
                &access,
                app.run(&id).await.unwrap(),
                guard,
            ),
        )
        .await
        .unwrap()
        .unwrap();
    }
    worker.await.unwrap();
    let done = app.run(&id).await.unwrap();
    assert_eq!(done["phase"], "model");
    assert_eq!(done["call_index"], 2);
    // A call marked as running that nobody runs ends the step with an error, never silently.
    let mut stuck = done;
    stuck["batch"] = cut["batch"].clone();
    let guard = app.gate.lock().await;
    let cancel = CancellationToken::new();
    let step = parallel_batch::execute_parallel_batch(
        &app,
        &id,
        "after-crash",
        &cancel,
        &policy,
        &access,
        stuck,
        guard,
    );
    assert!(step.await.is_err());
}

#[tokio::test]
async fn parallel_batch_overflow_queues_reads_despite_legacy_reject() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::UnixListener;
    let (_root, app) = fixture().await;
    let mut config = loop_runtime::Config::read(&app.runtime_path).unwrap();
    config.tools.max_parallel_calls = 1;
    config
        .tools
        .parallel_modes
        .insert("file_list".into(), "reject".into());
    config.persist(&app.runtime_path).unwrap();
    let mut visibility = app.store.agent_abilities().await.unwrap();
    let revision = visibility["revision"].as_u64().unwrap();
    visibility["tool_execution"] = json!({"file_list":{
        "mode":"foreground","max_concurrency":1}});
    visibility["revision"] = json!(revision + 1);
    app.store
        .save_agent_abilities(&visibility, revision)
        .await
        .unwrap();
    let sid = conversation(&app).await;
    activate_codebase(&app, &sid).await;
    let id = queued(&app, &sid).await;
    let mut run = app.run(&id).await.unwrap();
    run["phase"] = json!("tools");
    run["loaded_abilities"] = json!(["codebase_admin"]);
    run["calls"] = json!((0..3)
        .map(|index| json!({
            "type":"function_call","call_id":format!("queued-read-{index}"),
            "name":"file_list","arguments":json!({"path":format!("read-{index}")}).to_string()
        }))
        .collect::<Vec<_>>());
    for call in run["calls"].as_array().unwrap().clone() {
        run["input"].as_array_mut().unwrap().push(call);
    }
    app.save(&mut run).await.unwrap();
    running(&app, &id, "overflow").await;
    let listener = UnixListener::bind(&app.tool_socket).unwrap();
    let worker = tokio::spawn(async move {
        let mut paths = std::collections::BTreeSet::new();
        for _ in 0..3 {
            let (stream, _) = listener.accept().await.unwrap();
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            reader.read_line(&mut line).await.unwrap();
            let request: Value = serde_json::from_str(&line).unwrap();
            assert!(paths.insert(request["arguments"]["path"].as_str().unwrap().to_owned()));
            assert!(
                tokio::time::timeout(Duration::from_millis(100), listener.accept())
                    .await
                    .is_err()
            );
            let reply = json!({"id":request["id"],"status":"success","output":request["arguments"]["path"]});
            let reply = test_rpc_reply(&request, reply);
            reader
                .get_mut()
                .write_all(format!("{reply}\n").as_bytes())
                .await
                .unwrap();
        }
        assert_eq!(paths.len(), 3);
    });
    let policy = current_workflow_policy(&app).await.unwrap();
    let access = app
        .store
        .live_access(app.store.current_user_id(), "shared_default")
        .await
        .unwrap();
    let guard = app.gate.lock().await;
    // Hang guard only: the assertions check dispatch order, so a generous bound
    // absorbs build-server load without hiding a stalled batch.
    tokio::time::timeout(
        TEST_TIMEOUT,
        parallel_batch::execute_parallel_batch(
            &app,
            &id,
            "overflow",
            &CancellationToken::new(),
            &policy,
            &access,
            app.run(&id).await.unwrap(),
            guard,
        ),
    )
    .await
    .unwrap()
    .unwrap();
    worker.await.unwrap();
    let after = app.run(&id).await.unwrap();
    assert!(after["batch"]
        .as_array()
        .unwrap()
        .iter()
        .all(|item| item["state"] == "done" && item["result"]["status"] == "success"));
    let guard = app.gate.lock().await;
    parallel_batch::execute_parallel_batch(
        &app,
        &id,
        "overflow",
        &CancellationToken::new(),
        &policy,
        &access,
        after,
        guard,
    )
    .await
    .unwrap();
    let finished = app.run(&id).await.unwrap();
    assert_eq!(finished["call_index"], 3);
    for index in 0..3 {
        assert!(finished["workflow"]["batch_receipts"][format!("queued-read-{index}")].is_object());
    }
}

#[tokio::test]
async fn parallel_batch_read_completes_before_independent_write_approval() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::UnixListener;
    let (_root, app) = fixture().await;
    let mut config = loop_runtime::Config::read(&app.runtime_path).unwrap();
    config.tools.parallel_modes.remove("file_list");
    config.persist(&app.runtime_path).unwrap();
    let sid = conversation(&app).await;
    let _ = session_mode_set(
        State(app.clone()),
        Path(sid.clone()),
        Json(SessionModeBody {
            mode: "ask".into(),
            expected_revision: Some(0),
            confirm_write: true,
        }),
    )
    .await
    .unwrap();
    activate_codebase(&app, &sid).await;
    let id = queued(&app, &sid).await;
    let mut run = app.run(&id).await.unwrap();
    run["phase"] = json!("tools");
    run["loaded_abilities"] = json!(["codebase_admin"]);
    run["calls"] = json!([
        {"type":"function_call","call_id":"approval-write","name":"file_write",
            "arguments":json!({"path":"write","content":"value"}).to_string()},
        {"type":"function_call","call_id":"permitted-read","name":"file_list",
            "arguments":json!({"path":"read"}).to_string()}
    ]);
    for call in run["calls"].as_array().unwrap().clone() {
        run["input"].as_array_mut().unwrap().push(call);
    }
    app.save(&mut run).await.unwrap();
    running(&app, &id, "independent").await;
    let listener = UnixListener::bind(&app.tool_socket).unwrap();
    let worker_app = app.clone();
    let worker_id = id.clone();
    let worker_sid = sid.clone();
    let worker = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        let request: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(request["arguments"]["path"], "read");
        let executing = worker_app.run(&worker_id).await.unwrap();
        assert_eq!(executing["status"], "running");
        assert!(executing["pending"].is_null());
        assert_eq!(executing["batch"][0]["state"], "waiting");
        assert_eq!(executing["batch"][1]["state"], "executing");
        assert!(!worker_app
            .store
            .events(&worker_sid, 0)
            .await
            .unwrap()
            .iter()
            .any(|event| event["kind"] == "approval_required"));
        let reply = json!({"id":request["id"],"status":"success","output":"read completed"});
        let reply = test_rpc_reply(&request, reply);
        reader
            .get_mut()
            .write_all(format!("{reply}\n").as_bytes())
            .await
            .unwrap();
    });
    let policy = current_workflow_policy(&app).await.unwrap();
    let access = app
        .store
        .live_access(app.store.current_user_id(), "shared_default")
        .await
        .unwrap();
    let guard = app.gate.lock().await;
    // Hang guard only: the assertions check dispatch order, so a generous bound
    // absorbs build-server load without hiding a stalled batch.
    tokio::time::timeout(
        TEST_TIMEOUT,
        parallel_batch::execute_parallel_batch(
            &app,
            &id,
            "independent",
            &CancellationToken::new(),
            &policy,
            &access,
            app.run(&id).await.unwrap(),
            guard,
        ),
    )
    .await
    .unwrap()
    .unwrap();
    worker.await.unwrap();
    let waiting = app.run(&id).await.unwrap();
    assert_eq!(waiting["status"], "waiting_approval");
    assert_eq!(waiting["pending"]["call_id"], "approval-write");
    assert_eq!(waiting["batch"][1]["state"], "done");
    assert_eq!(waiting["batch"][1]["result"]["output"], "read completed");
    let approval_id = waiting["pending"]["id"].as_str().unwrap().to_owned();
    let _ = approval(
        State(app.clone()),
        Path(approval_id),
        Json(json!({
            "client_request_id":"deny-independent-write","decision":"deny"
        })),
    )
    .await
    .unwrap();
    running(&app, &id, "independent-denied").await;
    let guard = app.gate.lock().await;
    parallel_batch::execute_parallel_batch(
        &app,
        &id,
        "independent-denied",
        &CancellationToken::new(),
        &policy,
        &access,
        app.run(&id).await.unwrap(),
        guard,
    )
    .await
    .unwrap();
    let done = app.run(&id).await.unwrap();
    assert_eq!(done["phase"], "model");
    assert_eq!(done["call_index"], 2);
    assert!(done["workflow"]["batch_receipts"]["approval-write"].is_object());
    assert!(done["workflow"]["batch_receipts"]["permitted-read"].is_object());
    assert_eq!(
        app.store
            .events(&sid, 0)
            .await
            .unwrap()
            .iter()
            .filter(|event| event["kind"] == "approval_required")
            .count(),
        1
    );
}

/// Browser calls of one step run in order. A step that had already begun as a batch when the
/// loop was replaced still ends as one: its approved click runs once and the run goes on.
#[tokio::test]
async fn a_browser_step_begun_as_a_batch_ends_as_one() {
    use axum::routing::post;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::UnixListener;
    let (_root, mut app) = fixture().await;
    let _ = settings(State(app.clone()), Json(json!({"model":"pinned-model"})))
        .await
        .unwrap();
    fixture_model(&app, "pinned-model").await;
    let requests = Arc::new(Mutex::new(Vec::<Value>::new()));
    let asked = requests.clone();
    let mock = Router::new().route(
        "/responses",
        post(move |Json(body): Json<Value>| async move {
            asked.lock().await.push(body);
            let event = json!({"type":"response.completed","response":{"status":"completed",
                "output":[{"type":"message","role":"assistant",
                    "content":[{"type":"output_text","text":"Clicked."}]}]}});
            (
                [("content-type", "text/event-stream")],
                format!("data: {event}\n\n"),
            )
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, mock).await.unwrap();
    });
    app.provider = provider::Provider::for_test(format!("http://{address}/responses"));
    enable_ability(&app, "browser_control").await;
    set_tool_permission(&app, "browser_read", access::Permission::Auto).await;
    set_tool_permission(&app, "browser_input", access::Permission::Ask).await;
    let sid = conversation(&app).await;
    let _ = session_mode_set(
        State(app.clone()),
        Path(sid.clone()),
        Json(SessionModeBody {
            mode: "ask".into(),
            expected_revision: Some(0),
            confirm_write: true,
        }),
    )
    .await
    .unwrap();
    let id = queued(&app, &sid).await;
    let mut run = app.run(&id).await.unwrap();
    run["phase"] = json!("tools");
    run["loaded_abilities"] = json!(["browser_control"]);
    run["calls"] = json!([
        {"type":"function_call","call_id":"look","name":"browser_read",
            "arguments":json!({"action":"read"}).to_string()},
        {"type":"function_call","call_id":"press","name":"browser_input",
            "arguments":json!({"action":"click","selector":"#go"}).to_string()}
    ]);
    for call in run["calls"].as_array().unwrap().clone() {
        run["input"].as_array_mut().unwrap().push(call);
    }
    app.save(&mut run).await.unwrap();
    let worker_listener = UnixListener::bind(&app.tool_socket).unwrap();
    let sent = Arc::new(Mutex::new(Vec::<String>::new()));
    let seen = sent.clone();
    let worker = tokio::spawn(async move {
        loop {
            let (stream, _) = worker_listener.accept().await.unwrap();
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            reader.read_line(&mut line).await.unwrap();
            let request: Value = serde_json::from_str(&line).unwrap();
            let name = request["name"].as_str().unwrap_or("").to_owned();
            if name.starts_with("browser_") {
                seen.lock().await.push(name);
            }
            let reply = json!({"id":request["id"],"status":"success","output":{}});
            let reply = test_rpc_reply(&request, reply);
            // A control request may hang up without reading its answer.
            let _ = reader
                .get_mut()
                .write_all(format!("{reply}\n").as_bytes())
                .await;
        }
    });
    let policy = current_workflow_policy(&app).await.unwrap();
    let access = app
        .store
        .live_access(app.store.current_user_id(), "shared_default")
        .await
        .unwrap();
    // The loop before the release ran the step as a batch.
    running(&app, &id, "before").await;
    let guard = app.gate.lock().await;
    tokio::time::timeout(
        TEST_TIMEOUT,
        parallel_batch::execute_parallel_batch(
            &app,
            &id,
            "before",
            &CancellationToken::new(),
            &policy,
            &access,
            app.run(&id).await.unwrap(),
            guard,
        ),
    )
    .await
    .unwrap()
    .unwrap();
    let waiting = app.run(&id).await.unwrap();
    assert_eq!(waiting["status"], "waiting_approval");
    assert_eq!(waiting["batch"][0]["state"], "done");
    assert_eq!(waiting["pending"]["call_id"], "press");
    let approval_id = waiting["pending"]["id"].as_str().unwrap().to_owned();
    let _ = approval(
        State(app.clone()),
        Path(approval_id),
        Json(json!({"client_request_id":"approve-press","decision":"approve"})),
    )
    .await
    .unwrap();
    // The new loop takes it up.
    running(&app, &id, "after").await;
    tokio::time::timeout(
        TEST_TIMEOUT,
        execute_run(
            app.clone(),
            id.clone(),
            "after".into(),
            CancellationToken::new(),
        ),
    )
    .await
    .unwrap()
    .unwrap();
    let done = app.run(&id).await.unwrap();
    assert_eq!(done["status"], "completed");
    assert!(done["batch"].is_null());
    assert_eq!(*sent.lock().await, ["browser_read", "browser_input"]);
    let requests = requests.lock().await;
    assert_eq!(requests.len(), 1);
    let outputs = requests[0]["input"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| item["type"] == "function_call_output" && !mode_entry(item))
        .map(|item| item["call_id"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(outputs, ["look", "press"]);
    worker.abort();
    server.abort();
}

#[tokio::test]
async fn ability_revocation_keeps_parallel_write_outcomes_uncertain() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let id = queued(&app, &sid).await;
    running(&app, &id, "in-flight").await;
    let mut run = app.run(&id).await.unwrap();
    run["batch"] = json!([{"state":"executing","pending":{"name":"file_write","call_id":"write"}},
        {"state":"executing","pending":{"name":"file_read","call_id":"read"}}]);
    app.save(&mut run).await.unwrap();
    phase3_api::stop_agent_runs(&app, "shared_default", "test change")
        .await
        .unwrap();
    let after = app.run(&id).await.unwrap();
    assert_eq!(after["status"], "recovery");
    assert_eq!(
        after["error"],
        "Access changed (test change) during an uncertain tool effect; review required"
    );
    assert_eq!(after["uncertain"], true);
    assert_eq!(after["batch"][0]["state"], "uncertain");
    assert_eq!(after["batch"][1]["state"], "executing");
    assert!(!app
        .store
        .context(&sid)
        .await
        .unwrap()
        .iter()
        .any(|row| row["role"] == "assistant"));
}

#[tokio::test]
async fn auto_batch_keeps_an_approved_repeat_confirmation() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    app.store
        .put(
            &key("session_mode", &sid),
            &json!({"execution_mode":"auto","revision":1}),
        )
        .await
        .unwrap();
    activate_codebase(&app, &sid).await;
    let id = queued(&app, &sid).await;
    running(&app, &id, "repeat-approve").await;
    let mut run = app.run(&id).await.unwrap();
    run["phase"] = json!("tools");
    run["loaded_abilities"] = json!(["codebase_admin"]);
    let (mode_revision, visibility, state) = ability_controls(&app, &sid).await.unwrap();
    let access = app
        .store
        .live_access(app.store.current_user_id(), "shared_default")
        .await
        .unwrap();
    let args = json!({"path":"fixture"});
    let calls = (0..2)
        .map(|index| {
            json!({
                "type":"function_call","call_id":format!("repeat-read-{index}"),
                "name":"file_read","arguments":args.to_string()
            })
        })
        .collect::<Vec<_>>();
    for call in &calls {
        run["input"].as_array_mut().unwrap().push(call.clone());
    }
    run["calls"] = json!(calls);
    // The user approved a repeat confirmation; Auto mode never converts one.
    let pending = json!({
        "id":"repeat-pending","name":"file_read","call_id":"repeat-read-0","arguments":args,
        "digest":digest(&args),"mode_revision":mode_revision,
        "visibility_revision":visibility["revision"],"ability_state_revision":state["revision"],
        "access_revision":access.revision,"state":"waiting","decision":null,
        "new_intent_confirmation":true,"repeat_of":"earlier-call"
    });
    run["batch"] = json!([
        {"state":"waiting","pending":pending,"result":null,"pre_tool_receipt":null},
        {"state":"done","pending":{"call_id":"repeat-read-1","name":"file_read"},
         "result":{"status":"success","output":"earlier"},"pre_tool_receipt":null}
    ]);
    run["pending"] = pending;
    run["pending"]["decision"] = json!("approve");
    app.save(&mut run).await.unwrap();
    let _ = tokio::time::timeout(
        Duration::from_secs(5),
        execute_run(
            app.clone(),
            id.clone(),
            "repeat-approve".into(),
            CancellationToken::new(),
        ),
    )
    .await;
    let after = app.run(&id).await.unwrap();
    assert_ne!(after["pending"]["id"], "repeat-pending");
    assert_ne!(after["status"], "waiting_approval");
    // A finished run keeps no input copy; the result lives in the session history.
    let history = app.store.context(&sid).await.unwrap();
    assert!(history.iter().any(|item| {
        item["type"] == "function_call_output" && item["call_id"] == "repeat-read-0"
    }));
}

#[tokio::test]
async fn background_approved_reads_pin_authority_and_claim_identity() {
    for batched in [false, true] {
        let (_root, app) = fixture().await;
        let sid = conversation(&app).await;
        activate_codebase(&app, &sid).await;
        set_tool_permission(&app, "file_read", access::Permission::Ask).await;
        let rid = queued(&app, &sid).await;
        running(&app, &rid, "background-origin").await;
        let mut run = app.run(&rid).await.unwrap();
        run["loaded_abilities"] = json!(["codebase_admin"]);
        let (mode_revision, visibility, state) = ability_controls(&app, &sid).await.unwrap();
        let access = app
            .store
            .live_access(app.store.current_user_id(), "shared_default")
            .await
            .unwrap();
        let args = json!({"path":"fixture"});
        let mut pending = json!({
            "id":"background-pending","name":"file_read","call_id":"background-call",
            "arguments":args,"digest":digest(&args),
            "mode_revision":mode_revision,"visibility_revision":visibility["revision"],
            "ability_state_revision":state["revision"],"access_revision":access.revision,
            "state":"executing","decision":"consumed","human_approved":false
        });
        if batched {
            run["pending"] = Value::Null;
            run["batch"] = json!([{"state":"executing","pending":pending}]);
        } else {
            run["pending"] = pending.clone();
        }
        app.save(&mut run).await.unwrap();
        let settings = tool_execution::resolve(&visibility, "file_read").unwrap();
        let version = 0;
        assert!(background_tasks::submit(
            &app,
            &sid,
            &rid,
            "background-origin",
            "file_read",
            &args,
            "background-pending",
            version,
            &settings
        )
        .await
        .is_err());
        pending["human_approved"] = json!(true);
        if batched {
            run["batch"][0]["pending"] = pending;
        } else {
            run["pending"] = pending;
        }
        app.save(&mut run).await.unwrap();
        let handle = background_tasks::submit(
            &app,
            &sid,
            &rid,
            "background-origin",
            "file_read",
            &args,
            "background-pending",
            version,
            &settings,
        )
        .await
        .unwrap();
        assert_eq!(
            background_tasks::submit(
                &app,
                &sid,
                &rid,
                "background-origin",
                "file_read",
                &args,
                "background-pending",
                version,
                &settings
            )
            .await
            .unwrap(),
            handle
        );
        assert_eq!(
            app.store.background_scan(Some(&sid)).await.unwrap().len(),
            1
        );
        let task_id = handle["call_id"].as_str().unwrap();
        let mut task = app.store.background_get(task_id).await.unwrap().unwrap();
        assert!(background_tasks::permitted(&app, &task).await.unwrap());
        for field in [
            "mode_revision",
            "visibility_revision",
            "ability_state_revision",
            "access_revision",
        ] {
            let mut stale = task.clone();
            stale["authorization"][field] = json!("stale");
            assert!(!background_tasks::permitted(&app, &stale).await.unwrap());
        }
        let mut unapproved = task.clone();
        unapproved["authorization"]["human_approved"] = json!(false);
        assert!(!background_tasks::permitted(&app, &unapproved)
            .await
            .unwrap());
        task["status"] = json!("running");
        task["claim_id"] = json!("claim-one");
        task["lease_until"] = json!(now() + 60);
        assert!(app.store.background_cas(&task, Some(0)).await.unwrap());
        assert_eq!(
            background_tasks::dispatch_authorized(
                &app,
                &sid,
                &rid,
                "claim-one",
                task_id,
                "file_read",
                &args
            )
            .await
            .unwrap(),
            Some(true)
        );
        task["claim_id"] = json!("claim-two");
        assert!(app.store.background_cas(&task, Some(1)).await.unwrap());
        assert_eq!(
            background_tasks::dispatch_authorized(
                &app,
                &sid,
                &rid,
                "claim-one",
                task_id,
                "file_read",
                &args
            )
            .await
            .unwrap(),
            Some(false)
        );
        assert_eq!(
            background_tasks::dispatch_authorized(
                &app,
                &sid,
                &rid,
                "claim-two",
                task_id,
                "file_read",
                &args
            )
            .await
            .unwrap(),
            Some(true)
        );
        let mut recovered = app.run(&rid).await.unwrap();
        recovered["generation"] = json!("recovered-source-generation");
        recovered["loaded_abilities"] = json!(["codebase_admin", "later-activation"]);
        app.store.put(&key("run", &rid), &recovered).await.unwrap();
        assert!(background_tasks::permitted(&app, &task).await.unwrap());
        for source_status in ["running", "waiting_approval", "waiting_external", "queued"] {
            recovered["status"] = json!(source_status);
            app.store.put(&key("run", &rid), &recovered).await.unwrap();
            assert_eq!(
                background_tasks::dispatch_authorized(
                    &app,
                    &sid,
                    &rid,
                    "claim-two",
                    task_id,
                    "file_read",
                    &args
                )
                .await
                .unwrap(),
                Some(true)
            );
        }
        for source_status in ["paused", "stopped", "cancelled", "failed"] {
            recovered["status"] = json!(source_status);
            app.store.put(&key("run", &rid), &recovered).await.unwrap();
            assert!(!background_tasks::permitted(&app, &task).await.unwrap());
            assert_eq!(
                background_tasks::dispatch_authorized(
                    &app,
                    &sid,
                    &rid,
                    "claim-two",
                    task_id,
                    "file_read",
                    &args
                )
                .await
                .unwrap(),
                Some(false)
            );
        }
        recovered["status"] = json!("completed");
        app.store.put(&key("run", &rid), &recovered).await.unwrap();
        assert_eq!(
            background_tasks::dispatch_authorized(
                &app,
                &sid,
                &rid,
                "claim-two",
                task_id,
                "file_read",
                &args
            )
            .await
            .unwrap(),
            // A finished run no longer stops its background reads; the session stop does.
            Some(true)
        );
        recovered["status"] = json!("running");
        app.store.put(&key("run", &rid), &recovered).await.unwrap();
        set_tool_permission(&app, "file_read", access::Permission::Off).await;
        assert!(!background_tasks::permitted(&app, &task).await.unwrap());
    }
}

#[tokio::test]
async fn foreground_queue_revocation_denies_before_worker_dispatch() {
    let (_root, app) = fixture().await;
    let mut visibility = app.store.agent_abilities().await.unwrap();
    let revision = visibility["revision"].as_u64().unwrap();
    visibility["tool_execution"] = json!({"file_list":{
        "mode":"foreground","max_concurrency":1
    }});
    visibility["revision"] = json!(revision + 1);
    app.store
        .save_agent_abilities(&visibility, revision)
        .await
        .unwrap();
    let sid = conversation(&app).await;
    activate_codebase(&app, &sid).await;
    let rid = queued(&app, &sid).await;
    running(&app, &rid, "queued-revocation").await;
    let mut run = app.run(&rid).await.unwrap();
    run["loaded_abilities"] = json!(["codebase_admin"]);
    let args = json!({"path":"fixture"});
    let (mode_revision, visibility, state) = ability_controls(&app, &sid).await.unwrap();
    let access = app
        .store
        .live_access(app.store.current_user_id(), "shared_default")
        .await
        .unwrap();
    run["pending"] = json!({
        "id":"queued-revocation-pending","name":"file_list","call_id":"queued-revocation-call",
        "arguments":args,"digest":digest(&args),
        "mode_revision":mode_revision,"visibility_revision":visibility["revision"],
        "ability_state_revision":state["revision"],"access_revision":access.revision,
        "state":"executing","decision":"consumed","human_approved":false
    });
    app.save(&mut run).await.unwrap();
    let settings = tool_execution::resolve(&visibility, "file_list").unwrap();
    let cancel = CancellationToken::new();
    let blocker = tokio::time::timeout(
        TEST_TIMEOUT,
        tool_execution::acquire(
            &app.runtime_path,
            app.store.current_user_id(),
            "shared_default",
            "file_list",
            &settings,
            &cancel,
        ),
    )
    .await
    .unwrap()
    .unwrap();
    let listener = tokio::net::UnixListener::bind(&app.tool_socket).unwrap();
    let operation = tools::call(
        app.clone(),
        sid,
        rid,
        "queued-revocation".into(),
        "file_list".into(),
        args,
        "queued-revocation-pending".into(),
        0,
        cancel,
    );
    tokio::pin!(operation);
    assert!(
        tokio::time::timeout(Duration::from_millis(100), &mut operation)
            .await
            .is_err()
    );
    set_tool_permission(&app, "file_list", access::Permission::Off).await;
    drop(blocker);
    let result = tokio::time::timeout(TEST_TIMEOUT, &mut operation)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(result["status"], "denied");
    assert!(
        tokio::time::timeout(Duration::from_millis(50), listener.accept())
            .await
            .is_err()
    );
}

#[tokio::test]
async fn background_auto_reads_reauthorize_live_grants_without_inheriting_approval() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    activate_codebase(&app, &sid).await;
    let rid = queued(&app, &sid).await;
    running(&app, &rid, "auto-background").await;
    let mut run = app.run(&rid).await.unwrap();
    run["loaded_abilities"] = json!(["codebase_admin"]);
    let (mode_revision, visibility, state) = ability_controls(&app, &sid).await.unwrap();
    let access = app
        .store
        .live_access(app.store.current_user_id(), "shared_default")
        .await
        .unwrap();
    let args = json!({"path":"fixture"});
    run["pending"] = json!({
        "id":"auto-background-pending","name":"file_read","call_id":"auto-background-call",
        "arguments":args,"digest":digest(&args),
        "mode_revision":mode_revision,"visibility_revision":visibility["revision"],
        "ability_state_revision":state["revision"],"access_revision":access.revision,
        "state":"executing","decision":"consumed","human_approved":false
    });
    app.save(&mut run).await.unwrap();
    let settings = tool_execution::resolve(&visibility, "file_read").unwrap();
    let handle = background_tasks::submit(
        &app,
        &sid,
        &rid,
        "auto-background",
        "file_read",
        &args,
        "auto-background-pending",
        0,
        &settings,
    )
    .await
    .unwrap();
    let task = app
        .store
        .background_get(handle["call_id"].as_str().unwrap())
        .await
        .unwrap()
        .unwrap();
    let mut changed_state = state.clone();
    changed_state["revision"] = json!(state["revision"].as_u64().unwrap() + 1);
    app.store
        .put(&key("session_ability_state", &sid), &changed_state)
        .await
        .unwrap();
    set_tool_permission(&app, "file_read", access::Permission::Auto).await;
    assert!(background_tasks::permitted(&app, &task).await.unwrap());
    let mut approved = task.clone();
    approved["authorization"]["human_approved"] = json!(true);
    assert!(!background_tasks::permitted(&app, &approved).await.unwrap());
    let mut changed_args = task.clone();
    changed_args["arguments"]["path"] = json!("different");
    assert!(!background_tasks::permitted(&app, &changed_args)
        .await
        .unwrap());
    set_tool_permission(&app, "file_read", access::Permission::Ask).await;
    assert!(!background_tasks::permitted(&app, &task).await.unwrap());
    set_tool_permission(&app, "file_read", access::Permission::Off).await;
    assert!(!background_tasks::permitted(&app, &task).await.unwrap());
    set_tool_permission(&app, "file_read", access::Permission::Auto).await;
    changed_state["suppressed"] = json!(["codebase_admin"]);
    app.store
        .put(&key("session_ability_state", &sid), &changed_state)
        .await
        .unwrap();
    assert!(!background_tasks::permitted(&app, &task).await.unwrap());
}

/// A Stop while the guard's model is asked ends the question at once; the call stays unjudged
/// and is not run.
#[tokio::test]
async fn a_stop_during_the_guard_question_drops_it() {
    let cancel = CancellationToken::new();
    let turn = guarded_fixture("requested u1", Some(cancel.clone())).await;
    running(&turn.app, &turn.id, "guard-stop").await;
    let step = execute_run(
        turn.app.clone(),
        turn.id.clone(),
        "guard-stop".into(),
        cancel,
    );
    tokio::time::timeout(TEST_TIMEOUT, step)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(turn.requests.lock().await.len(), 1);
    let run = turn.app.run(&turn.id).await.unwrap();
    assert!(run["pending"]["guard"].is_null(), "{}", run["pending"]);
    assert_eq!(run["pending"]["state"], "requested");
    turn.server.abort();
}

/// In a parallel turn the guard's answers are fetched first, without the lock and without
/// starting any call; the repeated step then holds the critical call for the user.
#[tokio::test]
async fn a_parallel_turn_asks_the_guard_before_it_starts() {
    let turn = guarded_fixture("not_requested none", None).await;
    let (app, id) = (&turn.app, &turn.id);
    let mut run = app.run(id).await.unwrap();
    run["phase"] = json!("tools");
    run["calls"] = json!([turn.call, {"type":"function_call","call_id":"time",
        "name":"get_time","arguments":"{}"}]);
    for call in run["calls"].as_array().unwrap().clone() {
        run["input"].as_array_mut().unwrap().push(call);
    }
    app.save(&mut run).await.unwrap();
    running(app, id, "guard-batch").await;
    let policy = current_workflow_policy(app).await.unwrap();
    let access = app
        .store
        .live_access(app.store.current_user_id(), "shared_default")
        .await
        .unwrap();
    let cancel = CancellationToken::new();
    for pass in 0..2 {
        let guard = app.gate.lock().await;
        let run = app.run(id).await.unwrap();
        parallel_batch::execute_parallel_batch(
            app,
            id,
            "guard-batch",
            &cancel,
            &policy,
            &access,
            run,
            guard,
        )
        .await
        .unwrap();
        if pass == 0 {
            let run = app.run(id).await.unwrap();
            assert_eq!(run["guard_answers"].as_object().unwrap().len(), 1);
            assert_eq!(run["status"], "running");
            assert!(run["pending"].is_null());
        }
    }
    assert_eq!(turn.requests.lock().await.len(), 1);
    let run = app.run(id).await.unwrap();
    assert_eq!(run["status"], "waiting_approval");
    assert_eq!(run["pending"]["call_id"], "skill-call");
    assert_eq!(run["pending"]["guard_hold"], true);
    assert_eq!(run["pending"]["guard"]["verdict"], "not_requested");
    turn.server.abort();
}

#[tokio::test]
async fn the_critical_tool_guard_holds_an_unmatched_call_even_in_auto_mode() {
    let (_app, run, requests) = guarded_turn("unclear none").await;
    assert_eq!(requests.len(), 1, "{}", run["pending"]);
    // The guard sees the user's labelled message and the call, never the agent's reasoning.
    let prompt = requests[0].to_string();
    assert!(prompt.contains("u1") && prompt.contains("save_own_skill"));
    assert_eq!(run["status"], "waiting_approval");
    assert_eq!(run["pending"]["guard_hold"], true);
    assert_eq!(run["pending"]["guard"]["verdict"], "unclear");
    assert_eq!(run["pending"]["guard"]["passed"], false);
    assert_eq!(
        run["pending"]["guard"]["line"],
        "Guard: unclear whether you asked for this"
    );
}

#[tokio::test]
async fn the_critical_tool_guard_lets_a_matched_call_run_and_records_the_request() {
    let (app, run, requests) = guarded_turn("requested u1").await;
    assert_eq!(requests.len(), 1, "{}", run["pending"]);
    assert_ne!(run["status"], "waiting_approval");
    let actions = app.store.action_list("agent:shared_default").await.unwrap();
    let action = actions
        .iter()
        .find(|a| a["tool"] == "save_own_skill")
        .expect("critical call recorded");
    assert_eq!(action["guard"]["verdict"], "requested");
    assert_eq!(action["guard"]["passed"], true);
    assert_eq!(action["request_link"], "guard");
    assert_eq!(action["requests"][0]["label"], "u1");
}

/// A critical tool approved when an automation was set up is let through in that automation's
/// runs with no guard question, in Ask mode too; a call with other values is judged and held as
/// before. (The calls end there: this fixture has no installed Automation package to run under.)
#[tokio::test]
async fn an_automations_approved_tool_is_let_through_without_asking() {
    for (only, mode, held) in [
        ("own_weekly_report", "auto", false),
        ("own_weekly_report", "ask", false),
        ("another_skill", "auto", true),
    ] {
        let turn = guarded_fixture("unclear none", None).await;
        let (app, id) = (&turn.app, &turn.id);
        let mut run = app.run(id).await.unwrap();
        let sid = run["session_id"].as_str().unwrap().to_owned();
        if mode == "ask" {
            let revision = session_mode(app, &sid).await.unwrap()["revision"].as_u64();
            let _ = session_mode_set(
                State(app.clone()),
                Path(sid.clone()),
                Json(SessionModeBody {
                    mode: "ask".into(),
                    expected_revision: revision,
                    confirm_write: true,
                }),
            )
            .await
            .unwrap();
        }
        run["module_binding"] = json!({"id":"automation","automation_id":"job",
            "critical_tools":[{"tool":"save_own_skill","purpose":"weekly","only":{"name":only}}]});
        run["phase"] = json!("tools");
        run["calls"] = json!([turn.call, {"type":"function_call","call_id":"time",
            "name":"get_time","arguments":"{}"}]);
        for call in run["calls"].as_array().unwrap().clone() {
            run["input"].as_array_mut().unwrap().push(call);
        }
        app.save(&mut run).await.unwrap();
        running(app, id, "approved").await;
        let policy = current_workflow_policy(app).await.unwrap();
        let access = app
            .store
            .live_access(app.store.current_user_id(), "shared_default")
            .await
            .unwrap();
        let mut ended = Vec::new();
        for _ in 0..=usize::from(held) {
            let guard = app.gate.lock().await;
            let run = app.run(id).await.unwrap();
            let step = parallel_batch::execute_parallel_batch(
                app,
                id,
                "approved",
                &CancellationToken::new(),
                &policy,
                &access,
                run,
                guard,
            )
            .await;
            ended.push(step.map_err(|error| error.to_string()));
        }
        let run = app.run(id).await.unwrap();
        let waits =
            run["status"] == "waiting_approval" && run["pending"]["call_id"] == "skill-call";
        assert_eq!(waits, held, "{only} {mode} {ended:?}: {run}");
        assert_eq!(turn.requests.lock().await.len(), usize::from(held));
        // The ledger's record is written once a call is let past the guard or waits.
        let actions = app.store.action_list("agent:shared_default").await.unwrap();
        let action = actions
            .iter()
            .find(|a| a["tool"] == "save_own_skill")
            .unwrap_or_else(|| panic!("no action: {ended:?} {run}"));
        assert_eq!(action["guard"]["passed"], !held);
        assert_eq!(action["guard"]["automation"] == "job", !held);
        turn.server.abort();
    }
}

/// What the guard was shown is kept with the person's answer only when the card's box was left
/// ticked, never appears in the run's public view, and goes with the chat.
#[tokio::test]
async fn a_guard_check_is_kept_as_an_example_only_by_choice() {
    for (choice, kept) in [
        (json!({"save_example":true}), true),
        (json!({"save_example":false}), false),
        (json!({}), false),
    ] {
        let turn = guarded_fixture("unclear none", None).await;
        let app = &turn.app;
        running(app, &turn.id, "example").await;
        execute_run(
            app.clone(),
            turn.id.clone(),
            "example".into(),
            CancellationToken::new(),
        )
        .await
        .unwrap();
        let run = app.run(&turn.id).await.unwrap();
        let sid = run["session_id"].as_str().unwrap().to_owned();
        let id = run["pending"]["id"].as_str().unwrap().to_owned();
        assert_eq!(run["pending"]["guard"]["can_save"], true);
        assert!(run["guard_inputs"][&id]["user_messages"].is_array());
        assert!(!public_run(&run).to_string().contains("user_messages"));
        let mut body = json!({"client_request_id":"answer","decision":"deny"});
        for (key, value) in choice.as_object().unwrap() {
            body[key] = value.clone();
        }
        let _ = approval(State(app.clone()), Path(id.clone()), Json(body))
            .await
            .unwrap();
        let after = app.run(run["id"].as_str().unwrap()).await.unwrap();
        assert!(after["guard_inputs"][&id].is_null());
        let key = format!("guard_examples:{sid}");
        let doc = app.store.get(&key).await.unwrap();
        assert_eq!(doc.is_some(), kept, "{choice}");
        if let Some(doc) = doc {
            let example = &doc["examples"][0];
            assert_eq!(example["decision"], "deny");
            assert_eq!(example["verdict"], "unclear");
            assert_eq!(example["input"]["action"]["tool"], "save_own_skill");
            app.store.delete_agent_session(&sid).await.unwrap();
            assert!(app.store.get(&key).await.unwrap().is_none());
        }
    }
}

/// A running, approved call of `name` in a new conversation, saved as the model sent it.
async fn approved_call(app: &App, ability: &str, name: &str, args: &Value) -> (String, String) {
    enable_ability(app, ability).await;
    let sid = conversation(app).await;
    let rid = queued(app, &sid).await;
    running(app, &rid, "action-id").await;
    let mut run = app.run(&rid).await.unwrap();
    run["loaded_abilities"] = json!([ability]);
    let (mode_revision, visibility, state) = ability_controls(app, &sid).await.unwrap();
    let access = app
        .store
        .live_access(app.store.current_user_id(), "shared_default")
        .await
        .unwrap();
    run["pending"] = json!({
        "id":"action-id-pending","name":name,"call_id":"action-id-call",
        "arguments":args,"digest":digest(args),
        "mode_revision":mode_revision,"visibility_revision":visibility["revision"],
        "ability_state_revision":state["revision"],"access_revision":access.revision,
        "state":"executing","decision":"consumed","human_approved":true
    });
    app.save(&mut run).await.unwrap();
    (sid, rid)
}

/// Issues #177 and #253: dispatch removes `_action` before a tool runs, so the tool's own
/// permission recheck must compare the saved call without it too. The second case is an action
/// proposed under an earlier call ID, as after a retry or a settings change during approval.
#[tokio::test]
async fn a_protected_tool_called_with_an_action_id_runs_once() {
    for proposed_earlier in [false, true] {
        let (_root, app) = fixture().await;
        let args = json!({"name":"Orders","_action":{"id":"orders-inbox"}});
        let (sid, rid) = approved_call(&app, "webhooks", "register_webhook", &args).await;
        if proposed_earlier {
            let mut run = app.run(&rid).await.unwrap();
            run["pending"]["id"] = json!("first-proposal");
            let visibility = session_agent_abilities(&app, &sid).await.unwrap();
            let held =
                crate::actions::preflight(&app, &mut run, "register_webhook", &args, &visibility)
                    .await
                    .unwrap();
            assert!(held.is_none(), "{held:?}");
            run["pending"]["id"] = json!("action-id-pending");
            app.save(&mut run).await.unwrap();
        }
        let result = tools::call(
            app.clone(),
            sid,
            rid,
            "action-id".into(),
            "register_webhook".into(),
            args,
            "action-id-pending".into(),
            0,
            CancellationToken::new(),
        )
        .await
        .unwrap();
        assert_eq!(result["status"], "success", "{:?}", result.content);
        assert_eq!(app.store.list("core_webhook:").await.unwrap().len(), 1);
        let action = app.store.action_get("orders-inbox").await.unwrap().unwrap();
        assert_eq!(action["state"], "completed");
    }
}

/// A refusal whose text starts with `invalid_arguments:` (the PERSONAL-REACH refusals among
/// them) reaches the agent as its own sentence with no effect, not as an unknown outcome.
#[tokio::test]
async fn a_tool_refusal_reaches_the_agent_as_its_sentence() {
    let (_root, app) = fixture().await;
    let args = json!({"name":"missing.txt"});
    let (sid, rid) = approved_call(&app, "user_files", "read_user_file", &args).await;
    let result = tools::call(
        app.clone(),
        sid,
        rid,
        "action-id".into(),
        "read_user_file".into(),
        args,
        "action-id-pending".into(),
        0,
        CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(result["status"], "rejected", "{:?}", result.content);
    assert_eq!(result["no_effect"], true, "{:?}", result.content);
    assert_eq!(
        result["output"], "User file not found",
        "{:?}",
        result.content
    );
}

/// The recheck of an Agent Management call sets aside only the runtime's own fields: a changed,
/// added or missing argument is still refused, and that refusal is known to have had no effect.
#[tokio::test]
async fn the_native_recheck_ignores_only_the_runtimes_own_fields() {
    let (_root, app) = fixture().await;
    let args = json!({"request":{"name":"Helper"},"_execution_mode":"foreground",
        "_repeat_of":"earlier","_repeat_reason":"second one","_action":{"id":"make-helper"}});
    let (sid, rid) = approved_call(&app, "agent_management", "create_agent", &args).await;
    let cancel = CancellationToken::new();
    let check = |pending: &'static str, args: Value| {
        let (app, sid, rid, cancel) = (app.clone(), sid.clone(), rid.clone(), cancel.clone());
        async move {
            tools::core_authority::enter(
                &app,
                &sid,
                &rid,
                "action-id",
                pending,
                "create_agent",
                &args,
                &cancel,
            )
            .await
        }
    };
    let clean = json!({"request":{"name":"Helper"}});
    check("action-id-pending", clean.clone()).await.unwrap();
    for changed in [
        json!({"request":{"name":"Other"}}),
        json!({"request":{"name":"Helper"},"extra":1}),
        json!({"request":{"name":"Helper"},"_action":{"id":"make-helper"}}),
        json!({}),
    ] {
        let error = check("action-id-pending", changed).await.unwrap_err();
        let refused = tools::failure::no_effect(&error).expect("refused before any effect");
        assert_eq!(refused["no_effect"], true);
        let settled = webagent_actions::outcome::outcome(&Ok(refused));
        assert_eq!(settled.state, "confirmed_failed");
    }
    // A retry of the same action runs under the ID of the call that first proposed it.
    assert!(check("first-attempt", clean.clone()).await.is_err());
    let mut run = app.run(&rid).await.unwrap();
    run["pending"]["action_pending_id"] = json!("first-attempt");
    app.save(&mut run).await.unwrap();
    check("first-attempt", clean.clone()).await.unwrap();
    assert!(check("first-attempt", json!({"request":{"name":"Other"}}))
        .await
        .is_err());
    // The write fence follows the same two IDs, and only while the call is executing.
    let fence = |id: &'static str| app.store.core_native_fence(&sid, &rid, id, "action-id");
    fence("action-id-pending").await.unwrap();
    fence("first-attempt").await.unwrap();
    assert!(fence("unrelated").await.is_err());
    let mut run = app.run(&rid).await.unwrap();
    run["pending"]["state"] = json!("requested");
    app.save(&mut run).await.unwrap();
    assert!(fence("first-attempt").await.is_err());
    // A stop is an interruption, not a refusal.
    cancel.cancel();
    let stopped = check("action-id-pending", clean).await.unwrap_err();
    assert!(tools::failure::no_effect(&stopped).is_none());
}

/// Release when passed (build-service README): outside Auto mode a finish asks first, so the
/// early finish a check with `then_release` asks for is refused while build work stays allowed.
#[tokio::test]
async fn then_release_needs_a_finish_that_would_not_ask() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let revision = session_mode(&app, &sid).await.unwrap()["revision"]
        .as_u64()
        .unwrap();
    let _ = session_mode_set(
        State(app.clone()),
        Path(sid.clone()),
        Json(SessionModeBody {
            mode: "ask".into(),
            expected_revision: Some(revision),
            confirm_write: true,
        }),
    )
    .await
    .unwrap();
    activate_codebase(&app, &sid).await;
    set_tool_permission(&app, "build_work", access::Permission::Auto).await;
    grant_host_admin(&app).await;
    let id = queued(&app, &sid).await;
    let mut run = app.run(&id).await.unwrap();
    run["loaded_abilities"] = json!(["codebase_admin"]);
    app.save(&mut run).await.unwrap();
    tools::administrator::host_fingerprint(&app, &sid, &id, "build_work")
        .await
        .unwrap();
    let early = tools::administrator::host_fingerprint(&app, &sid, &id, "build_work_then_release");
    assert!(early.await.is_err());
}

/// Saves `count` stopped runs in five other conversations, so they sit ahead of any later
/// run in admission order and fill the old 200-run window. Returns one of those
/// conversations for other test runs (a run must belong to an existing conversation).
async fn stale_stopped_runs(app: &App, count: usize) -> String {
    let mut chats = Vec::new();
    for _ in 0..5 {
        chats.push(conversation(app).await);
    }
    for i in 0..count {
        let mut run = json!({"id":format!("stale{i}"),"session_id":chats[i % 5],
            "agent_id":"shared_default","status":"stopped","error":"Stopped by the user"});
        app.save_override(&mut run).await.unwrap();
    }
    chats.swap_remove(0)
}

/// An approval is found by its id however many old stopped runs come before its run; an
/// unknown id is still "Approval not found". Before the status read the 205 stale runs
/// pushed the waiting run out of the window and its approval answered 404.
#[tokio::test]
async fn approval_is_found_past_two_hundred_stale_runs() {
    let (_root, app) = fixture().await;
    stale_stopped_runs(&app, 205).await;
    let sid = conversation(&app).await;
    let mut run = json!({"id":"live-wait","session_id":sid,"agent_id":"shared_default",
        "status":"waiting_approval","pending":{"id":"ap-live","name":"get_time","call_id":"c1"}});
    app.save_override(&mut run).await.unwrap();
    fn not_found<T>(result: &Result<T, ApiError>) -> bool {
        matches!(result, Err(ApiError(StatusCode::NOT_FOUND, message)) if message == "Approval not found")
    }
    let found = approval(
        State(app.clone()),
        Path("ap-live".into()),
        Json(json!({"client_request_id":"r1","decision":"deny"})),
    )
    .await;
    assert!(
        !not_found(&found),
        "the waiting run's approval must be found"
    );
    let unknown = approval(
        State(app.clone()),
        Path("ap-unknown".into()),
        Json(json!({"client_request_id":"r2","decision":"deny"})),
    )
    .await;
    assert!(not_found(&unknown));
}

/// The global shutoff stops a running run however many old stopped runs come before it.
#[tokio::test]
async fn shutoff_stops_a_live_run_past_two_hundred_stale_runs() {
    let (_root, app) = fixture().await;
    let other = stale_stopped_runs(&app, 205).await;
    let sid = conversation(&app).await;
    let mut run =
        json!({"id":"live-run","session_id":sid,"agent_id":"shared_default","status":"running"});
    app.save_override(&mut run).await.unwrap();
    // A parked run whose approval was decided keeps its mark and is indexed `parked`.
    let mut parked = json!({"id":"parked-ext","session_id":"other-chat","agent_id":"shared_default",
        "status":"waiting_external","parked":true});
    parked["session_id"] = json!(other);
    app.save_override(&mut parked).await.unwrap();
    crate::api::control(
        State(app.clone()),
        Json(json!({"client_request_id":"off","shutoff":true})),
    )
    .await
    .unwrap();
    let stopped = app.run("live-run").await.unwrap();
    assert_eq!(stopped["status"], "stopped");
    assert_eq!(stopped["error"], "Stopped by global shutoff");
    assert_eq!(app.run("parked-ext").await.unwrap()["status"], "stopped");
}

/// The orphan check keeps a parked run's placeholder open however many old stopped runs
/// come before the run, and closes it once the run has ended. Before, the 205 stale runs
/// pushed the parked run out of the window and its placeholder was cancelled.
#[tokio::test]
async fn orphan_check_keeps_a_placeholder_whose_run_sits_past_stale_runs() {
    let (_root, app) = fixture().await;
    stale_stopped_runs(&app, 205).await;
    let sid = conversation(&app).await;
    let mut run = json!({"id":"parked-run","session_id":sid,"agent_id":"shared_default",
        "status":"waiting_approval","parked":true,"pending":{"id":"ap-parked","name":"get_time","call_id":"c1"}});
    app.save_override(&mut run).await.unwrap();
    let task = json!({"id":"placeholder","user_id":app.store.current_user_id(),"session_id":sid,
        "agent_id":"shared_default","run_id":"parked-run","status":"running","detached":true,
        "parked_approval":true});
    assert!(app.store.background_cas(&task, None).await.unwrap());
    let tasks = app.store.background_scan(None).await.unwrap();
    app.engine().close_orphaned_placeholders(&tasks).await;
    let kept = app
        .store
        .background_get("placeholder")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(kept["status"], "running");
    // Once the run has ended the placeholder is closed.
    let mut ended = app.run("parked-run").await.unwrap();
    ended["status"] = json!("cancelled");
    app.save_override(&mut ended).await.unwrap();
    let tasks = app.store.background_scan(None).await.unwrap();
    app.engine().close_orphaned_placeholders(&tasks).await;
    let closed = app
        .store
        .background_get("placeholder")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(closed["status"], "cancelled");
}

/// A signed-in browser caller of the real router.
struct Signed {
    token: String,
    csrf: String,
}

/// A new active member of the default agent, optionally appointed its administrator.
async fn signed_member(app: &App, name: &str, agent_administrator: bool) -> (String, Signed) {
    use webagent_accounts_host::AccountsStore;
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
    app.store
        .assign_agent_membership(
            "admin",
            &id,
            "shared_default",
            crate::access::Relationship::Member,
            agent_administrator,
            0,
        )
        .await
        .unwrap();
    let generation = app.store.account_by_id(&id).await.unwrap().unwrap()["generation"].clone();
    let signed = sign_in(app, &id, generation).await;
    (id, signed)
}

async fn sign_in(app: &App, id: &str, generation: Value) -> Signed {
    let (token, csrf) = (crate::runtime_tests::new_cookie(), uuid());
    app.store
        .put_account_doc(
            &format!("auth:{}", crate::digest(&json!(token))),
            &json!({"user_id":id,"generation":generation,"csrf":csrf,"expires":crate::now()+3600}),
        )
        .await
        .unwrap();
    Signed { token, csrf }
}

async fn decide_as(app: &App, caller: &Signed, approval_id: &str) -> StatusCode {
    let request = axum::http::Request::builder()
        .method("POST")
        .uri(format!("/api/v3/approvals/{approval_id}/decision"))
        .header("content-type", "application/json")
        .header("cookie", format!("v3_session={}", caller.token))
        .header("x-csrf-token", &caller.csrf)
        .body(Body::from(
            json!({"client_request_id":uuid(),"decision":"deny"}).to_string(),
        ))
        .unwrap();
    crate::router(app.clone())
        .oneshot(request)
        .await
        .unwrap()
        .status()
}

/// A pending approval naming neither `authorization.owner_user_id` nor `requester_user_id` is
/// decided only by the owner of the store keeping it. A participant finds it through the shared
/// directory and is refused (403); staff and an appointed agent administrator who are not
/// participants never find it, since `shared_sessions_for` lists only owned and joined chats
/// (404). The run stays waiting until the owner decides.
#[tokio::test]
async fn an_unattributed_approval_is_decided_only_by_its_store_owner() {
    use webagent_chat_host_storage::SharedChatStore;
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let owner = app.store.current_user_id().to_owned();
    app.store
        .register_shared_session(&owner, &sid, "shared_default")
        .await
        .unwrap();
    let mut run = json!({"id":"unattributed-wait","session_id":sid,"agent_id":"shared_default",
        "status":"waiting_approval","pending":{"id":"ap-unattributed","name":"get_time","call_id":"c1"}});
    app.save_override(&mut run).await.unwrap();
    let (participant_id, participant) = signed_member(&app, "approval_participant", false).await;
    share_chats(&app, true).await;
    assert!(app.store.shared_join(&sid, &participant_id).await.unwrap());
    let (_, agent_admin) = signed_member(&app, "approval_agent_admin", true).await;
    let (_, staff) = signed_member(&app, "approval_staff", false).await;
    assert_eq!(
        decide_as(&app, &participant, "ap-unattributed").await,
        StatusCode::FORBIDDEN
    );
    for outsider in [&agent_admin, &staff] {
        let status = decide_as(&app, outsider, "ap-unattributed").await;
        assert!(
            matches!(status, StatusCode::FORBIDDEN | StatusCode::NOT_FOUND),
            "{status}"
        );
    }
    assert_eq!(
        app.run("unattributed-wait").await.unwrap()["status"],
        "waiting_approval"
    );
    let owner_caller = sign_in(&app, &owner, json!("fixture-generation")).await;
    let status = decide_as(&app, &owner_caller, "ap-unattributed").await;
    assert!(
        !matches!(status, StatusCode::FORBIDDEN | StatusCode::NOT_FOUND),
        "{status}"
    );
}
