//! Tests of `chat_controls.rs` (a file named *tests.rs, so source scans such as
//! `every_new_run_reaches_a_reserving_writer` read only app code).
use super::*;
use crate::model_selection::ModelSelectionStoreExt;
use crate::runtime_tests::{fixture, selection_fixture};
#[tokio::test]
async fn composer_model_is_private_fenced_and_pinned_without_changing_standard() {
    let (_root, app) = fixture().await;
    let catalog = selection_fixture(&app).await;
    let Json(session) = create_session(
        State(app.clone()),
        Json(json!({"client_request_id":uuid()})),
    )
    .await
    .unwrap();
    let sid = session["id"].as_str().unwrap().to_owned();
    let Json(options) = chat_controls_get(State(app.clone()), Path(sid.clone()))
        .await
        .unwrap();
    assert_eq!(options["models"].as_array().unwrap().len(), 3);
    assert!(!options.to_string().contains("credential:"));
    assert!(!options.to_string().contains("token-"));
    let request = uuid();
    let body = || ChatModelBody {
        entry_id: Some("two".into()),
        expected_revision: 0,
        client_request_id: request.clone(),
        effort: None,
    };
    let Json(saved) = chat_model_set(State(app.clone()), Path(sid.clone()), Json(body()))
        .await
        .unwrap();
    assert_eq!(saved["revision"], 1);
    assert_eq!(
        chat_model_set(State(app.clone()), Path(sid.clone()), Json(body()))
            .await
            .unwrap()
            .0,
        saved
    );
    assert!(chat_model_set(
        State(app.clone()),
        Path(sid.clone()),
        Json(ChatModelBody {
            entry_id: Some("one".into()),
            expected_revision: 0,
            client_request_id: uuid(),
            effort: None
        })
    )
    .await
    .is_err());
    let (_, Json(sent)) = send(
        State(app.clone()),
        Path(sid.clone()),
        Json(json!({"text":"hello","client_message_id":uuid()})),
    )
    .await
    .unwrap();
    let run = app.run(sent["run_id"].as_str().unwrap()).await.unwrap();
    assert_eq!(run["selection_plan"]["custom_entry_id"], "two");
    assert_eq!(run["provider_selection"]["model"], "model-two");
    assert_eq!(
        app.store
            .model_catalog_of("admin")
            .await
            .unwrap()
            .agent_models["shared_default"]
            .roles,
        catalog.agent_models["shared_default"].roles
    );
}
#[tokio::test]
async fn conversation_effort_is_per_model_validated_and_reset_by_a_model_switch() {
    let (_root, app) = fixture().await;
    selection_fixture(&app).await;
    let Json(session) = create_session(
        State(app.clone()),
        Json(json!({"client_request_id":uuid()})),
    )
    .await
    .unwrap();
    let sid = session["id"].as_str().unwrap().to_owned();
    let Json(options) = chat_controls_get(State(app.clone()), Path(sid.clone()))
        .await
        .unwrap();
    let two = options["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["entry_id"] == "two")
        .unwrap()
        .clone();
    let level = two["efforts"][0]
        .as_str()
        .expect("fixture model lists efforts")
        .to_owned();
    let set = |revision, entry: &str, effort: Option<&str>| ChatModelBody {
        entry_id: Some(entry.into()),
        expected_revision: revision,
        client_request_id: uuid(),
        effort: effort.map(str::to_owned),
    };
    assert!(chat_model_set(
        State(app.clone()),
        Path(sid.clone()),
        Json(set(0, "two", Some("turbo")))
    )
    .await
    .is_err());
    let Json(saved) = chat_model_set(
        State(app.clone()),
        Path(sid.clone()),
        Json(set(0, "two", Some(&level))),
    )
    .await
    .unwrap();
    assert_eq!(saved["effort"], level);
    let (_, Json(sent)) = send(
        State(app.clone()),
        Path(sid.clone()),
        Json(json!({"text":"hi","client_message_id":uuid()})),
    )
    .await
    .unwrap();
    // Admission adopts the saved entry and its effort.
    let mut run = app.run(sent["run_id"].as_str().unwrap()).await.unwrap();
    assert_eq!(run["selection_plan"]["custom_entry_id"], "two");
    assert_eq!(run["chat_effort"], level);
    // Switching models without an effort returns to that model's saved default.
    let Json(saved) = chat_model_set(
        State(app.clone()),
        Path(sid.clone()),
        Json(set(1, "one", None)),
    )
    .await
    .unwrap();
    assert!(saved["effort"].is_null());
    assert!(apply_chat_model_preference(&app, &mut run).await.unwrap());
    assert!(run["chat_effort"].is_null());
}

#[tokio::test]
async fn composer_model_choice_applies_at_next_loop_boundary_without_a_message() {
    let (_root, app) = fixture().await;
    let catalog = selection_fixture(&app).await;
    let Json(session) = create_session(
        State(app.clone()),
        Json(json!({"client_request_id":uuid()})),
    )
    .await
    .unwrap();
    let sid = session["id"].as_str().unwrap().to_owned();
    let (_, Json(sent)) = send(
        State(app.clone()),
        Path(sid.clone()),
        Json(json!({"text":"hi","client_message_id":uuid()})),
    )
    .await
    .unwrap();
    let mut run = app.run(sent["run_id"].as_str().unwrap()).await.unwrap();
    let original = run["selection_plan"].clone();
    let compaction = run["compaction_selection_plan"].clone();
    let _ = chat_model_set(
        State(app.clone()),
        Path(sid.clone()),
        Json(ChatModelBody {
            entry_id: Some("two".into()),
            expected_revision: 0,
            client_request_id: uuid(),
            effort: None,
        }),
    )
    .await
    .unwrap();
    assert_eq!(
        app.run(sent["run_id"].as_str().unwrap()).await.unwrap()["selection_plan"],
        original
    );
    assert!(apply_chat_model_preference(&app, &mut run).await.unwrap());
    assert_eq!(run["provider_selection"]["model"], "model-two");
    assert_eq!(run["chat_model_revision"], 1);
    assert_eq!(run["compaction_selection_plan"], compaction);
    assert!(!apply_chat_model_preference(&app, &mut run).await.unwrap());
    assert_eq!(app.store.chat_snapshot(&sid).await.unwrap().0.len(), 1);
    assert_eq!(
        app.store
            .model_catalog_of("admin")
            .await
            .unwrap()
            .agent_models["shared_default"]
            .roles,
        catalog.agent_models["shared_default"].roles
    );
}

/// Only the chat's message endpoint marks a typed message (docs/auto-plus.md, "Tasks"): an
/// automation or extension admits through `prepare_message` without the mark.
#[tokio::test]
async fn only_the_message_endpoint_marks_a_typed_message() {
    let (_root, app) = fixture().await;
    selection_fixture(&app).await;
    let Json(session) = create_session(
        State(app.clone()),
        Json(json!({"client_request_id":uuid()})),
    )
    .await
    .unwrap();
    let sid = session["id"].as_str().unwrap().to_owned();
    let prepared = crate::api::chat::prepare_message(
        &app,
        &sid,
        &json!({"client_message_id":uuid(),"text":"from an automation"}),
        None,
    )
    .await
    .unwrap();
    let (_, run) = prepared
        .docs
        .iter()
        .find(|(key, _)| key.starts_with("run:"))
        .unwrap();
    assert!(run["auto_plus"]["typed_request"].is_null());
    let (_, Json(sent)) = send(
        State(app.clone()),
        Path(sid.clone()),
        Json(json!({"text":"hi","client_message_id":uuid()})),
    )
    .await
    .unwrap();
    let run = app.run(sent["run_id"].as_str().unwrap()).await.unwrap();
    assert_eq!(run["auto_plus"]["typed_request"], sent["run_id"]);
}

#[tokio::test]
async fn a_run_left_on_auto_plus_goes_back_to_its_modes_plan() {
    let (_root, app) = fixture().await;
    selection_fixture(&app).await;
    let Json(session) = create_session(
        State(app.clone()),
        Json(json!({"client_request_id":uuid()})),
    )
    .await
    .unwrap();
    let sid = session["id"].as_str().unwrap().to_owned();
    let (_, Json(sent)) = send(
        State(app.clone()),
        Path(sid.clone()),
        Json(json!({"text":"hi","client_message_id":uuid()})),
    )
    .await
    .unwrap();
    let mut run = app.run(sent["run_id"].as_str().unwrap()).await.unwrap();
    let model = run["selection_plan"]["candidates"][0]["upstream_model"].clone();
    assert!(!apply_chat_model_preference(&app, &mut run).await.unwrap());
    // What a later release leaves when it moved the chat up and then is rolled back.
    run["chat_model_auto_plus"] = json!(true);
    run["selection_plan"] = json!({"candidates":[{"upstream_model":"stronger"}]});
    run["chat_effort"] = json!("high");
    assert!(apply_chat_model_preference(&app, &mut run).await.unwrap());
    assert_eq!(
        run["selection_plan"]["candidates"][0]["upstream_model"],
        model
    );
    assert_eq!(run["provider_selection"]["model"], model);
    assert_eq!(run["chat_model_auto_plus"], false);
    assert!(
        run["chat_effort"].is_null(),
        "the chat's own effort: none saved"
    );
    assert!(!apply_chat_model_preference(&app, &mut run).await.unwrap());
}

#[tokio::test]
async fn models_page_role_changes_apply_at_next_loop_boundary() {
    let (_root, app) = fixture().await;
    let mut catalog = selection_fixture(&app).await;
    let Json(session) = create_session(
        State(app.clone()),
        Json(json!({"client_request_id":uuid()})),
    )
    .await
    .unwrap();
    let sid = session["id"].as_str().unwrap().to_owned();
    let (_, Json(sent)) = send(
        State(app.clone()),
        Path(sid.clone()),
        Json(json!({"text":"hi","client_message_id":uuid()})),
    )
    .await
    .unwrap();
    let mut run = app.run(sent["run_id"].as_str().unwrap()).await.unwrap();
    assert!(!apply_chat_model_preference(&app, &mut run).await.unwrap());
    let roster = catalog.agent_models.get_mut("shared_default").unwrap();
    roster
        .roles
        .get_mut(&model_selection::ModelRole::Standard)
        .unwrap()
        .entry_id = "two".into();
    roster.roles.insert(
        model_selection::ModelRole::Compaction,
        model_selection::RoleAssignment::new("two"),
    );
    roster.aliases.insert("two".into(), vec!["one".into()]);
    catalog = app
        .store
        .save_model_catalog(&catalog, catalog.revision)
        .await
        .unwrap();
    assert!(apply_chat_model_preference(&app, &mut run).await.unwrap());
    assert_eq!(run["provider_selection"]["model"], "model-two");
    assert_eq!(
        run["compaction_selection_plan"]["candidates"][0]["upstream_model"],
        "model-two"
    );
    assert!(!apply_chat_model_preference(&app, &mut run).await.unwrap());
    // Removing the appointment falls back to the defaults instead of clearing the plan.
    catalog
        .agent_models
        .get_mut("shared_default")
        .unwrap()
        .roles
        .remove(&model_selection::ModelRole::Compaction);
    app.store
        .save_model_catalog(&catalog, catalog.revision)
        .await
        .unwrap();
    apply_chat_model_preference(&app, &mut run).await.unwrap();
    assert!(run["compaction_selection_plan"]["candidates"][0]["upstream_model"].is_string());
}

#[tokio::test]
async fn active_run_picks_up_composer_model_and_mode_on_next_call() {
    let _fence = crate::runtime_tests::COMPONENT_FAILURE_FENCE.lock().await;
    use axum::{routing::post, Router};
    use std::sync::Arc;
    use tokio::sync::{Mutex, Notify};
    struct Shared {
        calls: Mutex<Vec<Value>>,
        started: Notify,
        release: Notify,
    }
    let shared = Arc::new(Shared {
        calls: Mutex::new(vec![]),
        started: Notify::new(),
        release: Notify::new(),
    });
    let handler = shared.clone();
    let router=Router::new().route("/responses",post(move|Json(body):Json<Value>|{
        let shared=handler.clone();
        async move{
            let number={let mut calls=shared.calls.lock().await;calls.push(body);calls.len()};
            let response=if number==1{
                shared.started.notify_one();shared.release.notified().await;
                json!({"status":"completed","usage":{"input_tokens":12,"output_tokens":1},
                    "output":[{"type":"function_call","call_id":"discover","name":"get_time","arguments":"{}"}]})
            }else{
                json!({"status":"completed","usage":{"input_tokens":23,"output_tokens":2},
                    "output":[{"type":"message","role":"assistant","content":[{"type":"output_text","text":"boundary complete"}]}]})
            };
            ([( "content-type","text/event-stream")],format!("data: {}\n\n",json!({"type":"response.completed","response":response})))
        }
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    let (_root, mut app) = fixture().await;
    selection_fixture(&app).await;
    app.provider = provider::Provider::for_test(format!("http://{addr}/responses"));
    let Json(session) = create_session(
        State(app.clone()),
        Json(json!({"client_request_id":uuid()})),
    )
    .await
    .unwrap();
    let sid = session["id"].as_str().unwrap().to_owned();
    let (_, Json(sent)) = send(
        State(app.clone()),
        Path(sid.clone()),
        Json(json!({"text":"discover and finish","client_message_id":uuid()})),
    )
    .await
    .unwrap();
    let rid = sent["run_id"].as_str().unwrap().to_owned();
    let mut run = app.run(&rid).await.unwrap();
    assert!(app
        .store
        .claim_run(&mut run, "fixture-loop", "boundary-test")
        .await
        .unwrap());
    let runner = tokio::spawn(crate::execute_run(
        app.clone(),
        rid.clone(),
        "boundary-test".into(),
        CancellationToken::new(),
    ));
    tokio::time::timeout(Duration::from_secs(10), shared.started.notified())
        .await
        .unwrap();
    // The mode comes first: a later mode switch would drop the chat's own model pick.
    let _ = session_mode_set(
        State(app.clone()),
        Path(sid.clone()),
        Json(SessionModeBody {
            mode: "plan".into(),
            expected_revision: Some(0),
            confirm_write: false,
        }),
    )
    .await
    .unwrap();
    let _ = chat_model_set(
        State(app.clone()),
        Path(sid.clone()),
        Json(ChatModelBody {
            entry_id: Some("two".into()),
            expected_revision: 0,
            client_request_id: uuid(),
            effort: None,
        }),
    )
    .await
    .unwrap();
    shared.release.notify_one();
    tokio::time::timeout(Duration::from_secs(15), runner)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let calls = shared.calls.lock().await;
    let ended = app.run(&rid).await.unwrap();
    assert_eq!(
        calls.len(),
        2,
        "status={} error={} pending={} output={}",
        ended["status"],
        ended["error"],
        ended["pending"],
        ended["input"]
            .as_array()
            .and_then(|input| input.last())
            .cloned()
            .unwrap_or_default()
    );
    assert_eq!(calls[0]["model"], "model-one");
    assert_eq!(calls[1]["model"], "model-two");
    let mut run = app.run(&rid).await.unwrap();
    assert_eq!(run["dispatch_mode"]["execution_mode"], "plan");
    assert_eq!(
        run["compaction_selection_plan"]["candidates"][0]["upstream_model"],
        "model-one"
    );
    assert_eq!(run["usage"]["input_tokens"], 35);
    app.save(&mut run).await.unwrap();
    tokio::time::sleep(Duration::from_secs(1)).await;
    app.save(&mut run).await.unwrap();
    let totals = app
        .store
        .get(&format!("session_usage:{sid}"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(totals["input_tokens"], 35);
    assert_eq!(totals["output_tokens"], 3);
    assert_eq!(totals["reported_calls"], 2);
    let (messages, _) = app.store.chat_snapshot(&sid).await.unwrap();
    assert_eq!(
        messages.iter().filter(|row| row["role"] == "user").count(),
        1
    );
    assert_eq!(
        messages
            .iter()
            .filter(|row| row["role"] == "assistant")
            .count(),
        1
    );
    assert!(app
        .store
        .tool_result(&sid, &rid, "discover")
        .await
        .unwrap()
        .is_some());
    assert_eq!(messages.last().unwrap()["content"], "boundary complete");
    server.abort();
}

#[tokio::test]
async fn mode_control_requires_current_revision_and_confirmation_to_widen() {
    let (_root, app) = fixture().await;
    let Json(session) = create_session(
        State(app.clone()),
        Json(json!({"client_request_id":uuid()})),
    )
    .await
    .unwrap();
    let sid = session["id"].as_str().unwrap().to_owned();
    let change = |mode: &str, revision, confirmed| SessionModeBody {
        mode: mode.into(),
        expected_revision: Some(revision),
        confirm_write: confirmed,
    };
    assert!(session_mode_set(
        State(app.clone()),
        Path(sid.clone()),
        Json(change("auto", 0, false))
    )
    .await
    .is_err());
    assert_eq!(session_mode(&app, &sid).await.unwrap()["revision"], 0);
    let _ = session_mode_set(
        State(app.clone()),
        Path(sid.clone()),
        Json(change("plan", 0, false)),
    )
    .await
    .unwrap();
    assert!(session_mode_set(
        State(app.clone()),
        Path(sid.clone()),
        Json(change("auto", 0, true))
    )
    .await
    .is_err());
    let _ = session_mode_set(
        State(app.clone()),
        Path(sid.clone()),
        Json(change("auto", 1, true)),
    )
    .await
    .unwrap();
    assert_eq!(
        session_mode(&app, &sid).await.unwrap()["execution_mode"],
        "auto"
    );
}

#[tokio::test]
async fn mode_switch_returns_the_chat_to_the_mode_model() {
    let (_root, app) = fixture().await;
    selection_fixture(&app).await;
    let Json(session) = create_session(
        State(app.clone()),
        Json(json!({"client_request_id":uuid()})),
    )
    .await
    .unwrap();
    let sid = session["id"].as_str().unwrap().to_owned();
    let pick = ChatModelBody {
        entry_id: Some("two".into()),
        expected_revision: 0,
        client_request_id: uuid(),
        effort: None,
    };
    let _ = chat_model_set(State(app.clone()), Path(sid.clone()), Json(pick))
        .await
        .unwrap();
    let mode = SessionModeBody {
        mode: "plan".into(),
        expected_revision: Some(0),
        confirm_write: false,
    };
    let _ = session_mode_set(State(app.clone()), Path(sid.clone()), Json(mode))
        .await
        .unwrap();
    let Json(options) = chat_controls_get(State(app.clone()), Path(sid))
        .await
        .unwrap();
    assert_eq!(
        options["model"],
        json!({"entry_id":null,"effort":null,"revision":2})
    );
    // The picker's default row carries the model's bare display name for the change row.
    let default = &options["models"][0];
    assert_eq!(
        default["label"],
        format!("Mode default · {}", default["display"].as_str().unwrap())
    );
}

#[tokio::test]
async fn preferences_file_controls_new_session_default_and_auto_confirmation() {
    let (root, mut app) = fixture().await;
    app.chat_preferences_path = root.path().join("config/chat.json");
    std::fs::create_dir_all(app.chat_preferences_path.parent().unwrap()).unwrap();
    let write = |default: &str, confirm: bool| {
        std::fs::write(
            &app.chat_preferences_path,
            json!({"chat_common":{"execution_mode":{
            "default_mode":default,"confirm_auto_mode":confirm}}})
            .to_string(),
        )
        .unwrap()
    };
    write("auto", false);
    let Json(session) = create_session(
        State(app.clone()),
        Json(json!({"client_request_id":uuid()})),
    )
    .await
    .unwrap();
    let sid = session["id"].as_str().unwrap().to_owned();
    let mode = session_mode(&app, &sid).await.unwrap();
    assert_eq!(mode["execution_mode"], "auto");
    let Json(controls) = chat_controls_get(State(app.clone()), Path(sid.clone()))
        .await
        .unwrap();
    assert_eq!(controls["confirm_auto_mode"], false);
    let _ = session_mode_set(
        State(app.clone()),
        Path(sid.clone()),
        Json(SessionModeBody {
            mode: "plan".into(),
            expected_revision: Some(0),
            confirm_write: false,
        }),
    )
    .await
    .unwrap();
    assert!(session_mode_set(
        State(app.clone()),
        Path(sid.clone()),
        Json(SessionModeBody {
            mode: "auto".into(),
            expected_revision: None,
            confirm_write: false,
        })
    )
    .await
    .is_err());
    let _ = session_mode_set(
        State(app.clone()),
        Path(sid.clone()),
        Json(SessionModeBody {
            mode: "auto".into(),
            expected_revision: Some(1),
            confirm_write: false,
        }),
    )
    .await
    .unwrap();
    let _ = session_mode_set(
        State(app.clone()),
        Path(sid.clone()),
        Json(SessionModeBody {
            mode: "plan".into(),
            expected_revision: Some(2),
            confirm_write: false,
        }),
    )
    .await
    .unwrap();
    write("ask", true);
    let Json(controls) = chat_controls_get(State(app.clone()), Path(sid.clone()))
        .await
        .unwrap();
    assert_eq!(controls["confirm_auto_mode"], true);
    assert!(session_mode_set(
        State(app.clone()),
        Path(sid.clone()),
        Json(SessionModeBody {
            mode: "auto".into(),
            expected_revision: Some(3),
            confirm_write: false,
        })
    )
    .await
    .is_err());
    let _ = session_mode_set(
        State(app.clone()),
        Path(sid.clone()),
        Json(SessionModeBody {
            mode: "auto".into(),
            expected_revision: Some(3),
            confirm_write: true,
        }),
    )
    .await
    .unwrap();
    // A named chat: an unnamed creation now returns the untouched chat above (draft reuse).
    let Json(next) = create_session(
        State(app.clone()),
        Json(json!({"client_request_id":uuid(),"title":"Next"})),
    )
    .await
    .unwrap();
    let next_mode = session_mode(&app, next["id"].as_str().unwrap())
        .await
        .unwrap();
    assert_eq!(next_mode["execution_mode"], "ask");
}

#[tokio::test]
async fn an_agents_saved_default_mode_wins_over_the_app_wide_one() {
    let (root, mut app) = fixture().await;
    app.chat_preferences_path = root.path().join("config/chat.json");
    std::fs::create_dir_all(app.chat_preferences_path.parent().unwrap()).unwrap();
    std::fs::write(
        &app.chat_preferences_path,
        json!({"chat_common":{"execution_mode":{"default_mode":"auto"}}}).to_string(),
    )
    .unwrap();
    let new_mode = |config: Value| {
        let app = app.clone();
        async move {
            crate::chat_config::new_chat_mode(
                &app.store,
                &app.chat_preferences_path,
                "shared_default",
                &config,
            )
            .await
            .unwrap()
        }
    };
    let saved = |mode: &str, saved: bool| json!({"default_execution_mode":mode,"default_execution_mode_saved":saved});
    assert_eq!(new_mode(saved("ask", true)).await, "ask");
    assert_eq!(new_mode(saved("plan", true)).await, "plan");
    // Never chosen: the app-wide preference decides, as before.
    assert_eq!(new_mode(saved("ask", false)).await, "auto");
    std::fs::write(&app.chat_preferences_path, json!({}).to_string()).unwrap();
    assert_eq!(new_mode(saved("ask", false)).await, "ask");
    std::fs::write(
        &app.chat_preferences_path,
        json!({"chat_common":{"execution_mode":{"default_mode":"auto"}}}).to_string(),
    )
    .unwrap();
    // The agent's own chat setting comes before its saved default.
    let record = crate::chat_config::record(&app.store, "shared_default", "chat")
        .await
        .unwrap();
    let body = serde_json::from_value(json!({
        "patch": {"chat_common": {"execution_mode": {"default_mode": "plan"}}},
        "expected_revision": record["revision"]}))
    .unwrap();
    crate::chat_config::patch(
        axum::Extension(app.clone()),
        Path(("shared_default".to_owned(), "chat".to_owned())),
        Json(body),
    )
    .await
    .unwrap();
    assert_eq!(new_mode(saved("ask", true)).await, "plan");
    std::fs::write(&app.chat_preferences_path, json!({}).to_string()).unwrap();
    assert_eq!(new_mode(saved("ask", false)).await, "plan");
}
