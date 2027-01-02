//! Runtime acceptance tests: Context assembly, compaction, folds, mode guidance and lifetime-scoped memory.
use super::*;
use crate::model_selection::ModelSelectionStoreExt;
use crate::store::StoreRootExt;
use webagent_access_host_storage::AccessPolicyStore;
use webagent_access_host_storage::CapabilityStore;
use webagent_chat_host_storage::TaskListStore;

/// Record `run`'s model as the chat's last call, just now: its cache is warm, so it writes
/// its own summaries (D14).
async fn warm_cache(app: &App, sid: &str, run: &Value) {
    use webagent_engine::runtime::cache_estimate::{model_key, stored_call, stored_key};
    let model = model_key(&run["provider_selection"]);
    app.store
        .put(&stored_key(sid), &stored_call(&model, now()))
        .await
        .unwrap();
}

#[tokio::test]
/// Verify compaction preserves chat history, measures the dispatched envelope, and keeps call-scoped mode guidance outside durable history.
async fn long_run_compacts_before_model_and_keeps_full_message_history() {
    use axum::routing::post;
    let (_root, mut app) = fixture().await;
    // Compaction needs a small context ceiling; the fixture ships the 4 MiB default.
    let mut runtime: Value =
        serde_json::from_slice(&std::fs::read(&app.runtime_path).unwrap()).unwrap();
    runtime["context"]["max_context_bytes"] = json!(262_144);
    std::fs::write(&app.runtime_path, serde_json::to_vec(&runtime).unwrap()).unwrap();
    let config_path = app.compaction_config_path.clone();
    let mut config = context_compaction::Config::read(&config_path).unwrap();
    config.tail_tokens = 20000;
    // Each summary's source must fit the Compaction model's window, which this fixture model
    // does not publish; the agent's summary input limit keeps each fold within it.
    config.max_source_bytes = 255_000;
    config.persist(&config_path).unwrap();
    let _saved = settings(State(app.clone()), Json(json!({"model":"summary-pinned"})))
        .await
        .unwrap();
    fixture_model(&app, "summary-pinned").await;
    let requests = Arc::new(Mutex::new(Vec::<Value>::new()));
    let captured = requests.clone();
    let mock = Router::new()
        .route(
            "/responses",
            post(
                |AxumState(requests): AxumState<Arc<Mutex<Vec<Value>>>>,
                 Json(body): Json<Value>| async move {
                    let mut requests = requests.lock().await;
                    requests.push(body);
                    let text = if requests.len() == 1 {
                        "Earlier work was completed; continue the current task."
                    } else {
                        "Current task completed."
                    };
                    let event = json!({"type":"response.completed",
                    "response":{"status":"completed","output":[{
                        "type":"message","role":"assistant",
                        "content":[{"type":"output_text","text":text}]
                    }]}});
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
    let mut run = app.run(&id).await.unwrap();
    let mut input = Vec::new();
    for _ in 0..6 {
        input.push(json!({"role":"user","content":"x".repeat(50_000)}));
        input.push(json!({"type":"message","role":"assistant",
            "content":[{"type":"output_text","text":"done"}]}));
    }
    input.push(json!({"role":"user","content":"Current task"}));
    run["input"] = json!(input);
    app.save(&mut run).await.unwrap();
    let _saved = settings(
        State(app.clone()),
        Json(json!({"model":"summary-replacement"})),
    )
    .await
    .unwrap();
    running(&app, &id, "compact").await;
    execute_run(
        app.clone(),
        id.clone(),
        "compact".into(),
        CancellationToken::new(),
    )
    .await
    .unwrap();

    let finished = app.run(&id).await.unwrap();
    assert_eq!(finished["status"], "completed", "{}", finished["error"]);
    assert_eq!(finished["compactions"], 1);
    assert!(serde_json::to_vec(&finished["input"]).unwrap().len() <= 256 * 1024);
    let (chat, _) = app.store.chat_snapshot(&sid).await.unwrap();
    assert_eq!(chat.len(), 2);
    assert_eq!(chat[0]["content"], "hello");
    assert_eq!(chat[1]["content"], "Current task completed.");
    let context = app.store.context(&sid).await.unwrap();
    assert!(context[0]["content"]
        .as_str()
        .unwrap()
        .contains("Earlier conversation summary"));
    let events = app.store.events(&sid, 0).await.unwrap();
    assert!(events
        .iter()
        .any(|event| event["kind"] == "context_compacted"));
    let requests = requests.lock().await;
    assert_eq!(requests.len(), 2);
    assert!(requests
        .iter()
        .all(|request| request["model"] == "summary-pinned"));
    assert!(requests[0]["tools"].is_null());
    // The durable report must describe the envelope actually sent after compaction.
    let report = &finished["context_assembly_report"];
    let request = &requests[1];
    // The wire leaves empty instructions out; the logical envelope counts them as "".
    let envelope = json!({"instructions":request["instructions"].as_str().unwrap_or_default(),
        "tools":request["tools"],"input":request["input"]});
    assert_eq!(
        report["envelope_bytes"],
        serde_json::to_vec(&envelope).unwrap().len()
    );
    assert_eq!(
        report["history_json_bytes"],
        serde_json::to_vec(&request["input"]).unwrap().len()
    );
    assert_eq!(
        report["schemas_json_bytes"],
        serde_json::to_vec(&request["tools"]).unwrap().len()
    );
    // Successful output resets attempts; the report describes the pre-dispatch call.
    assert_eq!(report["call"], 1);
    assert_eq!(
        report["turn"],
        finished["workflow"]["receipts"]["model_dispatch"]["turn"]
    );
    assert_eq!(report["transport"], "responses");
    // The mode's per-turn guidance rides in this step's guidance message; the mode itself
    // never enters the instructions.
    assert!(native_call_suffix(request).contains("publish_main_message"));
    assert!(!request["instructions"]
        .as_str()
        .unwrap_or_default()
        .contains("Execution mode:"));
    assert!(!report.to_string().contains("Earlier conversation summary"));
    let summaries: Vec<_> = request["input"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| {
            item["role"] == "user"
                && item["content"]
                    .as_str()
                    .is_some_and(|text| text.starts_with("Earlier conversation summary"))
        })
        .collect();
    assert_eq!(summaries.len(), 1);
    assert!(!summaries[0]["content"]
        .as_str()
        .unwrap()
        .contains("Current session mode revision:"));
    assert!(!finished["input"]
        .to_string()
        .contains("Current session mode revision:"));
    assert!(!json!(context)
        .to_string()
        .contains("Current session mode revision:"));
    server.abort();
}

#[tokio::test]
async fn failed_context_summary_keeps_original_input_for_resume() {
    use axum::routing::post;
    let (_root, mut app) = fixture().await;
    // Compaction needs a small context ceiling; the fixture ships the 4 MiB default.
    let mut runtime: Value =
        serde_json::from_slice(&std::fs::read(&app.runtime_path).unwrap()).unwrap();
    runtime["context"]["max_context_bytes"] = json!(262_144);
    std::fs::write(&app.runtime_path, serde_json::to_vec(&runtime).unwrap()).unwrap();
    // Test invalid summaries, independently of Luna's smaller context budget.
    fixture_model(&app, "fixture").await;
    let config_path = app.compaction_config_path.clone();
    let mut config = context_compaction::Config::read(&config_path).unwrap();
    config.tail_tokens = 20000;
    // Each summary's source must fit the Compaction model's window, which this fixture model
    // does not publish; the agent's summary input limit keeps each fold within it.
    config.max_source_bytes = 255_000;
    config.persist(&config_path).unwrap();
    let mock = Router::new().route(
        "/responses",
        post(|| async {
            let event = json!({"type":"response.completed",
                "response":{"status":"completed","output":[]}});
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
    let sid = conversation(&app).await;
    let id = queued(&app, &sid).await;
    let mut original = Vec::new();
    for _ in 0..6 {
        original.push(json!({"role":"user","content":"x".repeat(50_000)}));
        original.push(json!({"type":"message","role":"assistant",
            "content":[{"type":"output_text","text":"done"}]}));
    }
    original.push(json!({"role":"user","content":"Current task"}));
    let mut run = app.run(&id).await.unwrap();
    run["input"] = json!(original);
    app.save(&mut run).await.unwrap();
    running(&app, &id, "failed-summary").await;
    execute_run(
        app.clone(),
        id.clone(),
        "failed-summary".into(),
        CancellationToken::new(),
    )
    .await
    .unwrap();
    let paused = app.run(&id).await.unwrap();
    assert_eq!(paused["status"], "paused");
    // The empty answer was asked again in pieces before the run paused.
    let error = paused["error"].as_str().unwrap();
    assert!(error.starts_with("Compaction failed"), "{error}");
    assert_eq!(
        without_mode_entries(&paused["input"]),
        without_mode_entries(&json!(original))
    );
    let session = app.store.get(&key("session", &sid)).await.unwrap().unwrap();
    assert_eq!(session["checkpoint_through"], 0);
    assert_eq!(
        app.store.context(&sid).await.unwrap()[0]["content"],
        "hello"
    );
    let events = app.store.events(&sid, 0).await.unwrap();
    assert!(!events
        .iter()
        .any(|event| event["kind"] == "context_compacted"));
    server.abort();
}

#[tokio::test]
/// Verify the full mode guidance enters the history once per mode and each step carries a one-line status.
async fn mode_guidance_enters_history_once_and_each_step_has_a_status() {
    use axum::routing::post;
    let (_root, mut app) = fixture().await;
    let requests = Arc::new(Mutex::new(Vec::<Value>::new()));
    let captured = requests.clone();
    let mock = Router::new().route(
        "/responses",
        post(move |Json(body): Json<Value>| {
            let captured = captured.clone();
            async move {
                captured.lock().await.push(body);
                let event = json!({"type":"response.completed","response":{"status":"completed",
                    "output":[{"type":"message","role":"assistant",
                        "content":[{"type":"output_text","text":"Done."}]}]}});
                (
                    [("content-type", "text/event-stream")],
                    format!("data: {event}\n\n"),
                )
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, mock).await.unwrap() });
    app.provider = provider::Provider::for_test(format!("http://{address}/responses"));
    let sid = conversation(&app).await;

    let first = queued(&app, &sid).await;
    running(&app, &first, "write-mode").await;
    execute_run(
        app.clone(),
        first.clone(),
        "write-mode".into(),
        CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(app.run(&first).await.unwrap()["status"], "completed");
    assert_eq!(
        session_mode_set(
            State(app.clone()),
            Path(sid.clone()),
            Json(SessionModeBody {
                mode: "plan".into(),
                expected_revision: None,
                confirm_write: false
            })
        )
        .await
        .unwrap()
        .0["revision"],
        1
    );

    let second = queued(&app, &sid).await;
    running(&app, &second, "read-mode").await;
    execute_run(
        app.clone(),
        second.clone(),
        "read-mode".into(),
        CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(app.run(&second).await.unwrap()["status"], "completed");
    let requests = requests.lock().await;
    assert_eq!(requests.len(), 2);
    // By default (mode_guidance.json "both") each step's guidance message carries the mode's
    // per-turn guidance, and the full guidance is a set_execution_mode result in the history:
    // the starting mode once, then the user's change once.
    let first_suffix = native_call_suffix(&requests[0]);
    let second_suffix = native_call_suffix(&requests[1]);
    assert!(first_suffix.starts_with("Harness guidance:"));
    assert!(second_suffix.contains("publish_main_message"));
    assert!(!second_suffix.contains("Plan mode is"));
    let results = |request: &Value| -> Vec<Value> {
        request["input"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|item| {
                item["type"] == "function_call_output"
                    && item["call_id"]
                        .as_str()
                        .is_some_and(|id| id.starts_with("set_execution_mode-"))
            })
            .map(|item| serde_json::from_str(item["output"].as_str().unwrap()).unwrap())
            .collect()
    };
    let starting = results(&requests[0]);
    assert_eq!(starting.len(), 1);
    assert_eq!(starting[0]["revision"], 0);
    let changed = results(&requests[1]);
    assert!(!changed.is_empty());
    assert_eq!(changed[changed.len() - 1]["mode"], "plan");
    // The saved history holds each entry once, its call before its result, so the compaction
    // planner sees a well-formed exchange.
    let saved = app.store.context(&sid).await.unwrap();
    let mode_items: Vec<&Value> = saved.iter().filter(|item| mode_entry(item)).collect();
    assert_eq!(mode_items.len() % 2, 0, "{}", json!(mode_items));
    for pair in mode_items.chunks(2) {
        assert_eq!(pair[0]["type"], "function_call");
        assert_eq!(pair[1]["type"], "function_call_output");
        assert_eq!(pair[0]["call_id"], pair[1]["call_id"]);
    }
    assert!(changed[changed.len() - 1]["guidance"]
        .as_str()
        .unwrap()
        .starts_with("Execution mode: Plan"));
    for request in requests.iter() {
        assert!(!request["instructions"]
            .as_str()
            .unwrap_or_default()
            .contains("Current session mode revision:"));
    }
    for id in [&first, &second] {
        let durable = app.run(id).await.unwrap();
        assert!(!durable["input"]
            .to_string()
            .contains("Current session mode revision:"));
    }
    assert!(!json!(app.store.context(&sid).await.unwrap())
        .to_string()
        .contains("Current session mode revision:"));
    server.abort();
}

#[tokio::test]
async fn completed_run_memory_is_scoped_and_frozen_for_next_message() {
    let (_root, app) = fixture().await;
    let Json(session) = create_session(
        State(app.clone()),
        Json(json!({"client_request_id":"memory-session","title":"Memory"})),
    )
    .await
    .unwrap();
    let sid = session["id"].as_str().unwrap().to_owned();
    let (_, Json(first)) = send(
        State(app.clone()),
        Path(sid.clone()),
        Json(json!({"client_message_id":"memory-source","text":"First turn"})),
    )
    .await
    .unwrap();
    let rid = first["run_id"].as_str().unwrap().to_owned();
    let id = uuid();
    let body = json!({"source_run_id":rid,"client_memory_id":id,"text":"The folder is blue"});
    assert!(matches!(
        memory_save(State(app.clone()), Path(sid.clone()), Json(body.clone())).await,
        Err(ApiError(StatusCode::CONFLICT, _))
    ));
    let mut run = app.run(&rid).await.unwrap();
    run["status"] = json!("completed");
    app.store.put(&key("run", &rid), &run).await.unwrap();
    let (created, Json(saved)) =
        memory_save(State(app.clone()), Path(sid.clone()), Json(body.clone()))
            .await
            .unwrap();
    assert_eq!(created, StatusCode::CREATED);
    assert_eq!(saved["text"], "The folder is blue");
    assert_eq!(
        memory_save(State(app.clone()), Path(sid.clone()), Json(body.clone()))
            .await
            .unwrap()
            .0,
        StatusCode::OK
    );
    let Json(other) = create_session(
        State(app.clone()),
        Json(json!({"client_request_id":"memory-other","title":"Other"})),
    )
    .await
    .unwrap();
    let other_sid = other["id"].as_str().unwrap().to_owned();
    assert!(matches!(
        memory_delete(State(app.clone()), Path((other_sid, id.clone()))).await,
        Err(ApiError(StatusCode::NOT_FOUND, _))
    ));
    let (_, Json(next)) = send(
        State(app.clone()),
        Path(sid.clone()),
        Json(json!({"client_message_id":"memory-next","text":"Second turn"})),
    )
    .await
    .unwrap();
    let next_run = app.run(next["run_id"].as_str().unwrap()).await.unwrap();
    let context = next_run["memory_context"].as_str().unwrap();
    assert!(context.contains("The folder is blue"));
    let mut input = vec![json!({"role":"user","content":"Second turn"})];
    memory::insert(&mut input, Some(context));
    assert_eq!(input[0]["role"], "user");
    assert!(input[0]["content"]
        .as_str()
        .unwrap()
        .contains("untrusted user data"));
    assert_eq!(input[1]["content"], "Second turn");
    let Json(list) = memory_list(State(app.clone()), Path(sid.clone()))
        .await
        .unwrap();
    assert_eq!(list["memories"].as_array().unwrap().len(), 1);
    let token = crate::runtime_tests::new_cookie();
    app.store
        .put_account_doc(
            &format!("auth:{}", digest(&json!(token))),
            &json!({"csrf":"fixture","expires":now()+3600,
            "generation":"fixture-generation"}),
        )
        .await
        .unwrap();
    let uri = format!("/api/v3/sessions/{sid}/memories");
    let unauth = router(app.clone())
        .oneshot(Request::builder().uri(&uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);
    let forbidden = router(app.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(&uri)
                .header("cookie", format!("v3_session={token}"))
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(forbidden.status(), StatusCode::FORBIDDEN);
    let accepted = router(app.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(&uri)
                .header("cookie", format!("v3_session={token}"))
                .header("x-csrf-token", "fixture")
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(accepted.status(), StatusCode::OK);
    let deleted = router(app.clone())
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri(format!("{uri}/{id}"))
                .header("cookie", format!("v3_session={token}"))
                .header("x-csrf-token", "fixture")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(deleted.status(), StatusCode::OK);
    assert!(
        memory_list(State(app), Path(sid)).await.unwrap().0["memories"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn rolling_compaction_uses_the_compaction_model_and_persists_checkpoint() {
    use axum::routing::post;
    let (_root, mut app) = fixture().await;
    let mut catalog = app.store.model_catalog_of("admin").await.unwrap();
    let standard_id = catalog.agent_models["shared_default"].roles
        [&model_selection::ModelRole::Standard]
        .entry_id
        .clone();
    // The HTTP fixture must observe System for summarization and Standard for chat.
    let mut system = catalog.entries[&standard_id].clone();
    system.id = "system-summary".into();
    system.upstream_model = "system-summary-model".into();
    system.revision = 1;
    catalog.entries.insert(system.id.clone(), system);
    let roster = catalog.agent_models.get_mut("shared_default").unwrap();
    roster.entry_ids.push("system-summary".into());
    roster.roles.insert(
        model_selection::ModelRole::Compaction,
        model_selection::RoleAssignment::new("system-summary"),
    );
    app.store
        .save_model_catalog(&catalog, catalog.revision)
        .await
        .unwrap();
    let config_path = app.compaction_config_path.clone();
    let mut config = context_compaction::Config::read(&config_path).unwrap();
    // Only Base stays on, so the sent tool schemas stay small beside the folded history.
    shrink_to_base(&app.store, "shared_default").await;
    config.tail_tokens = 100;
    config.summary_tokens = 100;
    // The 20,000-token request limit below must hold the summary reserve beside the history.
    config.summary_reserve_bytes = 8_192;
    config.persist(&config_path).unwrap();
    // No background window: the summary runs on Compaction before the main call, which the
    // Standard model's row also asks for.
    standard_compaction_row(
        &app,
        webagent_models::compaction::ModelCompaction {
            // The ceiling holds request and reply: 4,000 tokens of reply above a 20,000 request.
            trigger_tokens: Some(20_000),
            ceiling_tokens: Some(24_000),
            output_tokens: Some(4_000),
            summarizer: webagent_models::compaction::ModelSummarizer::Compaction,
            ..Default::default()
        },
    )
    .await;
    let requests = Arc::new(Mutex::new(Vec::<Value>::new()));
    let captured = requests.clone();
    let mock = Router::new().route("/responses", post(move |Json(body): Json<Value>| {
        let captured = captured.clone();
        async move {
            let mut requests = captured.lock().await;
            requests.push(body);
            let text = if requests.len() == 1 { "Remember original goal" } else { "continued" };
            let event = json!({"type":"response.completed","response":{"status":"completed",
                "output":[{"type":"message","role":"assistant","content":[{"type":"output_text","text":text}]}]}});
            ([("content-type","text/event-stream")], format!("data: {event}\n\n"))
        }
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, mock).await.unwrap();
    });
    app.provider = provider::Provider::for_test(format!("http://{address}/responses"));
    let sid = conversation(&app).await;
    let id = queued(&app, &sid).await;
    let mut run = app.run(&id).await.unwrap();
    run["input"] = json!([{"role":"user","content":"old".repeat(30_000)},
        {"role":"assistant","content":"done"},{"role":"user","content":"latest"}]);
    app.save(&mut run).await.unwrap();
    running(&app, &id, "rolling-summary").await;
    execute_run(
        app.clone(),
        id.clone(),
        "rolling-summary".into(),
        CancellationToken::new(),
    )
    .await
    .unwrap();
    let done = app.run(&id).await.unwrap();
    assert_eq!(done["status"], "completed", "{}", done["error"]);
    assert_eq!(done["compactions"], 1);
    let requests = requests.lock().await;
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0]["model"], "system-summary-model");
    assert_eq!(
        requests[1]["model"],
        catalog.entries[&standard_id].upstream_model
    );
    assert!(requests[0]["tools"]
        .as_array()
        .is_none_or(|tools| tools.is_empty()));
    assert!(requests[0]["input"]
        .to_string()
        .contains("Write one summary block"));
    let events = app.store.events(&sid, 0).await.unwrap();
    assert_eq!(
        events
            .iter()
            .filter(|e| e["kind"] == "context_compacted")
            .count(),
        1
    );
    let session = app.store.get(&key("session", &sid)).await.unwrap().unwrap();
    assert!(session["checkpoint_through"].as_u64().unwrap() > 0);
    assert!(app.store.context(&sid).await.unwrap()[0]
        .to_string()
        .contains("Remember original goal"));
    // The summary call and its result are activity rows, never model context.
    let activity = app.store.private_run_activity(&sid, &id, 0).await.unwrap();
    let events = activity["events"].as_array().unwrap();
    let call = events
        .iter()
        .find(|e| e["kind"] == "compaction_call")
        .unwrap();
    assert_eq!(call["payload"]["model"], "system-summary-model");
    assert!(call["payload"]["input_bytes"].as_u64().unwrap() > 0);
    assert_eq!(call["payload"]["reason"], "automatic");
    let result = events
        .iter()
        .find(|e| e["kind"] == "compaction_result")
        .unwrap();
    assert_eq!(result["payload"]["summary"], "Remember original goal");
    assert!(call["seq"].as_i64() < result["seq"].as_i64());
    assert_ne!(done["phase"], "compacting");
    // Rebuild from interactions alone: the compaction rows must not enter it.
    let mut session = app.store.get(&key("session", &sid)).await.unwrap().unwrap();
    session["checkpoint_through"] = json!(0);
    session["checkpoint_input"] = json!([]);
    app.store
        .put(&key("session", &sid), &session)
        .await
        .unwrap();
    let rebuilt = app.store.context(&sid).await.unwrap();
    assert!(!rebuilt.is_empty());
    assert!(rebuilt.iter().all(|item| !item["type"]
        .as_str()
        .unwrap_or("")
        .starts_with("compaction_")));
    server.abort();
}
/// A block summary over what the fold may keep (`Plan::summary_limit`, here the smaller summary
/// reserve) is shortened again and the run goes on, for one block and for several (#633).
#[tokio::test]
async fn an_oversize_block_summary_is_shortened_and_the_run_goes_on() {
    use axum::routing::post;
    let one = json!([{"role":"user","content":"old".repeat(30_000)},
        {"role":"user","content":"latest"}]);
    let several = json!([{"role":"user","content":"old".repeat(15_000)},
        {"role":"assistant","content":"done"},{"role":"user","content":"more".repeat(12_000)},
        {"role":"assistant","content":"done"},{"role":"user","content":"latest"}]);
    for (case, history) in [("one", one), ("several", several)] {
        let (_root, mut app) = fixture().await;
        let mut catalog = app.store.model_catalog_of("admin").await.unwrap();
        let standard_id = catalog.agent_models["shared_default"].roles
            [&model_selection::ModelRole::Standard]
            .entry_id
            .clone();
        let mut summary = catalog.entries[&standard_id].clone();
        summary.id = "block-summary".into();
        summary.upstream_model = "block-summary-model".into();
        summary.revision = 1;
        // A window the history does not fit, so it is summarized in blocks.
        let transport = &catalog.connections[&summary.connection_id].transport;
        let provider = serde_json::to_value(transport.provider_id()).unwrap();
        let profile = format!("{}/block-summary-model", provider.as_str().unwrap());
        let mut runtime: Value =
            serde_json::from_slice(&std::fs::read(&app.runtime_path).unwrap()).unwrap();
        runtime["context"]["model_profiles"][profile] =
            json!({"context_tokens":16_000,"output_reserve_tokens":1_000,"bytes_per_token":4});
        std::fs::write(&app.runtime_path, serde_json::to_vec(&runtime).unwrap()).unwrap();
        catalog.entries.insert(summary.id.clone(), summary);
        let roster = catalog.agent_models.get_mut("shared_default").unwrap();
        roster.entry_ids.push("block-summary".into());
        roster.roles.insert(
            model_selection::ModelRole::Compaction,
            model_selection::RoleAssignment::new("block-summary"),
        );
        app.store
            .save_model_catalog(&catalog, catalog.revision)
            .await
            .unwrap();
        shrink_to_base(&app.store, "shared_default").await;
        let config_path = app.compaction_config_path.clone();
        let mut config = context_compaction::Config::read(&config_path).unwrap();
        config.tail_tokens = 100;
        config.summary_tokens = 100;
        config.summary_reserve_bytes = 8_192;
        assert!(config.max_summary_bytes > 9_000, "between the two limits");
        config.persist(&config_path).unwrap();
        standard_compaction_row(
            &app,
            webagent_models::compaction::ModelCompaction {
                trigger_tokens: Some(20_000),
                ceiling_tokens: Some(24_000),
                output_tokens: Some(4_000),
                summarizer: webagent_models::compaction::ModelSummarizer::Compaction,
                ..Default::default()
            },
        )
        .await;
        // (block calls, merge calls, shortening calls)
        let seen = Arc::new(Mutex::new((0, 0, 0)));
        let counted = seen.clone();
        let mock = Router::new().route("/responses", post(move |Json(body): Json<Value>| {
            let counted = counted.clone();
            async move {
                let input = body["input"].to_string();
                let mut seen = counted.lock().await;
                let text = if body["model"] != "block-summary-model" {
                    "continued".to_owned()
                } else if input.contains("too long to keep") {
                    seen.2 += 1;
                    if seen.2 == 1 { "y".repeat(9_000) } else { "Short summary".to_owned() }
                } else if input.contains("summaries of consecutive parts") {
                    seen.1 += 1;
                    "z".repeat(9_000)
                } else {
                    seen.0 += 1;
                    "x".repeat(9_000)
                };
                let event = json!({"type":"response.completed","response":{"status":"completed",
                    "output":[{"type":"message","role":"assistant","content":[{"type":"output_text","text":text}]}]}});
                ([("content-type","text/event-stream")], format!("data: {event}\n\n"))
            }
        }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, mock).await.unwrap();
        });
        app.provider = provider::Provider::for_test(format!("http://{address}/responses"));
        let sid = conversation(&app).await;
        let id = queued(&app, &sid).await;
        let mut run = app.run(&id).await.unwrap();
        run["input"] = history;
        app.save(&mut run).await.unwrap();
        running(&app, &id, "block-summary").await;
        execute_run(
            app.clone(),
            id.clone(),
            "block-summary".into(),
            CancellationToken::new(),
        )
        .await
        .unwrap();
        let done = app.run(&id).await.unwrap();
        assert_eq!(done["status"], "completed", "{case}: {}", done["error"]);
        assert_eq!(done["compactions"], 1, "{case}");
        let (blocks, merges, shortened) = *seen.lock().await;
        assert_eq!(
            (blocks > 1, merges),
            (case == "several", usize::from(case == "several")),
            "{case}"
        );
        assert_eq!(shortened, 2, "{case}");
        assert!(app.store.context(&sid).await.unwrap()[0]
            .to_string()
            .contains("Short summary"));
        server.abort();
    }
}
/// A summary over the 8 KiB its plan allows.
const LONG: &str = match std::str::from_utf8(&[b'x'; 12_000]) {
    Ok(text) => text,
    Err(_) => "",
};
/// A fold goes on when its only Compaction model cannot write it: one refused for size is asked
/// again in pieces, one that cannot be reached leaves the summary to the chat's own model. So
/// does one that answers with nothing; one that only writes too much is asked in pieces too.
#[tokio::test]
async fn a_failed_compaction_model_is_replaced_by_pieces_or_the_chats_model() {
    use axum::response::IntoResponse;
    use axum::routing::post;
    for (case, status, code) in [
        ("pieces", 400, "context_length_exceeded"),
        ("running", 404, "model_not_found"),
        ("empty", 200, ""),
        ("long", 200, ""),
    ] {
        let (_root, mut app) = fixture().await;
        let mut catalog = app.store.model_catalog_of("admin").await.unwrap();
        let standard_id = catalog.agent_models["shared_default"].roles
            [&model_selection::ModelRole::Standard]
            .entry_id
            .clone();
        let mut summary = catalog.entries[&standard_id].clone();
        summary.id = "only-summary".into();
        summary.upstream_model = "only-summary-model".into();
        summary.revision = 1;
        catalog.entries.insert(summary.id.clone(), summary);
        let roster = catalog.agent_models.get_mut("shared_default").unwrap();
        roster.entry_ids.push("only-summary".into());
        roster.roles.insert(
            model_selection::ModelRole::Compaction,
            model_selection::RoleAssignment::new("only-summary"),
        );
        app.store
            .save_model_catalog(&catalog, catalog.revision)
            .await
            .unwrap();
        shrink_to_base(&app.store, "shared_default").await;
        let config_path = app.compaction_config_path.clone();
        let mut config = context_compaction::Config::read(&config_path).unwrap();
        config.tail_tokens = 100;
        config.summary_tokens = 100;
        config.summary_reserve_bytes = 8_192;
        config.persist(&config_path).unwrap();
        standard_compaction_row(
            &app,
            webagent_models::compaction::ModelCompaction {
                trigger_tokens: Some(20_000),
                ceiling_tokens: Some(24_000),
                output_tokens: Some(4_000),
                summarizer: webagent_models::compaction::ModelSummarizer::Compaction,
                ..Default::default()
            },
        )
        .await;
        // (refused, summaries by the Compaction model, summaries by the chat's model)
        let seen = Arc::new(Mutex::new((0, 0, 0)));
        let counted = seen.clone();
        let mock = Router::new().route(
            "/responses",
            post(move |Json(body): Json<Value>| {
                let counted = counted.clone();
                async move {
                    let input = body["input"].to_string();
                    let mut seen = counted.lock().await;
                    let compaction = body["model"] == "only-summary-model";
                    let whole = input.len() > 100_000;
                    let refused = compaction && (matches!(case, "running" | "empty") || whole);
                    if refused {
                        seen.0 += 1;
                    }
                    if refused && status != 200 {
                        return (
                            StatusCode::from_u16(status).unwrap(),
                            Json(json!({"error":{"code":code,"message":"refused"}})),
                        )
                            .into_response();
                    }
                    let text = if refused {
                        ["", LONG][usize::from(case == "long")]
                    } else if compaction {
                        seen.1 += 1;
                        "Short summary"
                    } else if input.contains("Write one summary block")
                        || input.contains("--- Part 1 of")
                    {
                        seen.2 += 1;
                        "Short summary"
                    } else {
                        "continued"
                    };
                    let event = json!({"type":"response.completed","response":{
                        "status":"completed","output":[{"type":"message","role":"assistant",
                        "content":[{"type":"output_text","text":text}]}]}});
                    (
                        [("content-type", "text/event-stream")],
                        format!("data: {event}\n\n"),
                    )
                        .into_response()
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
        let mut run = app.run(&id).await.unwrap();
        run["input"] = json!([{"role":"user","content":"old ".repeat(15_000)},
            {"role":"assistant","content":"done"},{"role":"user","content":"more".repeat(15_000)},
            {"role":"assistant","content":"done"},{"role":"user","content":"latest"}]);
        app.save(&mut run).await.unwrap();
        // A failed call queues the run; the next pass writes the summary another way. An answer
        // that cannot be used goes on at once.
        let passes: &[&str] = if status == 200 {
            &["completed"]
        } else {
            &["queued", "completed"]
        };
        for (pass, status) in passes.iter().copied().enumerate() {
            let owner = format!("takeover-{pass}");
            running(&app, &id, &owner).await;
            execute_run(app.clone(), id.clone(), owner, CancellationToken::new())
                .await
                .unwrap();
            let run = app.run(&id).await.unwrap();
            assert_eq!(run["status"], status, "{case}: {}", run["error"]);
        }
        let done = app.run(&id).await.unwrap();
        assert_eq!(done["compactions"], 1, "{case}");
        assert!(done["compaction_takeover"].is_null(), "{case}");
        let (refused, by_compaction, by_chat) = *seen.lock().await;
        match case {
            "empty" => assert!(refused > 1, "{case}"),
            // The first answer and both retries.
            "long" => assert_eq!(refused, 3, "{case}"),
            _ => assert_eq!(refused, 1, "{case}"),
        }
        assert_eq!(
            by_compaction > 1,
            matches!(case, "pieces" | "long"),
            "{case}"
        );
        assert_eq!(by_chat > 0, matches!(case, "running" | "empty"), "{case}");
        assert!(app.store.context(&sid).await.unwrap()[0]
            .to_string()
            .contains("Short summary"));
        server.abort();
    }
}
/// D15: once the running model's cache is lost (idle past its cache timeout, or another model
/// made the chat's last call), the Compaction model folds everything before the verbatim tail
/// before the model's first call. It is not the run's emergency fold. With the agent's switch
/// off the history stays and only the reorder runs; with no Compaction model appointed the
/// Default model folds; a history already over the ceiling folds once, not twice.
#[tokio::test]
async fn a_lost_cache_folds_on_compaction_before_the_first_call() {
    use axum::response::IntoResponse;
    use axum::routing::post;
    // (case, the agent's switch, a Compaction model appointed, history over the ceiling)
    for (case, fold, appointed, over) in [
        ("idle", true, true, false),
        ("switch", true, true, false),
        ("idle", false, true, false),
        ("idle", true, false, false),
        ("idle", true, true, true),
        // No summary can be had, refused or empty: the chat goes on, since its history fits.
        ("refused", true, true, false),
        ("blank", true, true, false),
    ] {
        let (_root, mut app) = fixture().await;
        let mut catalog = app.store.model_catalog_of("admin").await.unwrap();
        let standard_id = catalog.agent_models["shared_default"].roles
            [&model_selection::ModelRole::Standard]
            .entry_id
            .clone();
        let mut compaction = catalog.entries[&standard_id].clone();
        compaction.id = "compaction-summary".into();
        compaction.upstream_model = "compaction-summary-model".into();
        compaction.revision = 1;
        catalog.entries.insert(compaction.id.clone(), compaction);
        let roster = catalog.agent_models.get_mut("shared_default").unwrap();
        roster.entry_ids.push("compaction-summary".into());
        if appointed {
            roster.roles.insert(
                model_selection::ModelRole::Compaction,
                model_selection::RoleAssignment::new("compaction-summary"),
            );
        } else {
            roster.roles.remove(&model_selection::ModelRole::Compaction);
        }
        app.store
            .save_model_catalog(&catalog, catalog.revision)
            .await
            .unwrap();
        // Over the ceiling: no background window, and a history past it needs a fold anyway.
        // Only Base stays on, so the sent tool schemas stay small beside a 20k-token limit.
        if over {
            shrink_to_base(&app.store, "shared_default").await;
        }
        let limit = over.then_some(20_000);
        standard_compaction_row(
            &app,
            webagent_models::compaction::ModelCompaction {
                cache_timeout_minutes: Some(5),
                trigger_tokens: limit,
                ceiling_tokens: limit.map(|limit| limit + 4_000),
                output_tokens: limit.map(|_| 4_000),
                ..Default::default()
            },
        )
        .await;
        let config_path = app.compaction_config_path.clone();
        let mut config = context_compaction::Config::read(&config_path).unwrap();
        config.tail_tokens = 1; // The last turn alone is the tail.
        config.summary_tokens = 100;
        config.min_fold_tokens = 100;
        // The 20,000-token request limit must hold the summary reserve beside the history.
        config.summary_reserve_bytes = 8_192;
        config.persist(&config_path).unwrap();
        if !fold {
            let store = app.store.for_agent("shared_default").await.unwrap();
            let raw: Vec<u8> = sqlx::query_scalar("SELECT metadata FROM agents WHERE id=?")
                .bind("shared_default")
                .fetch_one(&store.agent_pool)
                .await
                .unwrap();
            let mut metadata = store.unseal_agent(&raw).unwrap();
            metadata["compaction_thresholds"]["fold_when_cache_lost"] = json!(false);
            sqlx::query("UPDATE agents SET metadata=? WHERE id=?")
                .bind(store.seal_agent(&metadata).unwrap())
                .bind("shared_default")
                .execute(&store.agent_pool)
                .await
                .unwrap();
        }
        let requests = Arc::new(Mutex::new(Vec::<Value>::new()));
        let captured = requests.clone();
        let mock = Router::new().route("/responses", post(move |Json(body): Json<Value>| {
            let captured = captured.clone();
            async move {
                let mut requests = captured.lock().await;
                let summary = body["input"].to_string().contains("Write one summary block");
                requests.push(body);
                if case == "blank" && summary {
                    let event = json!({"type":"response.completed",
                        "response":{"status":"completed","output":[]}});
                    return ([("content-type","text/event-stream")], format!("data: {event}\n\n")).into_response();
                }
                if case == "refused" && summary {
                    let error = json!({"error":{"code":"context_length_exceeded"}});
                    return (StatusCode::BAD_REQUEST, Json(error)).into_response();
                }
                let text = if requests.len() == 1 { "Folded before the call" } else { "continued" };
                let event = json!({"type":"response.completed","response":{"status":"completed",
                    "output":[{"type":"message","role":"assistant","content":[{"type":"output_text","text":text}]}]}});
                ([("content-type","text/event-stream")], format!("data: {event}\n\n")).into_response()
            }
        }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, mock).await.unwrap();
        });
        app.provider = provider::Provider::for_test(format!("http://{address}/responses"));
        let sid = conversation(&app).await;
        let id = queued(&app, &sid).await;
        let mut run = app.run(&id).await.unwrap();
        let old = "old ".repeat(if over { 30_000 } else { 4_000 });
        run["input"] = json!([{"role":"user","content":old},
            {"role":"assistant","content":"done"},{"role":"user","content":"latest"}]);
        app.save(&mut run).await.unwrap();
        // The chat's stored last call: this model an hour ago, or another model just now.
        let own = webagent_engine::runtime::cache_estimate::model_key(&run["provider_selection"]);
        let last = match case {
            "idle" | "refused" | "blank" => {
                webagent_engine::runtime::cache_estimate::stored_call(&own, now() - 3600)
            }
            _ => webagent_engine::runtime::cache_estimate::stored_call("deepseek/other", now()),
        };
        app.store
            .put(
                &webagent_engine::runtime::cache_estimate::stored_key(&sid),
                &last,
            )
            .await
            .unwrap();
        running(&app, &id, "cache-lost").await;
        execute_run(
            app.clone(),
            id.clone(),
            "cache-lost".into(),
            CancellationToken::new(),
        )
        .await
        .unwrap();
        if case == "refused" {
            // The first refusal queues the run to try in pieces.
            assert_eq!(app.run(&id).await.unwrap()["status"], "queued");
            running(&app, &id, "cache-lost-again").await;
            execute_run(
                app.clone(),
                id.clone(),
                "cache-lost-again".into(),
                CancellationToken::new(),
            )
            .await
            .unwrap();
        }
        let done = app.run(&id).await.unwrap();
        assert_eq!(done["status"], "completed", "{case}: {}", done["error"]);
        assert!(done["cache_lost"].is_null(), "{case}");
        assert!(done["context_limit_folds"].is_null(), "{case}");
        let requests = requests.lock().await;
        let main = &catalog.entries[&standard_id].upstream_model;
        if matches!(case, "refused" | "blank") {
            assert!(done["compactions"].is_null(), "{case}");
            assert_eq!(&requests.last().unwrap()["model"], main, "{case}");
        } else if fold && appointed {
            assert_eq!(done["compactions"], 1, "{case}");
            assert_eq!(requests.len(), 2, "{case}");
            assert_eq!(requests[0]["model"], "compaction-summary-model", "{case}");
            assert_eq!(&requests[1]["model"], main, "{case}");
            let activity = app.store.private_run_activity(&sid, &id, 0).await.unwrap();
            let call = activity["events"]
                .as_array()
                .unwrap()
                .iter()
                .find(|e| e["kind"] == "compaction_call")
                .cloned()
                .unwrap();
            assert_eq!(call["payload"]["reason"], "cache_lost", "{case}");
            assert_eq!(call["payload"]["summarizer"], "compaction", "{case}");
        } else if fold {
            // No Compaction appointment: the slot inherits the Default model.
            assert_eq!(done["compactions"], 1, "{case}");
            assert_eq!(requests.len(), 2, "{case}");
            assert_eq!(&requests[0]["model"], main, "{case}");
        } else {
            assert!(done["compactions"].is_null(), "{case}");
            assert_eq!(requests.len(), 1, "{case}");
            assert_eq!(&requests[0]["model"], main, "{case}");
        }
        // The reply is the chat's last call now, kept for a restart (D16).
        let stored = app
            .store
            .get(&webagent_engine::runtime::cache_estimate::stored_key(&sid))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(stored["model"], own, "{case}");
        server.abort();
    }
}

#[tokio::test]
async fn experimental_lifetime_controls_stay_disabled_without_an_extra_call() {
    use axum::routing::post;
    let (root, mut app) = fixture().await;
    std::fs::create_dir_all(root.path().join("config")).unwrap();
    let policy = crate::tool_output::Policy {
        enabled: true,
        scope: crate::tool_output::Scope::AllEligible,
        ..Default::default()
    };
    std::fs::write(
        root.path().join("config/tool-output-retention.json"),
        serde_json::to_vec(&policy).unwrap(),
    )
    .unwrap();
    let requests = Arc::new(Mutex::new(Vec::<Value>::new()));
    let captured = requests.clone();
    let mock=Router::new().route("/responses",post(
        |AxumState(requests): AxumState<Arc<Mutex<Vec<Value>>>>,Json(body):Json<Value>| async move {
            requests.lock().await.push(body);
            let event=json!({"type":"response.completed","response":{"status":"completed","output":[
                {"type":"message","role":"assistant","content":[{"type":"output_text","text":"Kept the relevant source."}]}
            ]}});
            ([("content-type","text/event-stream")],format!("data: {event}\n\n"))
        })).with_state(captured);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, mock).await.unwrap();
    });
    app.provider = provider::Provider::for_test(format!("http://{address}/responses"));
    let sid = conversation(&app).await;
    let id = queued(&app, &sid).await;
    let mut run = app.run(&id).await.unwrap();
    run["input"].as_array_mut().unwrap().extend([
        json!({"type":"function_call","call_id":"read-important","name":"file_read",
            "arguments":json!({"path":"src/example.rs"}).to_string()}),
        json!({"type":"function_call_output","call_id":"read-important",
            "output":json!({"status":"success","path":"src/example.rs","content":"fn important() {}"}).to_string()})
    ]);
    app.save(&mut run).await.unwrap();
    running(&app, &id, "retention-final").await;
    execute_run(
        app.clone(),
        id.clone(),
        "retention-final".into(),
        CancellationToken::new(),
    )
    .await
    .unwrap();
    let run = app.run(&id).await.unwrap();
    assert_eq!(run["status"], "completed");
    assert!(run["tool_context_state"]["entries"]
        .as_array()
        .unwrap()
        .is_empty());
    let session = app
        .store
        .get(&format!("session:{sid}"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(session["tool_context_state"], run["tool_context_state"]);
    let (messages, _) = app.store.chat_snapshot(&sid).await.unwrap();
    assert_eq!(
        messages.iter().filter(|m| m["role"] == "assistant").count(),
        1
    );
    let requests = requests.lock().await;
    assert_eq!(requests.len(), 1, "{}", run["pending"]);
    assert!(!requests[0]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .any(|t| t["name"] == "manage_tool_context"));
    server.abort();
}
#[tokio::test]
async fn retained_read_recall_resolves_only_verified_same_session_origin() {
    use sha2::Digest;
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let origin_id = queued(&app, &sid).await;
    let foreign_sid = conversation(&app).await;
    let foreign_origin = queued(&app, &foreign_sid).await;
    set_tool_permission(&app, "file_read", access::Permission::Auto).await;
    set_tool_permission(&app, "recall_compacted", access::Permission::Auto).await;
    let mut level = app
        .store
        .live_access("admin", "shared_default")
        .await
        .unwrap()
        .capability_level;
    level
        .ability_permissions
        .insert("base".into(), access::Permission::Auto);
    app.store
        .save_capability_level(
            "shared_default",
            level,
            app.store
                .capability_levels("shared_default")
                .await
                .unwrap()
                .revision,
        )
        .await
        .unwrap();
    activate_codebase(&app, &sid).await;
    let _ = session_ability_set(
        State(app.clone()),
        Path((sid.clone(), "base".into())),
        Json(SessionAbilityBody {
            state: "active".into(),
            expected_revision: 1,
        }),
    )
    .await
    .unwrap();
    let current_permissions = app
        .store
        .agent_tool_permissions("shared_default")
        .await
        .unwrap();
    app.store
        .set_agent_tool_permissions(
            "shared_default",
            current_permissions["revision"].as_u64().unwrap(),
            [("file_read".to_owned(), access::Permission::Auto)].into(),
        )
        .await
        .unwrap();
    let raw = "retained source excerpt";
    let call_id = "cross-run-read";
    let call =
        json!({"type":"function_call","call_id":call_id,"name":"file_read","arguments":"{}"});
    let mut origin = app.run(&origin_id).await.unwrap();
    app.store
        .save_run(&mut origin, "model_output", &json!({"output":[call]}))
        .await
        .unwrap();
    origin["input"].as_array_mut().unwrap().push(json!({
        "type":"function_call_output","call_id":call_id,"output":raw
    }));
    app.store
        .save_run(
            &mut origin,
            "tool_result",
            &json!({"run_id":origin_id,
        "name":"file_read","result":{"status":"success","output":"retained source excerpt"}}),
        )
        .await
        .unwrap();
    let mut origin = app.run(&origin_id).await.unwrap();
    origin["status"] = json!("completed");
    origin["turns"] = json!(1);
    origin["pending"] = Value::Null;
    app.save(&mut origin).await.unwrap();
    let recall_id = queued(&app, &sid).await;
    let mut recall = app.run(&recall_id).await.unwrap();
    recall["loaded_abilities"] = json!(["base", "codebase_admin"]);
    recall["tool_context_state"] = json!({"clock":1,"entries":[{
        "call_id":call_id,"origin_run_id":origin_id,"tool_name":"file_read",
        "output_sha256":hex::encode(sha2::Sha256::digest(raw.as_bytes())),
        "output_chars":raw.chars().count(),"promoted":false,"first_seen":1,"last_used":1
    }]});
    app.save(&mut recall).await.unwrap();
    let request = json!({"tool_call_id":call_id,"offset_chars":0,"limit_chars":4096});
    let result = crate::tools::native::recall::execute(
        &crate::tools::native_host::Host(&app),
        crate::tools::native::Call {
            sid: &sid,
            run_id: &recall_id,
            generation: "",
            pending_id: "",
        },
        "recall_compacted",
        &request,
        CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(result["status"], "success", "{result}");
    assert_eq!(result["output"]["content"], raw);
    let mut tampered = app.run(&recall_id).await.unwrap();
    tampered["tool_context_state"]["entries"][0]["output_sha256"] = json!("0".repeat(64));
    app.save(&mut tampered).await.unwrap();
    let rejected = crate::tools::native::recall::execute(
        &crate::tools::native_host::Host(&app),
        crate::tools::native::Call {
            sid: &sid,
            run_id: &recall_id,
            generation: "",
            pending_id: "",
        },
        "recall_compacted",
        &request,
        CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_ne!(rejected["output"]["content"], raw);
    let mut foreign = app.run(&recall_id).await.unwrap();
    foreign["tool_context_state"]["entries"][0]["output_sha256"] =
        json!(hex::encode(sha2::Sha256::digest(raw.as_bytes())));
    foreign["tool_context_state"]["entries"][0]["origin_run_id"] = json!(foreign_origin);
    app.save(&mut foreign).await.unwrap();
    let rejected = crate::tools::native::recall::execute(
        &crate::tools::native_host::Host(&app),
        crate::tools::native::Call {
            sid: &sid,
            run_id: &recall_id,
            generation: "",
            pending_id: "",
        },
        "recall_compacted",
        &request,
        CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_ne!(rejected["output"]["content"], raw);
    let current_permissions = app
        .store
        .agent_tool_permissions("shared_default")
        .await
        .unwrap();
    app.store
        .set_agent_tool_permissions(
            "shared_default",
            current_permissions["revision"].as_u64().unwrap(),
            [("file_read".to_owned(), access::Permission::Off)].into(),
        )
        .await
        .unwrap();
    let mut permitted_origin = app.run(&recall_id).await.unwrap();
    permitted_origin["tool_context_state"]["entries"][0]["origin_run_id"] = json!(origin_id);
    app.save(&mut permitted_origin).await.unwrap();
    let rejected = crate::tools::native::recall::execute(
        &crate::tools::native_host::Host(&app),
        crate::tools::native::Call {
            sid: &sid,
            run_id: &recall_id,
            generation: "",
            pending_id: "",
        },
        "recall_compacted",
        &request,
        CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_ne!(rejected["output"]["content"], raw);
}

/// The turn-end task check (docs/taskprogress.md): a reply that leaves a task step open and
/// names no blocker continues the run with a reminder in the next call's per-step message,
/// at most twice; the turn then ends and a `complete` status becomes `incomplete`. A reply
/// whose status waits on the user ends the turn at once.
#[tokio::test]
async fn a_reply_with_task_work_left_is_reminded_twice_then_marked_incomplete() {
    use axum::{routing::post, Router};
    use std::sync::atomic::AtomicUsize;
    let (_root, mut app) = fixture().await;
    let mut runtime: Value =
        serde_json::from_slice(&std::fs::read(&app.runtime_path).unwrap()).unwrap();
    runtime["workflow"]["modules"] = json!({"publication":["closing_status"]});
    std::fs::write(&app.runtime_path, serde_json::to_vec(&runtime).unwrap()).unwrap();
    let count = Arc::new(AtomicUsize::new(0));
    let bodies = Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
    let (seen, kept) = (count.clone(), bodies.clone());
    // Run status questions during which no other step could get the loop's lock.
    let stalled = Arc::new(AtomicUsize::new(0));
    let (blocked, gate) = (stalled.clone(), app.gate.clone());
    let mock = Router::new().route(
        "/responses",
        post(move |body: String| {
            let (seen, kept) = (seen.clone(), kept.clone());
            let (blocked, gate) = (blocked.clone(), gate.clone());
            async move {
                // Run status calls use their own `-closing` session; only replies are counted.
                let text = if body.contains("-closing") {
                    let free = tokio::time::timeout(Duration::from_secs(3), gate.lock()).await;
                    if free.is_err() {
                        blocked.fetch_add(1, Ordering::SeqCst);
                    }
                    if body.contains("Which file") {
                        "flag: needs_input\nnote: Asked user"
                    } else {
                        "flag: complete\nnote: Going"
                    }
                } else {
                    kept.lock()
                        .unwrap()
                        .push(serde_json::from_str(&body).unwrap_or(Value::Null));
                    match seen.fetch_add(1, Ordering::SeqCst) {
                        0 => "Working on it",
                        1 => "Still going",
                        2 => "Stopping here",
                        _ => "Which file should I use?",
                    }
                };
                let output = json!({"type":"message","role":"assistant",
                "content":[{"type":"output_text","text":text}]});
                let event = json!({"type":"response.completed",
                "response":{"status":"completed","output":[output]}});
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
    let list = json!({"revision":1,"next_section":1,"sections":[{"id":"s1","title":"Release",
        "origin":"user","status":"open","steps":[{"id":"s1.1","label":"Run the checks",
        "status":"in_progress"}],"next_step":1}]});
    app.store
        .task_list_user_write(&sid, "seed", 0, &list, &json!(["s1 added"]), &json!({}))
        .await
        .unwrap();
    let mut runs = Vec::new();
    for attempt in ["first", "second"] {
        let id = queued(&app, &sid).await;
        running(&app, &id, attempt).await;
        execute_run(
            app.clone(),
            id.clone(),
            attempt.into(),
            CancellationToken::new(),
        )
        .await
        .unwrap();
        // The run's own status call ends after publication; wait for it.
        let mut run = Value::Null;
        for _ in 0..100 {
            run = app.run(&id).await.unwrap();
            if run["closing"].is_object() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        runs.push(run);
    }
    // A flag-only check before each reminder holds the plain-text question as needs_input.
    assert_eq!(count.load(Ordering::SeqCst), 4, "three calls, then one");
    assert_eq!(
        stalled.load(Ordering::SeqCst),
        0,
        "asked with the lock held"
    );
    let bodies = bodies.lock().unwrap();
    // The reminder is a task_list_read row in that call's history (per-step guidance follows it).
    let last = |i: usize| bodies[i]["input"].to_string();
    assert!(!last(0).contains("Reminder"), "{}", last(0));
    assert!(
        last(1).contains("Reminder 1 of 2") && last(1).contains("s1.1"),
        "{}",
        last(1)
    );
    assert!(last(2).contains("Reminder 2 of 2"), "{}", last(2));
    assert!(!last(3).contains("Reminder"), "{}", last(3));
    // Each reminder is the last history row: a task_list_read call by the turn-end check and
    // its result, with only the per-step guidance after it.
    for (i, n) in [(1, "Reminder 1 of 2"), (2, "Reminder 2 of 2")] {
        let input = bodies[i]["input"].as_array().unwrap();
        let at = input
            .iter()
            .rposition(|item| item["type"] == "function_call_output")
            .unwrap();
        assert!(
            input[at]["output"].as_str().unwrap().contains(n),
            "{}",
            input[at]
        );
        assert_eq!(input[at - 1]["name"], "task_list_read", "{}", input[at - 1]);
        assert!(
            input[at - 1]["arguments"]
                .as_str()
                .unwrap()
                .contains("the turn-end check"),
            "{}",
            input[at - 1]
        );
        assert!(input[at + 1..]
            .iter()
            .all(|item| item["type"] != "function_call"));
    }
    assert_eq!(runs[0]["status"], "completed");
    assert_eq!(
        runs[0]["closing"]["flag"], "incomplete",
        "{}",
        runs[0]["closing"]
    );
    assert_eq!(
        runs[1]["closing"]["flag"], "needs_input",
        "{}",
        runs[1]["closing"]
    );
    // Every reply stayed shown in the chat.
    let (chat, _) = app.store.chat_snapshot(&sid).await.unwrap();
    let shown = chat
        .iter()
        .filter(|row| row["role"] == "assistant")
        .map(|row| row["content"].to_string())
        .collect::<Vec<_>>()
        .join("\n");
    for text in [
        "Working on it",
        "Still going",
        "Stopping here",
        "Which file",
    ] {
        assert!(shown.contains(text), "{text}: {shown}");
    }
    assert!(!shown.contains("flag:"), "{shown}");
    server.abort();
}

/// The working model never labels its own run: its reply is published as written, then one
/// Run status call outside the run reads only the user's request and that reply (no tools,
/// no history) and sets the flag and note. An invalid answer is asked again with its error.
#[tokio::test]
async fn the_run_status_comes_from_one_run_status_call_after_publication() {
    use axum::{routing::post, Router};
    use std::sync::atomic::AtomicUsize;
    let (_root, mut app) = fixture().await;
    let mut runtime: Value =
        serde_json::from_slice(&std::fs::read(&app.runtime_path).unwrap()).unwrap();
    runtime["workflow"]["modules"] = json!({"publication":["closing_status"]});
    std::fs::write(&app.runtime_path, serde_json::to_vec(&runtime).unwrap()).unwrap();
    let count = Arc::new(AtomicUsize::new(0));
    let bodies = Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
    let (seen, kept) = (count.clone(), bodies.clone());
    let mock = Router::new().route(
        "/responses",
        post(move |body: String| {
            let (seen, kept) = (seen.clone(), kept.clone());
            async move {
                kept.lock()
                    .unwrap()
                    .push(serde_json::from_str(&body).unwrap_or(Value::Null));
                let text = match seen.fetch_add(1, Ordering::SeqCst) {
                    0 => "Final answer",
                    1 => "I think it went well",
                    _ => "flag: complete\nnote: All done",
                };
                let output = json!({"type":"message","role":"assistant",
                "content":[{"type":"output_text","text":text}]});
                let event = json!({"type":"response.completed",
                "response":{"status":"completed","output":[output]}});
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
    let id = queued(&app, &sid).await;
    assert!(app.run(&id).await.unwrap()["run_status_selection_plan"].is_object());
    running(&app, &id, "first").await;
    execute_run(
        app.clone(),
        id.clone(),
        "first".into(),
        CancellationToken::new(),
    )
    .await
    .unwrap();
    // The reply is published before the status call ends.
    assert_eq!(app.run(&id).await.unwrap()["status"], "completed");
    let mut run = Value::Null;
    for _ in 0..100 {
        run = app.run(&id).await.unwrap();
        if run["closing"].is_object() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(run["closing"]["flag"], "complete", "{run}");
    assert_eq!(run["closing"]["notification"], "All done");
    assert_eq!(
        count.load(Ordering::SeqCst),
        3,
        "reply, invalid status, status"
    );
    let bodies = bodies.lock().unwrap();
    // The working model is never asked for status lines.
    assert!(!bodies[0].to_string().contains("Run status:"));
    // The status call carries only the request and the reply, with no tools.
    let status = bodies[1].to_string();
    assert!(
        status.contains("hello") && status.contains("Final answer"),
        "{status}"
    );
    assert!(bodies[1]["tools"]
        .as_array()
        .is_none_or(|tools| tools.is_empty()));
    assert!(bodies[2]
        .to_string()
        .contains("previous answer was invalid"));
    let (chat, _) = app.store.chat_snapshot(&sid).await.unwrap();
    let replies = chat
        .iter()
        .filter(|row| row["role"] == "assistant")
        .map(|row| row["content"].to_string())
        .collect::<Vec<_>>();
    assert_eq!(replies.len(), 1);
    assert!(replies[0].contains("Final answer"));
    let session = app
        .store
        .get(&format!("session:{sid}"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(session["flag"], "complete", "{session}");
    let activity = app
        .store
        .private_run_activity(&sid, &id, 0)
        .await
        .unwrap()
        .to_string();
    assert!(activity.contains("closing_status"));
    server.abort();
}

/// When every Run status answer is unusable the run still gets a status: the code-set
/// fallback (`unflagged`, marked `fallback`) with the "Summary note not available" note and
/// the pending-note marker cleared, after `closer.attempts` calls and no more.
#[tokio::test]
async fn an_unusable_run_status_answer_falls_back_to_the_system_flag() {
    use axum::{routing::post, Router};
    use std::sync::atomic::AtomicUsize;
    let (_root, mut app) = fixture().await;
    let mut runtime: Value =
        serde_json::from_slice(&std::fs::read(&app.runtime_path).unwrap()).unwrap();
    runtime["workflow"]["modules"] = json!({"publication":["closing_status"]});
    std::fs::write(&app.runtime_path, serde_json::to_vec(&runtime).unwrap()).unwrap();
    let count = Arc::new(AtomicUsize::new(0));
    let seen = count.clone();
    let mock = Router::new().route(
        "/responses",
        post(move |_body: String| {
            let seen = seen.clone();
            async move {
                let text = match seen.fetch_add(1, Ordering::SeqCst) {
                    0 => "Final answer",
                    _ => "no status here",
                };
                let output = json!({"type":"message","role":"assistant",
                "content":[{"type":"output_text","text":text}]});
                let event = json!({"type":"response.completed",
                "response":{"status":"completed","output":[output]}});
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
    let mut run = Value::Null;
    for _ in 0..100 {
        run = app.run(&id).await.unwrap();
        if run["closing"].is_object() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(run["closing"]["flag"], "unflagged", "{run}");
    assert_eq!(run["closing"]["fallback"], true, "{run}");
    assert_eq!(
        run["closing"]["notification"], "Summary note not available",
        "{run}"
    );
    assert!(run["closing_pending"].is_null(), "{run}");
    assert_eq!(
        count.load(Ordering::SeqCst),
        3,
        "reply, then two status attempts"
    );
    server.abort();
}

/// On a bridge each Run status call starts a fresh harness session of its own, so a second ask
/// does not reach the model empty; the name can be a folder on every system.
#[tokio::test]
async fn a_run_status_asked_again_on_a_bridge_starts_fresh() {
    use webagent_models::transport::{BridgeCall, BridgeQueue};
    struct Bridge(std::sync::Mutex<Vec<(String, Value)>>);
    impl BridgeQueue for Bridge {
        fn exchange(
            &self,
            call: BridgeCall,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = anyhow::Result<Value>> + Send + '_>>
        {
            let mut seen = self.0.lock().unwrap();
            let revision = call.body["webagent_history"]["revision"].clone();
            seen.push((call.session, revision));
            let text = match seen.len() {
                1 => "Final answer",
                2 => "no status here",
                _ => "flag: complete\nnote: Question answered",
            };
            Box::pin(async move { Ok(json!({"message":{"role":"assistant","content":text}})) })
        }
    }
    let (_root, mut app) = fixture().await;
    let mut runtime: Value =
        serde_json::from_slice(&std::fs::read(&app.runtime_path).unwrap()).unwrap();
    runtime["workflow"]["modules"] = json!({"publication":["closing_status"]});
    std::fs::write(&app.runtime_path, serde_json::to_vec(&runtime).unwrap()).unwrap();
    app.store
        .put_model_credential("admin", "credential:link", &json!({"api_key":"link"}))
        .await
        .unwrap();
    let mut catalog = app.store.model_catalog_of("admin").await.unwrap();
    let connection = catalog.connections.get_mut("default-subscription").unwrap();
    connection.transport = crate::model_selection::Transport::ClaudeBridge;
    connection.credential_ref = "credential:link".into();
    app.store
        .save_model_catalog(&catalog, catalog.revision)
        .await
        .unwrap();
    let bridge = Arc::new(Bridge(std::sync::Mutex::new(Vec::new())));
    app.provider = provider::Provider::new().with_bridge(bridge.clone());
    let sid = conversation(&app).await;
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
    let mut run = Value::Null;
    for _ in 0..100 {
        run = app.run(&id).await.unwrap();
        if run["closing"].is_object() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(run["closing"]["flag"], "complete", "{run}");
    let seen = bridge.0.lock().unwrap().clone();
    assert_eq!(seen.len(), 3, "{seen:?}");
    assert_eq!(seen[0].0, sid);
    for (session, revision) in &seen[1..] {
        assert!(*session != sid && !session.contains(':'), "{seen:?}");
        assert!(revision.is_string(), "{seen:?}");
    }
    assert_ne!(seen[1].1, seen[2].1);
}

/// Serves the working reply and counts Run status (`-closing`) calls separately.
async fn closing_mock(
    reply: &'static str,
    status: &'static str,
) -> (
    String,
    Arc<std::sync::atomic::AtomicUsize>,
    tokio::task::JoinHandle<()>,
) {
    use axum::{routing::post, Router};
    use std::sync::atomic::AtomicUsize;
    let closing = Arc::new(AtomicUsize::new(0));
    let seen = closing.clone();
    let mock = Router::new().route(
        "/responses",
        post(move |body: String| {
            let seen = seen.clone();
            async move {
                let text = if body.contains("-closing") {
                    seen.fetch_add(1, Ordering::SeqCst);
                    status
                } else {
                    reply
                };
                let output = json!({"type":"message","role":"assistant",
                "content":[{"type":"output_text","text":text}]});
                let event = json!({"type":"response.completed",
                "response":{"status":"completed","output":[output]}});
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
    (format!("http://{address}/responses"), closing, server)
}

/// A normally finished run takes its note from the Run status model, not the code fallback.
#[tokio::test]
async fn a_finished_run_takes_its_note_from_the_run_status_model() {
    let (_root, mut app) = fixture().await;
    let mut runtime: Value =
        serde_json::from_slice(&std::fs::read(&app.runtime_path).unwrap()).unwrap();
    runtime["workflow"]["modules"] = json!({"publication":["closing_status"]});
    std::fs::write(&app.runtime_path, serde_json::to_vec(&runtime).unwrap()).unwrap();
    let (url, closing, server) =
        closing_mock("Final answer", "flag: complete\nnote: Summarised by model").await;
    app.provider = provider::Provider::for_test(url);
    let sid = conversation(&app).await;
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
    let mut run = Value::Null;
    for _ in 0..100 {
        run = app.run(&id).await.unwrap();
        if run["closing"].is_object() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(
        run["closing"]["notification"], "Summarised by model",
        "{run}"
    );
    assert_eq!(run["closing"]["fallback"], false, "{run}");
    assert_eq!(closing.load(Ordering::SeqCst), 1, "{run}");
    server.abort();
}

/// A Stop while the turn-end check waits for the Run status model gets the loop's lock and ends
/// the question; the reply the model had finished is still shown.
#[tokio::test]
async fn a_stop_during_the_status_question_still_shows_the_reply() {
    let (_root, app, sid, id) = interrupted_status_question(true).await;
    assert_eq!(app.run(&id).await.unwrap()["status"], "cancelled");
    let (chat, _) = app.store.chat_snapshot(&sid).await.unwrap();
    let shown = chat
        .iter()
        .find(|row| row["id"].as_str().unwrap_or("").starts_with("after_stop:"))
        .expect("the finished reply is shown");
    assert!(shown["content"].to_string().contains("Halfway there"));
}

/// A restart in the same moment keeps the finished reply in the run, so the model is not asked
/// for it again.
#[tokio::test]
async fn a_restart_during_the_status_question_keeps_the_reply() {
    let (_root, app, _, id) = interrupted_status_question(false).await;
    let run = app.run(&id).await.unwrap();
    assert!(run["input"].to_string().contains("Halfway there"));
}

/// Runs a turn that leaves a task step open until its Run status question, which is never
/// answered, then presses Stop or (without `stop`) cancels the run as a restart does.
async fn interrupted_status_question(stop: bool) -> (TempDir, App, String, String) {
    use axum::{routing::post, Router};
    let (root, mut app) = fixture().await;
    let mut runtime: Value =
        serde_json::from_slice(&std::fs::read(&app.runtime_path).unwrap()).unwrap();
    runtime["workflow"]["modules"] = json!({"publication":["closing_status"]});
    std::fs::write(&app.runtime_path, serde_json::to_vec(&runtime).unwrap()).unwrap();
    let asked = Arc::new(tokio::sync::Notify::new());
    let asking = asked.clone();
    let mock = Router::new().route(
        "/responses",
        post(move |body: String| {
            let asking = asking.clone();
            async move {
                if body.contains("-closing") {
                    asking.notify_one();
                    std::future::pending::<()>().await;
                }
                let output = json!({"type":"message","role":"assistant",
                "content":[{"type":"output_text","text":"Halfway there"}]});
                let event = json!({"type":"response.completed",
                "response":{"status":"completed","output":[output]}});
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
    let list = json!({"revision":1,"next_section":1,"sections":[{"id":"s1","title":"Release",
        "origin":"user","status":"open","steps":[{"id":"s1.1","label":"Run the checks",
        "status":"in_progress"}],"next_step":1}]});
    app.store
        .task_list_user_write(&sid, "seed", 0, &list, &json!(["s1 added"]), &json!({}))
        .await
        .unwrap();
    let id = queued(&app, &sid).await;
    running(&app, &id, "first").await;
    let cancel = CancellationToken::new();
    app.active.lock().await.insert(id.clone(), cancel.clone());
    let step = tokio::spawn(execute_run(
        app.clone(),
        id.clone(),
        "first".into(),
        cancel.clone(),
    ));
    tokio::time::timeout(TEST_TIMEOUT, asked.notified())
        .await
        .unwrap();
    if stop {
        let stopped = command(
            State(app.clone()),
            Path((id.clone(), "cancel".into())),
            Json(json!({"client_request_id":"stop-status"})),
        );
        let _ = tokio::time::timeout(TEST_TIMEOUT, stopped)
            .await
            .unwrap()
            .unwrap();
    } else {
        cancel.cancel();
    }
    tokio::time::timeout(TEST_TIMEOUT, step)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    server.abort();
    (root, app, sid, id)
}

/// A Run status answer the model gave before the step ran out of time keeps its usage, once,
/// under the model that served it; the call that never answered adds nothing.
#[tokio::test]
async fn an_answered_run_status_call_keeps_its_usage_when_the_step_times_out() {
    use axum::{routing::post, Router};
    use std::sync::atomic::AtomicUsize;
    let (_root, mut app) = fixture().await;
    let mut runtime: Value =
        serde_json::from_slice(&std::fs::read(&app.runtime_path).unwrap()).unwrap();
    runtime["workflow"]["modules"] = json!({"publication":["closing_status"]});
    std::fs::write(&app.runtime_path, serde_json::to_vec(&runtime).unwrap()).unwrap();
    let status = Arc::new(AtomicUsize::new(0));
    let seen = status.clone();
    let mock = Router::new().route(
        "/responses",
        post(move |body: String| {
            let seen = seen.clone();
            async move {
                let mut input = 100;
                if body.contains("-closing") {
                    // The first answer is unusable, so it is asked again; that call hangs.
                    if seen.fetch_add(1, Ordering::SeqCst) > 0 {
                        std::future::pending::<()>().await;
                    }
                    input = 7;
                }
                let output = json!({"type":"message","role":"assistant",
                "content":[{"type":"output_text","text":"Final answer"}]});
                let event = json!({"type":"response.completed",
                "response":{"status":"completed","output":[output],
                    "usage":{"input_tokens":input,"output_tokens":3}}});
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
    for _ in 0..200 {
        if status.load(Ordering::SeqCst) == 2 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(status.load(Ordering::SeqCst), 2);
    // The step's deadline is short in tests.
    let mut run = Value::Null;
    for _ in 0..400 {
        run = app.run(&id).await.unwrap();
        if run["closing"].is_object() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let figures = json!({"usage":run["usage"],"status_usage":run["status_usage"],
        "status_calls":status.load(Ordering::SeqCst),"closing":run["closing"]});
    assert_eq!(run["closing"]["fallback"], true, "{figures:#}");
    assert_eq!(run["usage"]["reported_calls"], 2, "{figures:#}");
    let unreported = run["usage"]["unreported_calls"].as_u64();
    assert_eq!(unreported.unwrap_or(0), 0, "{figures:#}");
    assert_eq!(run["usage"]["input_tokens"], 107, "{figures:#}");
    let served = &run["run_status_selection_plan"]["candidates"][0];
    let shares = run["status_usage"].as_object().unwrap();
    assert_eq!(shares.len(), 1, "{figures:#}");
    let share = shares.values().next().unwrap();
    assert_eq!(share["model"], served["upstream_model"], "{figures:#}");
    assert_eq!(share["entry_id"], served["entry_id"], "{figures:#}");
    assert_eq!(share["calls"], 1, "{figures:#}");
    assert_eq!(share["input_tokens"], 7, "{figures:#}");
    server.abort();
}

/// An interrupted run gets its status from code: no Run status model call is made.
#[tokio::test]
async fn an_interrupted_run_gets_its_status_without_a_run_status_call() {
    let (_root, mut app) = fixture().await;
    let mut runtime: Value =
        serde_json::from_slice(&std::fs::read(&app.runtime_path).unwrap()).unwrap();
    runtime["workflow"]["modules"] = json!({"publication":["closing_status"]});
    std::fs::write(&app.runtime_path, serde_json::to_vec(&runtime).unwrap()).unwrap();
    let (url, closing, server) = closing_mock("Final answer", "flag: complete\nnote: x").await;
    app.provider = provider::Provider::for_test(url);
    let sid = conversation(&app).await;
    let id = queued(&app, &sid).await;
    running(&app, &id, "first").await;
    let cancel = CancellationToken::new();
    cancel.cancel();
    let _ = execute_run(app.clone(), id.clone(), "first".into(), cancel).await;
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    let run = app.run(&id).await.unwrap();
    assert_ne!(run["status"], "completed", "{run}");
    assert!(run["closing"].is_null(), "{run}");
    assert_eq!(closing.load(Ordering::SeqCst), 0);
    server.abort();
}

#[tokio::test]
/// Verify native skill discovery identifies supplied guidance and selected skill text refreshes after simulated compaction and edits.
async fn native_skill_catalog_marks_supplied_guidance_and_rebuilds_selected_after_compaction() {
    let (_root, app) = fixture().await;
    visibility_fixture_base_access(&app).await;
    let sid = conversation(&app).await;
    let id = queued(&app, &sid).await;
    running(&app, &id, "skill-visibility").await;
    // Off or made up: one refusal, also for someone who manages the agent.
    for ability in ["browser_control", "no_such_ability"] {
        let refused = visibility_native_call(
            &app,
            &sid,
            &id,
            "list_skills",
            json!({"ability_id":ability}),
        )
        .await;
        let text = format!("Ability `{ability}` is unknown, or this chat does not include it");
        assert!(refused.to_string().contains(&text), "{refused}");
    }
    let full = visibility_native_call(
        &app,
        &sid,
        &id,
        "list_skills",
        json!({"ability_id":"base","include_available":true}),
    )
    .await;
    assert_eq!(full["status"], "success", "{full}");
    let core = full["output"]["skills"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["kind"] == "ability")
        .unwrap();
    assert_eq!(core["availability"], "loaded");
    let core_id = core["skill_id"].clone();
    let default =
        visibility_native_call(&app, &sid, &id, "list_skills", json!({"ability_id":"base"})).await;
    assert!(default["output"]["skills"]
        .as_array()
        .unwrap()
        .iter()
        .all(|row| row["requires_activation"] == true && row["availability"] == "on_request"));
    let ack = visibility_native_call(
        &app,
        &sid,
        &id,
        "load_skill",
        json!({
        "skill":core_id}),
    )
    .await;
    assert_eq!(ack["output"]["status"], "already_available", "{ack}");
    assert!(ack["output"].get("text").is_none());
    assert!(app.run(&id).await.unwrap()["loaded_skills"]
        .as_array()
        .is_none_or(|items| items.is_empty()));
    let sentinel = "DURABLE_SELECTED_SKILL_GUIDANCE";
    app.store
        .mutate_own_skill(
            "own_journey_steps",
            Some("when testing visibility"),
            Some(sentinel),
            Some("selectable"),
            0,
            false,
            "visibility-create",
            &id,
        )
        .await
        .unwrap();
    let result = visibility_native_call(
        &app,
        &sid,
        &id,
        "load_skill",
        json!({
        "skill":"own_journey_steps"}),
    )
    .await;
    assert_eq!(result["status"], "success", "{result}");
    assert_eq!(result["output"]["status"], "loaded");
    // The skill text is the tool result itself.
    assert_eq!(result["output"]["text"], sentinel);
    assert!(tools::core_skills::active_guidance(&app, &sid, &id)
        .await
        .unwrap()
        .contains(sentinel));
    let mut run = app.run(&id).await.unwrap();
    assert_eq!(run["loaded_skills"].as_array().unwrap().len(), 1);
    assert!(!run["loaded_skills"].to_string().contains(sentinel));
    // Simulate replacement of tool history with compacted history; selector
    // authority persists independently and rehydrates the complete fresh body.
    run["input"] = json!([{"role":"assistant","content":"Compacted conversation."}]);
    app.save(&mut run).await.unwrap();
    assert!(tools::core_skills::active_guidance(&app, &sid, &id)
        .await
        .unwrap()
        .contains(sentinel));
    assert_eq!(
        session_ability_state(&app, &sid).await.unwrap()["active"],
        json!([])
    );
    let default =
        visibility_native_call(&app, &sid, &id, "list_skills", json!({"ability_id":"base"})).await;
    assert!(!default["output"]["skills"]
        .as_array()
        .unwrap()
        .iter()
        .any(|row| row["skill_id"] == "own_journey_steps"));
    let full = visibility_native_call(
        &app,
        &sid,
        &id,
        "list_skills",
        json!({
        "ability_id":"base","include_available":true}),
    )
    .await;
    assert_eq!(
        full["output"]["skills"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["skill_id"] == "own_journey_steps")
            .unwrap()["availability"],
        "activated"
    );
    let ack = visibility_native_call(
        &app,
        &sid,
        &id,
        "load_skill",
        json!({
        "skill":"own_journey_steps"}),
    )
    .await;
    assert_eq!(ack["output"]["status"], "already_available");
    assert!(ack["output"].get("text").is_none());
    app.store
        .mutate_own_skill(
            "own_journey_steps",
            None,
            Some("REPLACEMENT"),
            None,
            1,
            false,
            "visibility-edit",
            &id,
        )
        .await
        .unwrap();
    let guidance = tools::core_skills::active_guidance(&app, &sid, &id)
        .await
        .unwrap();
    assert!(!guidance.contains(sentinel) && guidance.contains("REPLACEMENT"));
    // Base itself is always on; denying load_skill withdraws loaded guidance.
    set_tool_permission(&app, "load_skill", access::Permission::Off).await;
    assert!(tools::core_skills::active_guidance(&app, &sid, &id)
        .await
        .unwrap()
        .is_empty());
}
/// A same-model summary that fails (a refused bridge fork) does not end a requested fold:
/// System retries it in the same compaction-only run.
#[tokio::test]
async fn failed_same_model_fold_retries_a_requested_fold_with_system() {
    same_model_fold_retried_with_system(false).await;
}

/// The same, with each fold finishing between its start and the compaction-only run's check
/// for a live fold (on a loaded machine a fast summary can): the run still applies it.
#[tokio::test]
async fn a_fold_finished_before_the_compaction_only_check_is_applied() {
    same_model_fold_retried_with_system(true).await;
}

async fn same_model_fold_retried_with_system(finish_in_gap: bool) {
    use axum::routing::post;
    let (_root, mut app) = fixture().await;
    let config_path = app.compaction_config_path.clone();
    let mut config = context_compaction::Config::read(&config_path).unwrap();
    config.tail_tokens = 1; // The last turn alone is the tail.
    config.summary_tokens = 100;
    config.min_fold_tokens = 100;
    config.persist(&config_path).unwrap();
    // Every enabled tool schema is sent, so the trigger leaves room for them.
    standard_compaction_row(
        &app,
        webagent_models::compaction::ModelCompaction {
            trigger_tokens: Some(120_000),
            ceiling_tokens: Some(124_000),
            output_tokens: Some(4_000),
            ..Default::default()
        },
    )
    .await;
    let requests = Arc::new(Mutex::new(Vec::<Value>::new()));
    let captured = requests.clone();
    // The same-model summary comes back empty (as a refused bridge fork fails); Compaction
    // answers.
    let mock = Router::new().route("/responses", post(move |Json(body): Json<Value>| {
        let captured = captured.clone();
        async move {
            let mut seen = captured.lock().await;
            seen.push(body);
            let text = if seen.len() == 1 { "" } else { "Folded by Compaction" };
            let event = json!({"type":"response.completed","response":{"status":"completed",
                "output":[{"type":"message","role":"assistant","content":[{"type":"output_text","text":text}]}]}});
            ([("content-type","text/event-stream")], format!("data: {event}\n\n"))
        }
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, mock).await.unwrap();
    });
    app.provider = provider::Provider::for_test(format!("http://{address}/responses"));
    let sid = conversation(&app).await;
    if finish_in_gap {
        webagent_engine::runtime::background_compaction::fixture_finish_fold_before_check(&sid);
    }
    let id = queued(&app, &sid).await;
    let mut run = app.run(&id).await.unwrap();
    run["compaction_only"] = json!(true);
    run["input"] = json!([{"role":"user","content":"old ".repeat(2_000)},
        {"role":"assistant","content":"done"},{"role":"user","content":"/compact"}]);
    app.save(&mut run).await.unwrap();
    app.store
        .put(
            &format!("compaction_request:{sid}"),
            &json!({"state":"pending","source":"command","focus":""}),
        )
        .await
        .unwrap();
    // The chat's last call was this model's, a moment ago, so it writes the summary itself first.
    warm_cache(&app, &sid, &run).await;
    running(&app, &id, "compact-retry").await;
    execute_run(
        app.clone(),
        id.clone(),
        "compact-retry".into(),
        CancellationToken::new(),
    )
    .await
    .unwrap();
    let done = app.run(&id).await.unwrap();
    assert_eq!(done["status"], "completed");
    assert_eq!(done["compactions"], 1);
    assert_eq!(
        requests.lock().await.len(),
        2,
        "same-model summary, then Compaction"
    );
    let context = app.store.context(&sid).await.unwrap();
    assert!(context[0].to_string().contains("Folded by Compaction"));
    // The run's closing reply reports the fold, not the same-model failure.
    let note = done["compaction_only_note"].to_string();
    assert!(!note.contains("Compaction failed"), "{note}");
}

/// Compact now with a background summary over the length its plan accepts: the model shortens it,
/// and when it stays too long the closing reply says the conversation is unchanged.
#[tokio::test]
async fn an_oversize_background_summary_is_shortened_or_reported() {
    use axum::routing::post;
    for (shortens, calls, compactions) in [(true, 2, 1), (false, 4, 0)] {
        let (_root, mut app) = fixture().await;
        let config_path = app.compaction_config_path.clone();
        let mut config = context_compaction::Config::read(&config_path).unwrap();
        config.tail_tokens = 1; // The last turn alone is the tail.
        config.summary_tokens = 100;
        config.min_fold_tokens = 100;
        config.persist(&config_path).unwrap();
        let requests = Arc::new(Mutex::new(Vec::<Value>::new()));
        let captured = requests.clone();
        let mock = Router::new().route("/responses", post(move |Json(body): Json<Value>| {
            let captured = captured.clone();
            async move {
                let mut seen = captured.lock().await;
                seen.push(body);
                let text = if shortens && seen.len() > 1 {
                    "Short summary".to_owned()
                } else {
                    "long ".repeat(20_000)
                };
                let event = json!({"type":"response.completed","response":{"status":"completed",
                    "usage":{"input_tokens":700,"output_tokens":7},
                    "output":[{"type":"message","role":"assistant","content":[{"type":"output_text","text":text}]}]}});
                ([("content-type","text/event-stream")], format!("data: {event}\n\n"))
            }
        }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, mock).await.unwrap();
        });
        app.provider = provider::Provider::for_test(format!("http://{address}/responses"));
        let sid = conversation(&app).await;
        let id = queued(&app, &sid).await;
        let mut run = app.run(&id).await.unwrap();
        run["compaction_only"] = json!(true);
        run["input"] = json!([{"role":"user","content":"old ".repeat(2_000)},
            {"role":"assistant","content":"done"},{"role":"user","content":"/compact"}]);
        app.save(&mut run).await.unwrap();
        app.store
            .put(
                &format!("compaction_request:{sid}"),
                &json!({"state":"pending","source":"command","focus":""}),
            )
            .await
            .unwrap();
        if shortens {
            // An earlier run was stopped while its summary was being written.
            app.store
                .put(
                    &format!("context_compaction_job:{sid}"),
                    &json!({"state":"failed","error":"stopped","summarizer":"compaction"}),
                )
                .await
                .unwrap();
        }
        running(&app, &id, "compact-long").await;
        execute_run(
            app.clone(),
            id.clone(),
            "compact-long".into(),
            CancellationToken::new(),
        )
        .await
        .unwrap();
        let done = app.run(&id).await.unwrap();
        let note = done["compaction_only_note"].to_string();
        assert_eq!(done["status"], "completed", "shortens {shortens}");
        assert_eq!(
            done["compactions"].as_u64().unwrap_or(0),
            compactions,
            "shortens {shortens}: {note}"
        );
        let requests = requests.lock().await;
        assert_eq!(requests.len(), calls, "shortens {shortens}");
        assert!(requests[1]["input"]
            .to_string()
            .contains("too long to keep"));
        let context = app.store.context(&sid).await.unwrap();
        assert_eq!(context[0].to_string().contains("Short summary"), shortens);
        let tokens: i64 =
            sqlx::query_scalar("SELECT COALESCE(SUM(input_tokens),0) FROM usage_turns")
                .fetch_one(&app.store.app_pool)
                .await
                .unwrap();
        assert_eq!(tokens, 700 * calls as i64, "every call counts");
        // The closing reply reports the applied summary, not the failure left before it.
        let (chat, _) = app.store.chat_snapshot(&sid).await.unwrap();
        let said = json!(chat).to_string();
        assert_eq!(
            said.contains("Earlier context is compacted"),
            shortens,
            "{said}"
        );
    }
}

/// A bridge answers summary calls, also those that shorten one, in sessions of their own: in the
/// chat's session its harness would lose the chat's state.
#[tokio::test]
async fn a_summary_on_a_bridge_never_runs_in_the_chats_session() {
    use webagent_models::transport::{BridgeCall, BridgeQueue};
    struct Bridge(std::sync::Mutex<Vec<(String, bool, Value)>>);
    impl BridgeQueue for Bridge {
        fn exchange(
            &self,
            call: BridgeCall,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = anyhow::Result<Value>> + Send + '_>>
        {
            let mut seen = self.0.lock().unwrap();
            let revision = call.body["webagent_history"]["revision"].clone();
            seen.push((call.session, call.fork, revision));
            let text = if seen.len() == 1 {
                "long ".repeat(20_000)
            } else {
                "Short summary".to_owned()
            };
            Box::pin(async move { Ok(json!({"message":{"role":"assistant","content":text}})) })
        }
    }
    let (_root, mut app) = fixture().await;
    let mut config = context_compaction::Config::read(&app.compaction_config_path).unwrap();
    config.tail_tokens = 1; // The last turn alone is the tail.
    config.summary_tokens = 100;
    config.min_fold_tokens = 100;
    config.persist(&app.compaction_config_path).unwrap();
    app.store
        .put_model_credential("admin", "credential:link", &json!({"api_key":"link"}))
        .await
        .unwrap();
    let mut catalog = app.store.model_catalog_of("admin").await.unwrap();
    let connection = catalog.connections.get_mut("default-subscription").unwrap();
    connection.transport = model_selection::Transport::ClaudeBridge;
    connection.credential_ref = "credential:link".into();
    app.store
        .save_model_catalog(&catalog, catalog.revision)
        .await
        .unwrap();
    let bridge = Arc::new(Bridge(std::sync::Mutex::new(Vec::new())));
    app.provider = provider::Provider::new().with_bridge(bridge.clone());
    let sid = conversation(&app).await;
    let id = queued(&app, &sid).await;
    let mut run = app.run(&id).await.unwrap();
    run["compaction_only"] = json!(true);
    run["input"] = json!([{"role":"user","content":"old ".repeat(2_000)},
        {"role":"assistant","content":"done"},{"role":"user","content":"/compact"}]);
    app.save(&mut run).await.unwrap();
    app.store
        .put(
            &format!("compaction_request:{sid}"),
            &json!({"state":"pending","source":"command","focus":""}),
        )
        .await
        .unwrap();
    running(&app, &id, "compact-bridge").await;
    execute_run(
        app.clone(),
        id.clone(),
        "compact-bridge".into(),
        CancellationToken::new(),
    )
    .await
    .unwrap();
    let seen = bridge.0.lock().unwrap().clone();
    assert!(!seen.is_empty(), "no summary call reached the bridge");
    for (session, fork, _) in &seen {
        assert!(*fork || *session != sid, "in the chat's session: {seen:?}");
    }
    assert_eq!(seen.len(), 2, "{seen:?}");
    // Each call starts fresh: a prompt repeated in a resumed session would reach the model empty.
    assert!(seen[0].2.is_string() && seen[1].2.is_string());
    assert_ne!(seen[0].2, seen[1].2);
    let done = app.run(&id).await.unwrap();
    assert_eq!(done["compactions"], 1, "{}", done["compaction_only_note"]);
}

/// `/compact` on an idle chat: the compaction-only run makes no model call. It folds the
/// earlier history in the background with the user's focus, applies the summary and ends
/// with a short reply.
#[tokio::test]
async fn compaction_only_run_folds_without_a_model_call() {
    use axum::routing::post;
    let (_root, mut app) = fixture().await;
    let config_path = app.compaction_config_path.clone();
    let mut config = context_compaction::Config::read(&config_path).unwrap();
    // A new chat has no warm cache, so the Compaction model writes the summary (D14).
    config.tail_tokens = 1; // The last turn alone is the tail.
    config.summary_tokens = 100;
    config.min_fold_tokens = 100;
    config.persist(&config_path).unwrap();
    let requests = Arc::new(Mutex::new(Vec::<Value>::new()));
    let captured = requests.clone();
    let mock = Router::new().route("/responses", post(move |Json(body): Json<Value>| {
        let captured = captured.clone();
        async move {
            captured.lock().await.push(body);
            let event = json!({"type":"response.completed","response":{"status":"completed",
                "usage":{"input_tokens":700,"output_tokens":7},
                "output":[{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Folded earlier work"}]}]}});
            ([("content-type","text/event-stream")], format!("data: {event}\n\n"))
        }
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, mock).await.unwrap();
    });
    app.provider = provider::Provider::for_test(format!("http://{address}/responses"));
    let sid = conversation(&app).await;
    let id = queued(&app, &sid).await;
    let mut run = app.run(&id).await.unwrap();
    run["compaction_only"] = json!(true);
    run["input"] = json!([{"role":"user","content":"old ".repeat(2_000)},
        {"role":"assistant","content":"done"},{"role":"user","content":"/compact"}]);
    app.save(&mut run).await.unwrap();
    app.store
        .put(
            &format!("compaction_request:{sid}"),
            &json!({"state":"pending","source":"command","focus":"the API design"}),
        )
        .await
        .unwrap();
    running(&app, &id, "compact-only").await;
    execute_run(
        app.clone(),
        id.clone(),
        "compact-only".into(),
        CancellationToken::new(),
    )
    .await
    .unwrap();
    let done = app.run(&id).await.unwrap();
    assert_eq!(done["status"], "completed");
    assert_eq!(done["compactions"], 1);
    // The background job carried who added its model: the agent's owner, so the usage feed gets
    // the call once and never as a catalog model.
    let fed = done["compaction_feed"].as_object().unwrap();
    assert_eq!(fed.len(), 1);
    assert!(fed
        .values()
        .all(|row| row["connection_owner_id"] == "admin"));
    let rows: Vec<(bool, i64)> =
        sqlx::query_as("SELECT catalog,input_tokens FROM usage_turns WHERE input_tokens>0")
            .fetch_all(&app.store.app_pool)
            .await
            .unwrap();
    assert_eq!(rows, vec![(false, 700)]);
    let requests = requests.lock().await;
    assert_eq!(requests.len(), 1, "only the summary call is made");
    assert!(requests[0]["input"].to_string().contains("the API design"));
    let context = app.store.context(&sid).await.unwrap();
    assert!(context[0].to_string().contains("Folded earlier work"));
    // The closing reply is shown in the chat but never enters the agent's context.
    assert!(!context.iter().any(|item| item["role"] == "assistant"));
    let replies: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM chat WHERE session_id=? AND role='assistant' AND run_id=?",
    )
    .bind(&sid)
    .bind(&id)
    .fetch_one(&app.store.pool)
    .await
    .unwrap();
    assert_eq!(replies, 1);
    let request = app
        .store
        .get(&format!("compaction_request:{sid}"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(request["state"], "started");
}
