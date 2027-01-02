//! Runtime acceptance tests: Model selection, catalogs, providers, failover and provider recovery.
use super::*;
use crate::account_catalog::AccountModelsStoreExt;
use crate::model_selection::ModelSelectionStoreExt;
use crate::platform_catalog::PlatformModelsStoreExt;
use crate::store::StoreRootExt;
use webagent_access_host_storage::AccessRepositoryStore;
use webagent_access_host_storage::AccountsInit;
use webagent_access_host_storage::CapabilityStore;

#[tokio::test]
async fn default_agent_model_is_saved_independently_of_global_settings() {
    let (_root, app) = fixture().await;
    let initial = agent_model(State(app.clone()), Path("shared_default".into()))
        .await
        .unwrap()
        .0;
    assert_eq!(initial["model"], DEFAULT_AGENT_MODEL);
    let saved = agent_model_set(
        State(app.clone()),
        Path("shared_default".into()),
        Json(json!({"model":"gpt-6-sol"})),
    )
    .await
    .unwrap()
    .0;
    assert_eq!(saved["provider"], "openai_subscription");
    assert_eq!(saved["model"], "gpt-6-sol");
    assert_eq!(
        app.store.get("settings").await.unwrap().unwrap()["model"],
        "fixture"
    );
    assert_eq!(
        agent_model(State(app.clone()), Path("shared_default".into()))
            .await
            .unwrap()
            .0["model"],
        "gpt-6-sol"
    );
    assert_eq!(
        agent_model(State(app), Path("unknown".into()))
            .await
            .unwrap_err()
            .0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn old_default_model_is_migrated_once_and_new_choices_are_preserved() {
    let (_root, app) = fixture().await;
    app.store
        .save_agent_model(&json!({"provider":"openai_subscription","model":"gpt-5.4"}))
        .await
        .unwrap();
    migrate_default_agent_model(&app.store).await.unwrap();
    assert_eq!(
        app.store.agent_model().await.unwrap()["model"],
        DEFAULT_AGENT_MODEL
    );
    app.store
        .save_agent_model(&json!({"provider":"openai_subscription","model":"gpt-6-sol"}))
        .await
        .unwrap();
    migrate_default_agent_model(&app.store).await.unwrap();
    assert_eq!(app.store.agent_model().await.unwrap()["model"], "gpt-6-sol");
}

#[tokio::test]
async fn vision_capable_candidates_receive_sent_images_and_others_keep_text() {
    use axum::routing::post;
    let (_root, mut app) = fixture().await;
    let requests = Arc::new(Mutex::new(Vec::<Value>::new()));
    let captured = requests.clone();
    let mock = Router::new().route("/responses", post(
        |AxumState(requests): AxumState<Arc<Mutex<Vec<Value>>>>, Json(body): Json<Value>| async move {
            requests.lock().await.push(body);
            let output = json!([{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Seen."}]}]);
            let event = json!({"type":"response.completed","response":{"status":"completed","output":output}});
            ([("content-type","text/event-stream")], format!("data: {event}\n\n"))
        }
    )).with_state(captured);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, mock).await.unwrap();
    });
    app.provider = provider::Provider::for_test(format!("http://{address}/responses"));
    for (sees, generation) in [(true, "vision"), (false, "text-only")] {
        let sid = conversation(&app).await;
        let aid = uuid();
        let _ = crate::api::upload(
            State(app.clone()),
            Path(sid.clone()),
            Json(json!({"client_upload_id":aid,
            "name":"dot.png","media_type":"image/png","data":"iVBORw0KGgo="})),
        )
        .await
        .unwrap();
        let (_, Json(sent)) = send(
            State(app.clone()),
            Path(sid.clone()),
            Json(json!({"client_message_id":uuid(),
            "text":"What is this?","attachment_ids":[aid]})),
        )
        .await
        .unwrap();
        let id = sent["run_id"].as_str().unwrap().to_owned();
        // Hydrate as the scheduler would, and mark the candidate as the plan would for a vision entry.
        let mut run = app.run(&id).await.unwrap();
        run["input"] = json!(app.store.context(&sid).await.unwrap());
        run["context_hydration_pending"] = json!(false);
        run["selection_plan"]["candidates"][0]["vision"] = json!(sees);
        app.store.put(&key("run", &id), &run).await.unwrap();
        running(&app, &id, generation).await;
        execute_run(
            app.clone(),
            id.clone(),
            generation.into(),
            CancellationToken::new(),
        )
        .await
        .unwrap();
        assert_eq!(app.run(&id).await.unwrap()["status"], "completed");
        // Session naming shares the mock provider; the chat call is the one carrying this message.
        let user = requests
            .lock()
            .await
            .drain(..)
            .flat_map(|request| request["input"].as_array().cloned().unwrap_or_default())
            .find(|item| item["role"] == "user" && item.to_string().contains("What is this?"))
            .unwrap();
        let image = json!({"type":"input_image","image_url":"data:image/png;base64,iVBORw0KGgo="});
        if sees {
            assert_eq!(
                user["content"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|part| **part == image)
                    .count(),
                1
            );
        } else {
            assert!(user
                .to_string()
                .contains("Image description is not available"));
            assert!(!user.to_string().contains("input_image"));
        }
        // Durable context keeps text either way; the image is call-scoped.
        let context = app.store.context(&sid).await.unwrap();
        assert!(!json!(context).to_string().contains("input_image"));
        assert!(!app.run(&id).await.unwrap()["input"]
            .to_string()
            .contains("input_image"));
    }
    server.abort();
}

#[tokio::test]
async fn agent_model_settings_normalize_without_losing_selected_model() {
    let (_root, app) = fixture().await;
    app.store
        .save_agent_model(&json!({"provider":"openai_subscription","model":"legacy-chosen"}))
        .await
        .unwrap();
    migrate_provider_selection(&app.store).await.unwrap();
    migrate_provider_selection(&app.store).await.unwrap();
    let value = app.store.agent_model().await.unwrap();
    assert_eq!(
        value,
        json!({"provider":"openai_subscription","model":"legacy-chosen"})
    );
    let read = agent_model(State(app.clone()), Path("shared_default".into()))
        .await
        .unwrap()
        .0;
    assert_eq!(read["provider"], "openai_subscription");
    assert_eq!(read["model"], "legacy-chosen");
}

#[tokio::test]
async fn unsupported_provider_is_rejected_without_changing_settings() {
    let (_root, app) = fixture().await;
    let original = json!({"model":"original","provider":"openai_subscription"});
    app.store.save_agent_model(&original).await.unwrap();
    for provider in [json!("unsupported"), json!(null), json!(7)] {
        let body = json!({"model":"replacement","provider":provider});
        assert_eq!(
            settings(State(app.clone()), Json(body.clone()))
                .await
                .unwrap_err()
                .0,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            agent_model_set(
                State(app.clone()),
                Path("shared_default".into()),
                Json(body)
            )
            .await
            .unwrap_err()
            .0,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(app.store.agent_model().await.unwrap(), original);
    }
}

#[tokio::test]
/// Verify an ability that requires a model role stays off until its picker resolves a capable model.
async fn image_generation_stays_off_without_an_image_out_model() {
    use axum::routing::post;

    let (_root, mut app) = fixture().await;
    let mut levels = app.store.capability_levels("shared_default").await.unwrap();
    for id in ["operator", "member", "visitor"] {
        let mut level = levels.levels[id].clone();
        level.ability_exposure.insert(
            "image_generation".into(),
            crate::access::capabilities::Exposure::Loaded,
        );
        levels = app
            .store
            .save_capability_level("shared_default", level, levels.revision)
            .await
            .unwrap();
    }
    set_tool_permission(&app, "generate_image", access::Permission::Auto).await;
    let requests = Arc::new(Mutex::new(Vec::<Value>::new()));
    let captured = requests.clone();
    let mock = Router::new()
        .route(
            "/responses",
            post(
                |AxumState(requests): AxumState<Arc<Mutex<Vec<Value>>>>,
                 Json(body): Json<Value>| async move {
                    requests.lock().await.push(body);
                    let event = json!({"type":"response.completed","response":{"status":"completed",
                    "output":[{"type":"message","role":"assistant",
                        "content":[{"type":"output_text","text":"Done."}]}]}});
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
    // Whether the model call carried generate_image's schema.
    let offered = |app: App, generation: &'static str| {
        let requests = requests.clone();
        async move {
            requests.lock().await.clear();
            let sid = conversation(&app).await;
            let sent = send(
                State(app.clone()),
                Path(sid.clone()),
                Json(json!({"client_message_id":uuid(),"text":"draw a cat"})),
            )
            .await
            .unwrap();
            let id = sent.1 .0["run_id"].as_str().unwrap().to_owned();
            running(&app, &id, generation).await;
            execute_fixture_journey(
                app.clone(),
                id.clone(),
                generation.into(),
                CancellationToken::new(),
            )
            .await;
            let requests = requests.lock().await;
            assert!(!requests.is_empty());
            requests.iter().any(|body| {
                body["tools"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|tool| tool["name"] == "generate_image")
            })
        }
    };
    assert!(!offered(app.clone(), "role-missing").await);

    let mut catalog = app.store.model_catalog_of("admin").await.unwrap();
    let standard = catalog.agent_models["shared_default"].roles
        [&model_selection::ModelRole::Standard]
        .entry_id
        .clone();
    // No Image slot: the Image picker inherits an image-capable Default model.
    catalog
        .entries
        .get_mut(&standard)
        .unwrap()
        .capabilities
        .insert("image".into());
    app.store
        .save_model_catalog(&catalog, catalog.revision)
        .await
        .unwrap();
    assert!(offered(app.clone(), "default-image-capable").await);
    server.abort();
}
#[tokio::test]
async fn model_selection_admission_pins_agent_model_prompt_and_credentials() {
    let (_root, app) = fixture().await;
    let mut catalog = selection_fixture(&app).await;
    app.store
        .upsert_prompt_slot(
            "selection-isolation",
            "DEFAULT PRIVATE PROMPT",
            Some(5),
            None,
            None,
            0,
        )
        .await
        .unwrap();
    let agent = app.store.for_agent("agent-a").await.unwrap();
    sqlx::query("INSERT INTO agent_prompts(id,agent_id,slot_name,order_index,lock,merge_mode,content,revision,updated_at) VALUES('agent-a:selection-isolation','agent-a','selection-isolation',5,0,'replace',?,1,0)")
        .bind(agent.seal_agent(&json!("AGENT A PRIVATE PROMPT")).unwrap()).execute(&agent.agent_pool).await.unwrap();
    for (agent_id, expected_model, expected_token, expected_prompt, excluded) in [
        (
            "shared_default",
            "model-one",
            "token-one",
            "DEFAULT PRIVATE PROMPT",
            "AGENT A PRIVATE PROMPT",
        ),
        (
            "agent-a",
            "model-two",
            "token-two",
            "AGENT A PRIVATE PROMPT",
            "DEFAULT PRIVATE PROMPT",
        ),
    ] {
        let Json(session) = create_session(
            State(app.clone()),
            Json(json!({"client_request_id":uuid(),"agent_id":agent_id})),
        )
        .await
        .unwrap();
        let sid = session["id"].as_str().unwrap().to_owned();
        assert_eq!(session_agent_id(&app, &sid).await.unwrap(), agent_id);
        let (_, Json(accepted)) = send(
            State(app.clone()),
            Path(sid.clone()),
            Json(json!({"client_message_id":uuid(),"text":"hello"})),
        )
        .await
        .unwrap();
        let run = app.run(accepted["run_id"].as_str().unwrap()).await.unwrap();
        assert_eq!(run["agent_id"], agent_id);
        assert_eq!(run["provider_selection"]["model"], expected_model);
        assert!(run["instructions"]
            .as_str()
            .unwrap_or_default()
            .contains(expected_prompt));
        assert!(!run["instructions"].as_str().unwrap().contains(excluded));
        let selection =
            provider::ProviderSelection::parse(&run["provider_selection"], "unused").unwrap();
        assert_eq!(
            app.tokens_for(&selection, &run).await.unwrap()["access_token"],
            expected_token
        );
        if agent_id == "agent-a" {
            catalog
                .agent_models
                .get_mut(agent_id)
                .unwrap()
                .roles
                .insert(
                    model_selection::ModelRole::Standard,
                    model_selection::RoleAssignment::new("one"),
                );
            catalog = app
                .store
                .save_model_catalog(&catalog, catalog.revision)
                .await
                .unwrap();
            assert_eq!(
                app.run_candidate(&run)
                    .await
                    .unwrap()
                    .unwrap()
                    .upstream_model,
                "model-two"
            );
            assert_eq!(
                app.tokens_for(&selection, &run).await.unwrap()["access_token"],
                "token-two"
            );
        }
    }
    assert_eq!(
        app.store
            .list_prompt_slots()
            .await
            .unwrap()
            .iter()
            .filter(|p| p["slot_name"] == "selection-isolation")
            .count(),
        1
    );
    assert_eq!(
        app.store
            .get_prompt_slot("selection-isolation")
            .await
            .unwrap()
            .unwrap()["content"],
        "DEFAULT PRIVATE PROMPT"
    );
}

#[tokio::test]
async fn model_selection_failover_is_ordered_durable_and_revocation_is_live() {
    let (_root, app) = fixture().await;
    let mut catalog = selection_fixture(&app).await;
    let Json(session) = create_session(
        State(app.clone()),
        Json(json!({"client_request_id":uuid(),"agent_id":"agent-a"})),
    )
    .await
    .unwrap();
    let (_, Json(accepted)) = send(
        State(app.clone()),
        Path(session["id"].as_str().unwrap().into()),
        Json(json!({"client_message_id":uuid(),"text":"hello"})),
    )
    .await
    .unwrap();
    let mut run = app.run(accepted["run_id"].as_str().unwrap()).await.unwrap();
    let failure = provider::typed_failure(
        model_selection::FailureKind::ModelUnavailable,
        false,
        "Model unavailable",
    );
    model_failure(&mut run, &failure).unwrap();
    assert_eq!(run["status"], "queued");
    assert_eq!(run["provider_selection"]["model"], "model-one");
    assert_eq!(run["failover_state"]["history"][0]["to_entry_id"], "one");
    app.save(&mut run).await.unwrap();
    let mut restored = app.run(accepted["run_id"].as_str().unwrap()).await.unwrap();
    assert_eq!(restored["failover_state"], run["failover_state"]);
    let selection =
        provider::ProviderSelection::parse(&restored["provider_selection"], "unused").unwrap();
    assert_eq!(
        app.tokens_for(&selection, &restored).await.unwrap()["access_token"],
        "token-one"
    );
    catalog.connections.get_mut("one").unwrap().revoked = true;
    app.store
        .save_model_catalog(&catalog, catalog.revision)
        .await
        .unwrap();
    assert!(app.run_candidate(&restored).await.is_err());
    model_failure(&mut restored, &failure).unwrap();
    assert_eq!(restored["status"], "failed");
    // The chat notice names the failure class, not the model or provider; the operator row
    // carries those.
    assert_eq!(
        restored["error"],
        webagent_engine::runtime::failure::MODEL_UNAVAILABLE
    );
    let row = &restored["_activity_items"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()["item"];
    assert_eq!(row["type"], "model_unreachable");
    assert_eq!(row["model"], restored["provider_selection"]["model"]);
    let detail = row["detail"].as_str().unwrap();
    assert!(detail.contains("no safe retry or eligible backup model remains"));
    assert!(detail.contains("Last error: Model unavailable"));
}

/// Owner decision 2026-11-23: an agent's bridge model answers everyone the agent admits on its
/// owner's link (a member, a widget visitor), like any other model; someone the agent does not
/// admit and a revoked link are still refused, and a caller's own link for the same model on
/// the agent answers that caller.
#[tokio::test]
async fn an_agents_bridge_model_answers_everyone_the_agent_admits() {
    use webagent_accounts_host::AccountsStore;
    let (_root, app) = fixture().await;
    let mut catalog = selection_fixture(&app).await;
    for id in ["one", "two"] {
        catalog.connections.get_mut(id).unwrap().transport =
            model_selection::Transport::OpencodeBridge;
    }
    let catalog = app
        .store
        .save_model_catalog(&catalog, catalog.revision)
        .await
        .unwrap();
    let account = |name: &'static str| {
        let app = app.clone();
        async move {
            let account = app
                .store
                .create_user_account(name, concat!("fixture-only-", "pass", "word-hash"))
                .await
                .unwrap();
            let id = account["user_id"].as_str().unwrap().to_owned();
            app.store
                .update_account_access(&id, 1, crate::access::AccountStatus::Active, "free")
                .await
                .unwrap();
            id
        }
    };
    let member = account("bridge_member").await;
    let outsider = account("bridge_outsider").await;
    app.store
        .set_agent_membership(
            &member,
            "shared_default",
            crate::access::Relationship::Caller,
            0,
        )
        .await
        .unwrap();
    // A widget visitor is admitted exactly as the widget's guest route does it.
    app.store.set_registration_policy("open").unwrap();
    let guest = app.store.create_guest_account().await.unwrap()["user_id"]
        .as_str()
        .unwrap()
        .to_owned();
    app.store
        .set_agent_membership(
            &guest,
            "shared_default",
            crate::access::Relationship::Caller,
            0,
        )
        .await
        .unwrap();
    let plan = catalog.resolve("shared_default").unwrap();
    let state = model_selection::FailoverState {
        candidate_index: 0,
        retries: 0,
        response_started: false,
        uncertain_tool_effect: false,
        history: Vec::new(),
    };
    let run = |user: &str| {
        json!({"id":"bridge-run","agent_id":"shared_default","session_id":"bridge-session",
            "requester_user_id":user,"selection_plan":plan,"failover_state":state})
    };
    let answering = |user: String| {
        let app = app.clone();
        let run = run(&user);
        async move {
            app.run_candidate(&run)
                .await
                .map(|c| c.unwrap().connection_id)
        }
    };
    // Bridge hardening (2026-11-24): only the link owner's own chats count as the owner's, so
    // only they may reach a client running outside the sandbox.
    let owner_chat = |user: String| {
        let app = app.clone();
        let run = run(&user);
        async move {
            app.run_candidate(&run)
                .await
                .unwrap()
                .unwrap()
                .owner_chat(&user)
        }
    };
    for user in ["admin".to_owned(), member.clone(), guest.clone()] {
        assert_eq!(answering(user.clone()).await.unwrap(), "one", "{user}");
    }
    let link_owner = catalog.connections["one"].owner_id.clone();
    for user in ["admin".to_owned(), member.clone(), guest.clone()] {
        assert_eq!(owner_chat(user.clone()).await, user == link_owner, "{user}");
    }
    assert!(!owner_chat(guest.clone()).await);
    // The onboarding agent admits every app login as a member, so no signed-in account is
    // an outsider there.
    assert_eq!(answering(outsider.clone()).await.unwrap(), "one");
    // A member's own link is never used (owner decision 2026-12-04): the agent owner's
    // partition cannot even hold it, so the agent's link keeps answering the member.
    let mut own = catalog.clone();
    let mut connection = own.connections["one"].clone();
    connection.id = "mine".into();
    connection.owner_id = member.clone();
    connection.credential_ref = "credential:mine".into();
    connection.revision = 1;
    let mut entry = own.entries["one"].clone();
    entry.id = "mine".into();
    entry.owner_id = member.clone();
    entry.connection_id = "mine".into();
    entry.revision = 1;
    own.connections.insert("mine".into(), connection);
    own.entries.insert("mine".into(), entry);
    own.agent_models
        .get_mut("shared_default")
        .unwrap()
        .entry_ids
        .push("mine".into());
    assert!(app
        .store
        .save_model_catalog(&own, own.revision)
        .await
        .is_err());
    assert_eq!(answering(member.clone()).await.unwrap(), "one");
    assert!(!owner_chat(member.clone()).await);
    let mut own = app.store.model_catalog_of("admin").await.unwrap();
    // A revoked agent link is refused for everyone, as for any model.
    own.connections.get_mut("one").unwrap().revoked = true;
    app.store
        .save_model_catalog(&own, own.revision)
        .await
        .unwrap();
    for user in [guest, "admin".to_owned()] {
        assert!(answering(user).await.is_err());
    }
}

#[tokio::test]
// A cleared role is authoritative even while legacy credentials still exist.
async fn model_roles_standard_is_required_even_with_legacy_default_and_other_roles() {
    let (_root, app) = fixture().await;
    let mut catalog = selection_fixture(&app).await;
    for agent in ["shared_default", "agent-a"] {
        catalog
            .agent_models
            .get_mut(agent)
            .unwrap()
            .roles
            .remove(&model_selection::ModelRole::Standard);
    }
    app.store
        .save_model_catalog(&catalog, catalog.revision)
        .await
        .unwrap();
    for agent in ["shared_default", "agent-a"] {
        let Json(session) = create_session(
            State(app.clone()),
            Json(json!({"client_request_id":uuid(),"agent_id":agent})),
        )
        .await
        .unwrap();
        let error = send(
            State(app.clone()),
            Path(session["id"].as_str().unwrap().into()),
            Json(json!({"client_message_id":uuid(),"text":"hello"})),
        )
        .await
        .unwrap_err();
        assert_eq!(error.0, StatusCode::CONFLICT);
        assert!(error.1.contains("Text model required"));
        assert!(app.store.active_runs().await.unwrap().is_empty());
    }
}

#[tokio::test]
// Custom admission pins one permitted entry without mutating durable appointments.
async fn model_roles_custom_uses_roster_without_reassigning_standard() {
    let (_root, app) = fixture().await;
    let catalog = selection_fixture(&app).await;
    let Json(session) = create_session(
        State(app.clone()),
        Json(json!({"client_request_id":uuid(),"agent_id":"agent-a"})),
    )
    .await
    .unwrap();
    let (_, Json(accepted)) = send(
        State(app.clone()),
        Path(session["id"].as_str().unwrap().into()),
        Json(json!({"client_message_id":uuid(),"text":"hello","model_entry_id":"one"})),
    )
    .await
    .unwrap();
    let run = app.run(accepted["run_id"].as_str().unwrap()).await.unwrap();
    assert_eq!(run["selection_plan"]["custom_entry_id"], "one");
    assert_eq!(run["provider_selection"]["model"], "model-one");
    // A composer pick brings its own aliases: "one" falls back to "two".
    let candidates: Vec<_> = run["selection_plan"]["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["entry_id"].as_str().unwrap())
        .collect();
    assert_eq!(candidates, ["one", "two"]);
    assert_eq!(app.store.model_catalog_of("admin").await.unwrap(), catalog);
    assert_eq!(
        catalog.resolve("agent-a").unwrap().candidates[0].entry_id,
        "two"
    );
    let Json(other) = create_session(
        State(app.clone()),
        Json(json!({"client_request_id":uuid(),"agent_id":"agent-a"})),
    )
    .await
    .unwrap();
    assert!(send(
        State(app.clone()),
        Path(other["id"].as_str().unwrap().into()),
        Json(json!({"client_message_id":uuid(),"text":"hello","model_entry_id":"not-in-roster"}))
    )
    .await
    .is_err());
}

/// The run as a Compaction call sees it: its own pinned plan and backup state.
fn compaction_dispatch(run: &Value) -> Result<Value> {
    webagent_engine::runtime::failure::role_dispatch_run(
        run,
        model_selection::ModelRole::Compaction,
    )
}

#[tokio::test]
// Compaction owns a separate pinned plan and retry state across storage recovery.
async fn model_roles_compaction_is_pinned_and_failover_is_separate_after_recovery() {
    let (root, app) = fixture().await;
    let mut catalog = selection_fixture(&app).await;
    let Json(session) = create_session(
        State(app.clone()),
        Json(json!({"client_request_id":uuid(),"agent_id":"agent-a"})),
    )
    .await
    .unwrap();
    let (_, Json(accepted)) = send(
        State(app.clone()),
        Path(session["id"].as_str().unwrap().into()),
        Json(json!({"client_message_id":uuid(),"text":"hello"})),
    )
    .await
    .unwrap();
    let id = accepted["run_id"].as_str().unwrap();
    let mut run = app.run(id).await.unwrap();
    let standard = run["selection_plan"].clone();
    let standard_state = run["failover_state"].clone();
    assert_eq!(run["compaction_selection_plan"]["role"], "compaction");
    assert_eq!(
        compaction_dispatch(&run).unwrap()["provider_selection"]["model"],
        "model-two"
    );
    catalog
        .agent_models
        .get_mut("agent-a")
        .unwrap()
        .roles
        .insert(
            model_selection::ModelRole::Compaction,
            model_selection::RoleAssignment::new("one"),
        );
    app.store
        .save_model_catalog(&catalog, catalog.revision)
        .await
        .unwrap();
    webagent_engine::runtime::failure::role_model_failure(
        &mut run,
        model_selection::ModelRole::Compaction,
        &provider::typed_failure(
            model_selection::FailureKind::ModelUnavailable,
            false,
            "unavailable",
        ),
    )
    .unwrap();
    assert_eq!(run["selection_plan"], standard);
    assert_eq!(run["failover_state"], standard_state);
    assert_eq!(run["compaction_failover_state"]["candidate_index"], 1);
    assert_eq!(
        compaction_dispatch(&run).unwrap()["provider_selection"]["model"],
        "model-one"
    );
    app.save(&mut run).await.unwrap();
    let reopened = Store::open(root.path()).await.unwrap();
    let restored = reopened.get(&key("run", id)).await.unwrap().unwrap();
    assert_eq!(
        restored["compaction_selection_plan"],
        run["compaction_selection_plan"]
    );
    assert_eq!(
        restored["compaction_failover_state"],
        run["compaction_failover_state"]
    );
    assert_eq!(restored["selection_plan"], standard);
    catalog = app.store.model_catalog_of("admin").await.unwrap();
    catalog.connections.get_mut("one").unwrap().credential_ref =
        "rotated-compaction-credential".into();
    app.store
        .save_model_catalog(&catalog, catalog.revision)
        .await
        .unwrap();
    assert!(app
        .run_candidate(&compaction_dispatch(&restored).unwrap())
        .await
        .is_err());
}

#[tokio::test]
async fn model_selection_unsafe_failures_do_not_change_candidate() {
    let (_root, app) = fixture().await;
    let catalog = selection_fixture(&app).await;
    let plan = catalog.resolve("agent-a").unwrap();
    for (kind, started, uncertain) in [
        (model_selection::FailureKind::MalformedRequest, false, false),
        (model_selection::FailureKind::Cancelled, false, false),
        (model_selection::FailureKind::PolicyRejected, false, false),
        (model_selection::FailureKind::Transient, true, false),
        (model_selection::FailureKind::Transient, false, true),
    ] {
        let mut run = json!({"agent_id":"agent-a","selection_plan":plan,"failover_state":model_selection::FailoverState::default(),
            "provider_selection":{"provider":"openai_subscription","model":"model-two"},"uncertain":uncertain});
        model_failure(
            &mut run,
            &provider::typed_failure(kind, started, "Sanitized failure"),
        )
        .unwrap();
        assert_eq!(run["status"], "failed");
        assert_eq!(run["failover_state"]["candidate_index"], 0);
        assert_eq!(run["provider_selection"]["model"], "model-two");
    }
}

#[tokio::test]
async fn model_catalog_api_uses_profile_admin_role_and_enforces_csrf_and_retries() {
    let (_root, app) = fixture().await;
    let token = crate::runtime_tests::new_cookie();
    app.store
        .put_account_doc(
            &format!("auth:{}", digest(&json!(token))),
            &json!({"csrf":"catalog-csrf","expires":now()+3600,
        "generation":"fixture-generation","user_id":"admin"}),
        )
        .await
        .unwrap();
    let request = |method: &str, path: &str, cookie: bool, csrf: bool, body: Value| {
        let mut r = Request::builder()
            .method(method)
            .uri(path)
            .header("content-type", "application/json");
        if cookie {
            r = r.header("cookie", format!("v3_session={token}"));
        }
        if csrf {
            r = r.header("x-csrf-token", "catalog-csrf");
        }
        r.body(Body::from(body.to_string())).unwrap()
    };
    let response = router(app.clone())
        .oneshot(request(
            "GET",
            "/api/v3/models/catalog",
            false,
            false,
            Value::Null,
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let response = router(app.clone())
        .oneshot(request(
            "GET",
            "/api/v3/models/catalog",
            true,
            false,
            Value::Null,
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    // Catalog compare-and-swap rejects a stale browser tab without replacing roles.
    let body: Value = serde_json::from_slice(
        &axum::body::to_bytes(response.into_body(), 65536)
            .await
            .unwrap(),
    )
    .unwrap();
    let stale = body["catalog"].clone();
    let response = router(app.clone())
        .oneshot(request(
            "PUT",
            "/api/v3/models/catalog",
            true,
            true,
            stale.clone(),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let response = router(app.clone())
        .oneshot(request("PUT", "/api/v3/models/catalog", true, true, stale))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CONFLICT);
    let new_agent = json!({"client_request_id":"catalog-agent","name":"Second Agent"});
    let response = router(app.clone())
        .oneshot(request(
            "POST",
            "/api/v3/models/agents",
            true,
            false,
            new_agent.clone(),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let mut created = Value::Null;
    for _ in 0..2 {
        let response = router(app.clone())
            .oneshot(request(
                "POST",
                "/api/v3/models/agents",
                true,
                true,
                new_agent.clone(),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body: Value = serde_json::from_slice(
            &axum::body::to_bytes(response.into_body(), 65536)
                .await
                .unwrap(),
        )
        .unwrap();
        if created.is_null() {
            created = body.clone();
            // Creating initial ownership must preserve the creator's authenticated session.
            let path = format!(
                "/api/v3/models/catalog?agent_id={}",
                body["id"].as_str().unwrap()
            );
            let response = router(app.clone())
                .oneshot(request("GET", &path, true, false, Value::Null))
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
        }
        assert_eq!(body, created);
    }
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM agents WHERE id=?")
        .bind(created["id"].as_str().unwrap())
        .fetch_one(
            &app.store
                .for_agent(created["id"].as_str().unwrap())
                .await
                .unwrap()
                .agent_pool,
        )
        .await
        .unwrap();
    assert_eq!(count, 1);
    let response = router(app.clone())
        .oneshot(request(
            "POST",
            "/api/v3/models/agents",
            true,
            true,
            json!({"client_request_id":"catalog-agent","name":"Different Agent"}),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CONFLICT);
    let mut profile = app.store.user_profile("admin").await.unwrap().unwrap();
    profile["is_admin"] = json!(false);
    sqlx::query("UPDATE user_profiles SET value=? WHERE user_id='admin'")
        .bind(app.store.seal_account(&profile).unwrap())
        .execute(&app.store.accounts_pool)
        .await
        .unwrap();
    let response = router(app.clone())
        .oneshot(request(
            "GET",
            "/api/v3/models/catalog",
            true,
            false,
            Value::Null,
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn deepseek_pins_transport_and_mixed_provider_backup() {
    let (_root, app) = fixture().await;
    let mut catalog = selection_fixture(&app).await;
    catalog.connections.get_mut("two").unwrap().transport = model_selection::Transport::DEEPSEEK;
    catalog.entries.get_mut("two").unwrap().upstream_model = "deepseek-chat".into();
    app.store
        .put_model_credential(
            "admin",
            "credential:two",
            &json!({"api_key":"test-key-no-network"}),
        )
        .await
        .unwrap();
    app.store
        .save_model_catalog(&catalog, catalog.revision)
        .await
        .unwrap();
    let Json(session) = create_session(
        State(app.clone()),
        Json(json!({"client_request_id":uuid(),"agent_id":"agent-a"})),
    )
    .await
    .unwrap();
    let (_, Json(accepted)) = send(
        State(app.clone()),
        Path(session["id"].as_str().unwrap().into()),
        Json(json!({"client_message_id":uuid(),"text":"hello"})),
    )
    .await
    .unwrap();
    let mut run = app.run(accepted["run_id"].as_str().unwrap()).await.unwrap();
    assert_eq!(run["provider_selection"]["provider"], "deepseek");
    let selection =
        provider::ProviderSelection::parse(&run["provider_selection"], "unused").unwrap();
    assert_eq!(
        app.tokens_for(&selection, &run).await.unwrap()["api_key"],
        "test-key-no-network"
    );
    let wrong = provider::ProviderSelection {
        provider: provider::ProviderId::OpenaiSubscription,
        model: "deepseek-chat".into(),
    };
    assert!(app.tokens_for(&wrong, &run).await.is_err());
    model_failure(
        &mut run,
        &provider::typed_failure(
            model_selection::FailureKind::ModelUnavailable,
            false,
            "unavailable",
        ),
    )
    .unwrap();
    assert_eq!(run["provider_selection"]["provider"], "openai_subscription");
    assert_eq!(run["provider_selection"]["model"], "model-one");
}

#[tokio::test]
async fn platform_adoption_pins_independent_credentials_and_denies_rotation() {
    use crate::account_catalog::{platform_id, Adoption, Origin, Source};
    use crate::platform_catalog::{Entry, Mutation};
    use std::collections::{BTreeMap, BTreeSet};
    let (_root, app) = fixture().await;
    let user = app
        .store
        .create_user_account(
            "platform_runner",
            concat!("fixture-only-", "pass", "word-hash"),
        )
        .await
        .unwrap();
    let user = user["user_id"].as_str().unwrap();
    app.store
        .update_account_access(user, 1, access::AccountStatus::Active, "free")
        .await
        .unwrap();
    app.store
        .assign_agent_membership(
            "admin",
            user,
            "shared_default",
            access::Relationship::Member,
            true,
            0,
        )
        .await
        .unwrap();
    let entry = Entry {
        id: "model".into(),
        display_name: "Platform".into(),
        upstream_model: "fixture".into(),
        transport: model_selection::Transport::DEEPSEEK,
        capabilities: BTreeSet::from(["text".into()]),
        bridge_client: None,
        bridge_route: None,
        compaction: Default::default(),
        effort: None,
        backups: Vec::new(),
        auto_resume_on_usage_reset: false,
        administrators_only: false,
    };
    app.store
        .mutate_platform_roster(
            0,
            Mutation::Draft {
                entries: BTreeMap::from([("model".into(), entry)]),
            },
            "admin",
        )
        .await
        .unwrap();
    app.store
        .platform_credential_set("model", 1, Some("platform-fixture-key"), "admin")
        .await
        .unwrap();
    app.store
        .mutate_platform_roster(2, Mutation::Publish { rollback: None }, "admin")
        .await
        .unwrap();
    let before = app.store.model_catalog_of("admin").await.unwrap();
    let adopted = app
        .store
        // Only the agent's owner adds models; the member then runs on them.
        .adopt_byo_source(
            "admin",
            "shared_default",
            &Adoption {
                client_request_id: "platform_once".into(),
                expected_roster_revision: before.agent_models["shared_default"].revision,
                source: Source {
                    origin: Origin::Platform,
                    entry_id: platform_id("model"),
                },
                alias: "My catalog alias".into(),
            },
        )
        .await
        .unwrap();
    let mut catalog = app.store.model_catalog_of("admin").await.unwrap();
    assert_eq!(
        catalog.agent_models["shared_default"].roles,
        before.agent_models["shared_default"].roles
    );
    assert!(app
        .store
        .account_model_preferences("admin")
        .await
        .unwrap()
        .selected_platform_ids
        .contains(&platform_id("model")));
    let id = adopted["entry_id"].as_str().unwrap();
    assert_ne!(
        id,
        before.agent_models["shared_default"].roles[&model_selection::ModelRole::Standard].entry_id
    );
    catalog
        .agent_models
        .get_mut("shared_default")
        .unwrap()
        .roles
        .insert(
            model_selection::ModelRole::Standard,
            model_selection::RoleAssignment::new(id),
        );
    app.store
        .save_model_catalog(&catalog, catalog.revision)
        .await
        .unwrap();
    let mut caller = app.clone();
    caller.store = app.store.for_user(user).await.unwrap();
    let mut plan = catalog
        .resolve_role("shared_default", model_selection::ModelRole::Standard)
        .unwrap();
    caller.pin_model_plan(&mut plan).await.unwrap();
    let run = json!({"agent_id":"shared_default","selection_plan":plan,"failover_state":model_selection::FailoverState::default()});
    let selection = provider::ProviderSelection {
        provider: provider::ProviderId::DEEPSEEK,
        model: "fixture".into(),
    };
    assert_eq!(
        caller.tokens_for(&selection, &run).await.unwrap()["api_key"],
        "platform-fixture-key"
    );
    assert!(!serde_json::to_string(&run)
        .unwrap()
        .contains("platform-fixture-key"));
    // Access lost after the run was admitted refuses the next credential read, then serves again.
    for (relationship, revision) in [
        (access::Relationship::Revoked, 1),
        (access::Relationship::Member, 2),
    ] {
        let revoked = relationship == access::Relationship::Revoked;
        app.store
            .assign_agent_membership(
                "admin",
                user,
                "shared_default",
                relationship,
                !revoked,
                revision,
            )
            .await
            .unwrap();
        assert_eq!(caller.tokens_for(&selection, &run).await.is_err(), revoked);
    }
    // A backup removed from the published catalog is dropped; a removed primary is named.
    let mut removed = plan.candidates[0].clone();
    let pin = removed.platform.as_mut().unwrap();
    pin.entry.id = "removed".into();
    pin.entry.display_name = "Removed model".into();
    let mut with_backup = catalog
        .resolve_role("shared_default", model_selection::ModelRole::Standard)
        .unwrap();
    with_backup.candidates.push(removed.clone());
    caller.pin_model_plan(&mut with_backup).await.unwrap();
    assert_eq!(with_backup.candidates.len(), 1);
    with_backup.candidates = vec![removed];
    let error = caller.pin_model_plan(&mut with_backup).await.unwrap_err();
    assert!(error.to_string().contains("\"Removed model\""));
    app.store
        .platform_credential_set("model", 3, None, "admin")
        .await
        .unwrap();
    assert!(caller.tokens_for(&selection, &run).await.is_err());
    assert!(!caller.run_model_authorized(&run).await);
}
#[tokio::test]
async fn transient_retries_back_off_and_honor_retry_after() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let id = queued(&app, &sid).await;
    let mut run = app.run(&id).await.unwrap();
    let wait = |run: &Value| run["provider_retry_at"].as_u64().unwrap() - crate::now();
    let error = provider::typed_failure(model_selection::FailureKind::Transient, false, "busy");
    model_failure(&mut run, &error).unwrap();
    assert!((1..=3).contains(&wait(&run)));
    model_failure(&mut run, &error).unwrap();
    assert!((7..=10).contains(&wait(&run)));
    let mut run = app.run(&id).await.unwrap();
    let asked = provider::typed_failure_after(
        model_selection::FailureKind::Transient,
        false,
        "busy",
        Some(30),
    );
    model_failure(&mut run, &asked).unwrap();
    assert!((29..=30).contains(&wait(&run)));
}

/// A bridge with no client online took nothing: the run resumes on the offline schedule
/// (30 s, 2 min, 5 min), then once generically, and stops as resumable instead of failing.
#[tokio::test]
async fn offline_provider_resumes_on_its_schedule_then_stops_resumable() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let id = queued(&app, &sid).await;
    let mut run = app.run(&id).await.unwrap();
    let error = webagent_models::transport::offline_failure("Bridge client offline");
    model_failure(&mut run, &error).unwrap();
    assert_eq!(run["status"], "queued");
    assert_eq!(run["offline_resumes"], 1);
    let wait = |run: &Value| run["provider_retry_at"].as_u64().unwrap() - crate::now();
    assert!((29..=37).contains(&wait(&run)));
    model_failure(&mut run, &error).unwrap();
    assert_eq!(run["offline_resumes"], 2);
    assert!((119..=150).contains(&wait(&run)));
    model_failure(&mut run, &error).unwrap();
    assert_eq!(run["offline_resumes"], 3);
    assert!((299..=375).contains(&wait(&run)));
    // The offline budget spent: one automatic resume after the configured wait.
    model_failure(&mut run, &error).unwrap();
    assert_eq!(run["auto_resumes"], 1);
    assert_eq!(run["status"], "queued");
    assert!((179..=180).contains(&wait(&run)));
    model_failure(&mut run, &error).unwrap();
    assert_eq!(run["status"], "stopped");
    assert_eq!(run["provider_recovery"]["safe_to_resume"], true);
    // The same failure kind from a provider that is running stays a plain failure.
    let mut run = app.run(&id).await.unwrap();
    let gone = provider::typed_failure(
        model_selection::FailureKind::ModelUnavailable,
        false,
        "model removed",
    );
    model_failure(&mut run, &gone).unwrap();
    assert_eq!(run["status"], "failed");
}

/// A session stays on the alias that answered; the next major reorder tries the first model.
#[tokio::test]
async fn backup_stick_starts_on_the_alias_and_a_reorder_returns_to_the_first_model() {
    use webagent_engine::runtime::failure::{apply_stick, first_model_again, stick_to_save};
    let (_root, app) = fixture().await;
    selection_fixture(&app).await;
    let Json(session) = create_session(
        State(app.clone()),
        Json(json!({"client_request_id":uuid(),"agent_id":"agent-a"})),
    )
    .await
    .unwrap();
    let (_, Json(accepted)) = send(
        State(app.clone()),
        Path(session["id"].as_str().unwrap().into()),
        Json(json!({"client_message_id":uuid(),"text":"hello","model_entry_id":"one"})),
    )
    .await
    .unwrap();
    let mut run = app.run(accepted["run_id"].as_str().unwrap()).await.unwrap();
    // Nothing to save or return from while the first model serves.
    assert!(stick_to_save(&mut run).is_none());
    assert!(!first_model_again(&mut run));
    assert!(!apply_stick(&mut run, &Value::Null));
    assert!(!apply_stick(&mut run, &json!({"from":"two","to":"one"})));
    assert!(apply_stick(&mut run, &json!({"from":"one","to":"two"})));
    assert_eq!(run["failover_state"]["candidate_index"], 1);
    assert_eq!(run["provider_selection"]["model"], "model-two");
    // The applied stick is already saved; a fresh switch is saved once.
    assert!(stick_to_save(&mut run).is_none());
    run["backup_stick"] = Value::Null;
    assert_eq!(
        stick_to_save(&mut run),
        Some(json!({"from":"one","to":"two"}))
    );
    assert!(stick_to_save(&mut run).is_none());
    assert!(first_model_again(&mut run));
    assert_eq!(run["failover_state"]["candidate_index"], 0);
    assert_eq!(run["provider_selection"]["model"], "model-one");
    // Once per run: a second reorder leaves a run that fell back again on its alias.
    run["failover_state"]["candidate_index"] = json!(1);
    assert!(!first_model_again(&mut run));
    let rows = run["_activity_items"].as_array().unwrap();
    assert_eq!(rows[0]["item"]["reason"], "backup_in_use");
    assert_eq!(rows[1]["item"]["reason"], "first_model_again");
}

#[tokio::test]
async fn provider_recovery_exhaustion_persists_and_explicit_resume_is_idempotent() {
    let (root, app) = fixture().await;
    let sid = conversation(&app).await;
    let id = queued(&app, &sid).await;
    let mut run = app.run(&id).await.unwrap();
    let error = provider::typed_failure(
        model_selection::FailureKind::Transient,
        false,
        "Provider connection failed",
    );
    model_failure(&mut run, &error).unwrap();
    assert_eq!(run["status"], "queued");
    assert_eq!(run["failover_state"]["retries"], 1);
    app.save(&mut run).await.unwrap();
    assert!(!app
        .store
        .claim_run(&mut run, "other-loop", "too-early")
        .await
        .unwrap());
    // A second same-model retry follows the first, after a longer backoff.
    model_failure(&mut run, &error).unwrap();
    assert_eq!(run["status"], "queued");
    assert_eq!(run["failover_state"]["retries"], 2);
    // Retries spent: one automatic resume after the configured wait, with a fresh budget.
    model_failure(&mut run, &error).unwrap();
    assert_eq!(run["status"], "queued");
    assert_eq!(run["auto_resumes"], 1);
    assert_eq!(run["failover_state"]["retries"], 0);
    assert_eq!(run["attempt"], 0);
    assert!(run["provider_recovery"].is_null());
    let row = &run["_activity_items"].as_array().unwrap().last().unwrap()["item"];
    assert_eq!(
        (row["type"].as_str(), row["auto_resume"].as_bool()),
        (Some("retry_scheduled"), Some(true))
    );
    let settings = webagent_models::backup_policy::BackupPolicy::default();
    assert!(
        run["provider_retry_at"].as_u64().unwrap() + 1
            >= crate::now() + settings.auto_resume_after_seconds
    );
    for _ in 0..settings.same_model_retries {
        model_failure(&mut run, &error).unwrap();
        assert_eq!(run["status"], "queued");
    }
    model_failure(&mut run, &error).unwrap();
    assert_eq!(run["status"], "stopped");
    assert_eq!(run["provider_recovery"]["safe_to_resume"], true);
    assert_eq!(
        run["error"],
        webagent_engine::runtime::failure::MODEL_UNREACHABLE
    );
    // Each scheduled retry, plus the operator's "model unreachable" row.
    assert_eq!(run["retry_rows"], 2 * settings.same_model_retries + 2);
    app.save(&mut run).await.unwrap();
    let mut reopened = app.clone();
    reopened.store = Store::open(root.path()).await.unwrap();
    let restored = reopened.run(&id).await.unwrap();
    assert_eq!(restored["provider_recovery"], run["provider_recovery"]);
    recover(&reopened, true).await.unwrap();
    assert_eq!(reopened.run(&id).await.unwrap()["status"], "stopped");
    let body = json!({"client_request_id":"provider-resume"});
    let _ = command(
        State(reopened.clone()),
        Path((id.clone(), "resume".into())),
        Json(body.clone()),
    )
    .await
    .unwrap();
    let mut resumed = reopened.run(&id).await.unwrap();
    assert_eq!(resumed["failover_state"]["retries"], 0);
    assert_eq!(resumed["attempt"], 0);
    assert_eq!(resumed["selection_plan"], run["selection_plan"]);
    model_failure(&mut resumed, &error).unwrap();
    reopened.save(&mut resumed).await.unwrap();
    let _ = command(
        State(reopened.clone()),
        Path((id.clone(), "resume".into())),
        Json(body),
    )
    .await
    .unwrap();
    assert_eq!(
        reopened.run(&id).await.unwrap()["failover_state"]["retries"],
        1
    );
    let _ = control(
        State(reopened.clone()),
        Json(json!({"client_request_id":uuid(),"shutoff":true})),
    )
    .await
    .unwrap();
    assert!(command(
        State(reopened.clone()),
        Path((id, "resume".into())),
        Json(json!({"client_request_id":uuid()}))
    )
    .await
    .is_err());
}

#[tokio::test]
async fn provider_recovery_never_marks_partial_or_uncertain_or_contract_failures_safe() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let id = queued(&app, &sid).await;
    let baseline = app.run(&id).await.unwrap();
    for kind in [
        model_selection::FailureKind::MalformedRequest,
        model_selection::FailureKind::Cancelled,
        model_selection::FailureKind::PolicyRejected,
        model_selection::FailureKind::Protocol,
    ] {
        let mut run = baseline.clone();
        model_failure(
            &mut run,
            &provider::typed_failure(kind, false, "fixture failure"),
        )
        .unwrap();
        assert_eq!(run["status"], "failed");
        assert!(run["provider_recovery"].is_null());
    }
    for (started, uncertain) in [(true, false), (false, true)] {
        let mut run = baseline.clone();
        run["uncertain"] = json!(uncertain);
        model_failure(
            &mut run,
            &provider::typed_failure(
                model_selection::FailureKind::Transient,
                started,
                "fixture failure",
            ),
        )
        .unwrap();
        assert_eq!(run["status"], "failed");
        assert!(run["provider_recovery"].is_null());
    }
}

#[tokio::test]
async fn provider_recovery_retries_stream_failure_and_publishes_one_final_reply() {
    use axum::{routing::post, Router};
    use std::sync::atomic::AtomicUsize;
    let (_root, mut app) = fixture().await;
    let count = Arc::new(AtomicUsize::new(0));
    let seen = count.clone();
    let mock = Router::new().route("/responses", post(move || {
        let seen = seen.clone();
        async move {
            let event = if seen.fetch_add(1, Ordering::SeqCst) == 0 {
                json!({"type":"response.failed","response":{"status":"failed","error":{"code":"upstream_connection_failed","message":"private provider details"}}})
            } else {
                json!({"type":"response.completed","response":{"status":"completed","output":[{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Recovered reply"}]}]}})
            };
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
    running(&app, &id, "first-attempt").await;
    execute_run(
        app.clone(),
        id.clone(),
        "first-attempt".into(),
        CancellationToken::new(),
    )
    .await
    .unwrap();
    let retry = app.run(&id).await.unwrap();
    assert_eq!(retry["status"], "queued");
    assert_eq!(retry["failover_state"]["retries"], 1);
    assert!(!retry["error"]
        .as_str()
        .unwrap()
        .contains("private provider details"));
    // execute_run's existing bounded delay has elapsed; the durable claim still
    // enforces cooldown independently of that process-local sleep.
    running(&app, &id, "second-attempt").await;
    execute_run(
        app.clone(),
        id.clone(),
        "second-attempt".into(),
        CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(app.run(&id).await.unwrap()["status"], "completed");
    assert_eq!(count.load(Ordering::SeqCst), 2);
    let (chat, _) = app.store.chat_snapshot(&sid).await.unwrap();
    assert_eq!(
        chat.iter().filter(|row| row["role"] == "assistant").count(),
        1
    );
    server.abort();
}

/// LOOP-CPU step counters at their sites: a one-call run moves the step-preparation and the
/// dispatch counters. Process-wide counters, so other tests running at the same time may move
/// them too: this checks "moved", the counters' own unit test checks "exactly once".
#[tokio::test]
async fn a_one_call_run_counts_its_preparation_and_its_dispatch() {
    use axum::{routing::post, Router};
    use webagent_engine::runtime::step_counters::{count, Event};
    let (_root, mut app) = fixture().await;
    let mock = Router::new().route("/responses", post(|| async {
        let event = json!({"type":"response.completed","response":{"status":"completed","output":[{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Counted reply"}]}]}});
        ([("content-type","text/event-stream")], format!("data: {event}\n\n"))
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, mock).await.unwrap();
    });
    app.provider = provider::Provider::for_test(format!("http://{address}/responses"));
    let sid = conversation(&app).await;
    let id = queued(&app, &sid).await;
    running(&app, &id, "counted").await;
    let (prepared, dispatched) = (count(Event::Preparation), count(Event::Dispatch));
    execute_run(
        app.clone(),
        id.clone(),
        "counted".into(),
        CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(app.run(&id).await.unwrap()["status"], "completed");
    assert!(count(Event::Preparation) > prepared);
    assert!(count(Event::Dispatch) > dispatched);
    server.abort();
}

#[tokio::test]
async fn my_models_are_managed_by_their_owner_only_without_an_agent() {
    use std::collections::BTreeSet;
    use webagent_models::api::selection::{
        connection_key, connection_key_delete, own_models, save_own_models, ApiKey, OwnModels,
    };
    let (_root, app) = fixture().await;
    selection_fixture(&app).await;
    let runtime = app.models_runtime();
    let admin = json!({"_user_id":"admin"});
    let outsider = app
        .store
        .create_user_account(
            "models_outsider",
            concat!("fixture-only-", "pass", "word-hash"),
        )
        .await
        .unwrap()["user_id"]
        .as_str()
        .unwrap()
        .to_owned();
    app.store
        .update_account_access(&outsider, 1, crate::access::AccountStatus::Active, "free")
        .await
        .unwrap();
    let other = json!({"_user_id":outsider});
    let read = |identity: Value| {
        let runtime = app.models_runtime();
        async move { own_models(&runtime, identity).await.unwrap().0 }
    };
    let as_input = |view: &Value| -> OwnModels {
        serde_json::from_value(json!({
        "revision":view["revision"],"connections":view["connections"],"entries":view["entries"]}))
        .unwrap()
    };
    let none = BTreeSet::new();
    // The owner reads their rows without any secret; the stored sign-ins are named.
    let mine = read(admin.clone()).await;
    assert!(mine["entries"]["one"].is_object() && mine["connections"]["two"].is_object());
    let stored = |view: &Value, id: &str| {
        view["stored_credentials"]
            .as_array()
            .unwrap()
            .contains(&json!(id))
    };
    assert!(stored(&mine, "one") && stored(&mine, "two"));
    assert!(!mine.to_string().contains("credential:"));
    // A second account sees none of them and can change neither rows nor keys.
    let theirs = read(other.clone()).await;
    assert_eq!(theirs["entries"], json!({}));
    let mut forged = as_input(&mine);
    forged.revision = theirs["revision"].as_u64().unwrap();
    let refused = save_own_models(&runtime, other.clone(), forged, &none).await;
    assert_eq!(
        refused.map_err(crate::ApiError::from).unwrap_err().0,
        StatusCode::FORBIDDEN
    );
    let key = ApiKey {
        api_key: concat!("fixture-", "key-value").into(),
        custom: None,
    };
    assert!(connection_key(&runtime, other.clone(), "one".into(), key)
        .await
        .is_err());
    assert!(connection_key_delete(&runtime, other.clone(), "one".into())
        .await
        .is_err());
    assert_eq!(read(admin.clone()).await, mine);
    // A stale revision is refused.
    let mut stale = as_input(&mine);
    stale.revision -= 1;
    let refused = save_own_models(&runtime, admin.clone(), stale, &none).await;
    assert_eq!(
        refused.map_err(crate::ApiError::from).unwrap_err().0,
        StatusCode::CONFLICT
    );
    // A bridge model may name only the owner's own paired clients, on a valid route.
    let owned = BTreeSet::from(["my-client".to_owned()]);
    let mut bridged = as_input(&mine);
    let entry = bridged.entries.get_mut("two").unwrap();
    entry.bridge_clients = vec!["their-client".into()];
    entry.bridge_route = Some("route-a".into());
    let refused = save_own_models(&runtime, admin.clone(), bridged, &owned).await;
    assert_eq!(
        refused.map_err(crate::ApiError::from).unwrap_err().0,
        StatusCode::FORBIDDEN
    );
    let mut bridged = as_input(&mine);
    let entry = bridged.entries.get_mut("two").unwrap();
    entry.bridge_clients = vec!["my-client".into()];
    entry.bridge_route = Some("bad route!".into());
    assert!(save_own_models(&runtime, admin.clone(), bridged, &owned)
        .await
        .is_err());
    let mut bridged = as_input(&mine);
    let entry = bridged.entries.get_mut("two").unwrap();
    entry.bridge_clients = vec!["my-client".into()];
    entry.bridge_route = Some("route-a".into());
    let saved = save_own_models(&runtime, admin.clone(), bridged, &owned)
        .await
        .unwrap()
        .0;
    assert_eq!(saved["entries"]["two"]["bridge_route"], "route-a");
    // The owner's key write and removal work with no agent named.
    let key = ApiKey {
        api_key: concat!("fixture-", "key-value").into(),
        custom: None,
    };
    assert!(connection_key(&runtime, admin.clone(), "one".into(), key)
        .await
        .is_err()); // subscription
    let _ = connection_key_delete(&runtime, admin.clone(), "one".into())
        .await
        .unwrap();
    let mine = read(admin.clone()).await;
    assert!(!stored(&mine, "one") && stored(&mine, "two"));
    // Leaving an entry out deletes it and takes it off every roster of the owner's agents.
    let mut removal = as_input(&mine);
    removal.entries.remove("one");
    let saved = save_own_models(&runtime, admin.clone(), removal, &none)
        .await
        .unwrap()
        .0;
    assert!(saved["entries"].get("one").is_none());
    let catalog = app.store.model_catalog_of("admin").await.unwrap();
    for roster in catalog.agent_models.values() {
        assert!(!roster.entry_ids.contains(&"one".to_owned()));
        assert!(roster.roles.values().all(|r| r.entry_id != "one"));
    }
}

#[tokio::test]
// #435: an ordinary owner adding a model to its own agent's roster without its connection's
// grant is told which check failed, both by the draft check and by the catalog write; once
// granted, the write goes through.
async fn an_ordinary_owner_learns_which_grant_a_new_roster_model_lacks() {
    use crate::agent_storage::AgentStorageStoreExt;
    use model_selection::*;
    use std::collections::{BTreeMap, BTreeSet};
    use webagent_accounts_host::AccountsStore;
    let (_root, app) = fixture().await;
    let owner = app
        .store
        .create_user_account("grant_owner", concat!("fixture-only-", "pass", "word-hash"))
        .await
        .unwrap()["user_id"]
        .as_str()
        .unwrap()
        .to_owned();
    app.store
        .update_account_access(&owner, 1, crate::access::AccountStatus::Active, "free")
        .await
        .unwrap();
    let agent_pool = crate::agent_storage::open_agent_pool(&app.store.root, "agent-m")
        .await
        .unwrap();
    let metadata = json!({"owner_id":owner,"ability_modes":{},"skill_modes":{},
        "tool_modes":{},"ability_revision":0});
    sqlx::query("INSERT INTO agents(id,name,description,provider,model,status,metadata,revision,created_at,updated_at) VALUES('agent-m','Agent M','','openai_subscription','fixture','active',?,1,0,0)")
        .bind(app.store.seal(&metadata).unwrap())
        .execute(&agent_pool)
        .await
        .unwrap();
    agent_pool.close().await;
    app.store.register_agent("agent-m", &owner).await.unwrap();
    app.store
        .set_agent_membership(&owner, "agent-m", crate::access::Relationship::Owner, 0)
        .await
        .unwrap();
    app.store
        .put_model_credential(
            &owner,
            "credential:m",
            &json!({"access_token":"token-m","expires_at":now()+3600}),
        )
        .await
        .unwrap();
    let mut catalog = app.store.model_catalog_of(&owner).await.unwrap();
    catalog.connections.insert(
        "m".into(),
        Connection {
            id: "m".into(),
            owner_id: owner.clone(),
            transport: Transport::OpenaiSubscription,
            credential_ref: "credential:m".into(),
            allowed_agents: BTreeSet::new(),
            revision: 1,
            revoked: false,
        },
    );
    catalog.entries.insert(
        "m".into(),
        ModelEntry {
            id: "m".into(),
            owner_id: owner.clone(),
            connection_id: "m".into(),
            upstream_model: "model-m".into(),
            display_name: "model-m".into(),
            capabilities: BTreeSet::from(["text".into()]),
            allowed_agents: BTreeSet::from(["agent-m".into()]),
            bridge_clients: Vec::new(),
            bridge_route: None,
            auto_resume_on_usage_reset: false,
            revision: 1,
        },
    );
    let roster = AgentModels {
        retired_limits: Default::default(),
        efforts: BTreeMap::new(),
        agent_id: "agent-m".into(),
        owner_id: owner.clone(),
        entry_ids: vec!["m".into()],
        revision: 1,
        roles: BTreeMap::from([(ModelRole::Standard, RoleAssignment::new("m"))]),
        mode_models: Default::default(),
        compaction: BTreeMap::new(),
        aliases: BTreeMap::new(),
    };
    // The draft check names the missing grant before any write.
    let problems = webagent_models::model_draft::grant_problems(&catalog, "agent-m", &roster);
    assert_eq!(problems.len(), 1);
    assert_eq!(problems[0].entry_id.as_deref(), Some("m"));
    assert!(problems[0].message.contains("connection is not granted"));
    assert!(!problems[0].message.contains(&owner));
    catalog.agent_models.insert("agent-m".into(), roster);
    let refused = app
        .store
        .save_model_catalog(&catalog, catalog.revision)
        .await
        .unwrap_err();
    let reason = webagent_models::model_selection::refusal_reason(&refused).unwrap();
    assert!(
        reason.ends_with("the model's connection is not granted to the agent"),
        "{reason}"
    );
    catalog
        .connections
        .get_mut("m")
        .unwrap()
        .allowed_agents
        .insert("agent-m".into());
    let saved = app
        .store
        .save_model_catalog(&catalog, catalog.revision)
        .await
        .unwrap();
    assert!(webagent_models::model_draft::grant_problems(
        &saved,
        "agent-m",
        &saved.agent_models["agent-m"]
    )
    .is_empty());
    // #435 audit: the model stays on the roster after its connection is revoked (the write
    // allows that), but appointing it to another role is a new use, refused by name.
    let mut catalog = saved;
    catalog.connections.get_mut("m").unwrap().revoked = true;
    let catalog = app
        .store
        .save_model_catalog(&catalog, catalog.revision)
        .await
        .unwrap();
    let mut appointed = catalog.clone();
    appointed
        .agent_models
        .get_mut("agent-m")
        .unwrap()
        .roles
        .insert(ModelRole::SystemDefault, RoleAssignment::new("m"));
    let problems = webagent_models::model_draft::grant_problems(
        &catalog,
        "agent-m",
        &appointed.agent_models["agent-m"],
    );
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].message.contains("revoked"));
    let refused = app
        .store
        .save_model_catalog(&appointed, appointed.revision)
        .await
        .unwrap_err();
    let reason = webagent_models::model_selection::refusal_reason(&refused).unwrap();
    assert_eq!(
        reason,
        "Role appointment is not authorized: the model's connection is revoked"
    );
}

#[tokio::test]
async fn model_health_notices_follow_outage_recovery_close_and_check_now() {
    use webagent_models::health::{own_target, HealthReason};
    use webagent_notifications_host_storage::UserNotices;
    let (_root, app) = fixture().await;
    let mut account = |name: &str, operator: bool| {
        let name = name.to_owned();
        let operator = operator;
        let app = app.clone();
        async move {
            let user = app
                .store
                .create_user_account(&name, concat!("fixture-only-", "pass", "word-hash"))
                .await
                .unwrap()["user_id"]
                .as_str()
                .unwrap()
                .to_owned();
            app.store
                .update_account_access(&user, 1, crate::access::AccountStatus::Active, "free")
                .await
                .unwrap();
            app.store
                .assign_agent_membership(
                    "admin",
                    &user,
                    "shared_default",
                    crate::access::Relationship::Member,
                    operator,
                    0,
                )
                .await
                .unwrap();
            user
        }
    };
    let operator = account("model_operator", true).await;
    let member = account("model_member", false).await;
    // One on push device for the administrator, so the outage queues one push job.
    sqlx::query(
        "INSERT INTO push_device(id,user_id,service,address_digest,sealed,key_id,proof,status,\
         generation,auth_key,auth_expires,created_at,opened_at) \
         VALUES('admin-device','admin','webpush','digest-admin-device',x'00','k','p','on','g',\
         'auth:admin-device',5000,100,100)",
    )
    .execute(&app.store.app_pool)
    .await
    .unwrap();
    let model = app.store.agent_model().await.unwrap()["model"]
        .as_str()
        .unwrap()
        .to_owned();
    let target = own_target("default-subscription", &model);
    let repo = app.store.models_repository();
    let failed = repo
        .record_model_failure(&target, HealthReason::QuotaExhausted, 1_000)
        .await
        .unwrap();
    app.store.sync_model_notices(1_000).await.unwrap();
    // The connection owner (also agent owner) and active operator get one entry; a plain
    // member does not.
    let admin = app
        .store
        .for_user("admin")
        .await
        .unwrap()
        .notices()
        .await
        .unwrap();
    let admin_notices = admin["notices"].as_array().unwrap();
    assert_eq!(admin_notices.len(), 1, "{admin}");
    assert_eq!(admin_notices[0]["kind"], "model_inactive");
    assert_eq!(admin_notices[0]["severity"], "warning");
    assert_eq!(admin_notices[0]["action"], "check_model");
    let affected = admin_notices[0]["agents"].as_array().unwrap();
    assert!(
        affected.iter().any(|agent| agent["id"] == "shared_default"),
        "{admin}"
    );
    assert_eq!(admin["unread"], 1);
    let id = admin_notices[0]["id"].as_i64().unwrap();
    let text = admin_notices[0]["message"].as_str().unwrap();
    assert!(text.contains("Default subscription"), "{text}");
    assert!(text.contains("usage limit reached"), "{text}");
    let operator_notices = app
        .store
        .for_user(&operator)
        .await
        .unwrap()
        .notices()
        .await
        .unwrap();
    let operator_list = operator_notices["notices"].as_array().unwrap();
    assert_eq!(operator_list.len(), 1, "{operator_notices}");
    assert_eq!(operator_list[0]["kind"], "model_inactive");
    assert_eq!(operator_list[0]["action"], "check_model");
    let member_notices = app
        .store
        .for_user(&member)
        .await
        .unwrap()
        .notices()
        .await
        .unwrap();
    assert!(member_notices["notices"].as_array().unwrap().is_empty());
    // A second failure while the model is still inactive keeps the same outage: one notice
    // entry and no new push job.
    let push_jobs: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM push_job WHERE kind='push.model' AND target=?")
            .bind(&target)
            .fetch_one(&app.store.app_pool)
            .await
            .unwrap();
    assert_eq!(push_jobs, 1);
    let repeated = repo
        .record_model_failure(&target, HealthReason::QuotaExhausted, 1_500)
        .await
        .unwrap();
    assert_eq!(repeated.outage_since, 1_000);
    assert_eq!(repeated.since, 1_500);
    app.store.sync_model_notices(1_600).await.unwrap();
    let still = app
        .store
        .for_user("admin")
        .await
        .unwrap()
        .notices()
        .await
        .unwrap();
    assert_eq!(still["notices"].as_array().unwrap().len(), 1);
    assert_eq!(still["notices"][0]["id"], id);
    assert_eq!(still["notices"][0]["kind"], "model_inactive");
    let push_jobs: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM push_job WHERE kind='push.model' AND target=?")
            .bind(&target)
            .fetch_one(&app.store.app_pool)
            .await
            .unwrap();
    assert_eq!(push_jobs, 1);
    // Check now asks for one probe, for anyone who received the entry.
    let cookie = ability_auth(&app).await;
    let (status, reply) = ability_request(
        &app,
        axum::http::Method::POST,
        "/api/v3/notices/check",
        Some(json!({"id": id})),
        Some(&cookie),
        Some("ability-fixture"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    assert!(repo
        .due_probe_requests(crate::now())
        .await
        .unwrap()
        .contains(&target));
    // Recovery updates the same entry and marks it read.
    assert!(repo
        .apply_probe_result(&target, repeated.version, true, false, 2_000)
        .await
        .unwrap());
    app.store.sync_model_notices(2_000).await.unwrap();
    let recovered = app
        .store
        .for_user("admin")
        .await
        .unwrap()
        .notices()
        .await
        .unwrap();
    let list = recovered["notices"].as_array().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["id"], id);
    assert_eq!(list[0]["kind"], "model_recovered");
    assert_eq!(list[0]["message"], "Default subscription is working again.");
    assert!(list[0].get("action").is_none());
    assert!(list[0]["read_at"].is_i64());
    assert_eq!(recovered["unread"], 0);
    let operator_recovered = app
        .store
        .for_user(&operator)
        .await
        .unwrap()
        .notices()
        .await
        .unwrap();
    assert_eq!(operator_recovered["notices"][0]["kind"], "model_recovered");
    assert_eq!(operator_recovered["unread"], 0);
    // Check now is refused once the model recovered.
    let (status, _) = ability_request(
        &app,
        axum::http::Method::POST,
        "/api/v3/notices/check",
        Some(json!({"id": id})),
        Some(&cookie),
        Some("ability-fixture"),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    // A second outage adds a second entry; revoking the connection closes it with the reason.
    repo.record_model_failure(&target, HealthReason::InvalidCredentials, 3_000)
        .await
        .unwrap();
    app.store.sync_model_notices(3_000).await.unwrap();
    let again = app
        .store
        .for_user("admin")
        .await
        .unwrap()
        .notices()
        .await
        .unwrap();
    assert_eq!(again["notices"].as_array().unwrap().len(), 2);
    assert_eq!(again["unread"], 1);
    let mut catalog = app.store.model_catalog_of("admin").await.unwrap();
    catalog
        .connections
        .get_mut("default-subscription")
        .unwrap()
        .revoked = true;
    app.store
        .save_model_catalog(&catalog, catalog.revision)
        .await
        .unwrap();
    app.store.sync_model_notices(4_000).await.unwrap();
    let closed = app
        .store
        .for_user("admin")
        .await
        .unwrap()
        .notices()
        .await
        .unwrap();
    let latest = &closed["notices"].as_array().unwrap()[0];
    assert_eq!(latest["kind"], "model_closed");
    assert!(
        latest["message"].as_str().unwrap().contains("revoked"),
        "{latest}"
    );
    assert!(latest.get("action").is_none());
    assert_eq!(closed["unread"], 0);
}

#[tokio::test]
async fn stopped_agent_of_another_owner_does_not_keep_an_unused_model_open() {
    use webagent_models::health::{own_target, HealthReason};
    use webagent_notifications_host_storage::UserNotices;
    let (_root, app) = fixture().await;
    let other = app
        .store
        .create_user_account(
            "model_other_owner",
            concat!("fixture-only-", "pass", "word-hash"),
        )
        .await
        .unwrap()["user_id"]
        .as_str()
        .unwrap()
        .to_owned();
    app.store
        .update_account_access(&other, 1, crate::access::AccountStatus::Active, "free")
        .await
        .unwrap();
    sqlx::query("INSERT INTO agent_directory(id,owner_id) VALUES('other_stopped_agent',?)")
        .bind(&other)
        .execute(&app.store.app_pool)
        .await
        .unwrap();
    app.store
        .stop_agent("other_stopped_agent", "fixture")
        .await
        .unwrap();
    let model = app.store.agent_model().await.unwrap()["model"]
        .as_str()
        .unwrap()
        .to_owned();
    let target = own_target("default-subscription", &model);
    let repo = app.store.models_repository();
    repo.record_model_failure(&target, HealthReason::QuotaExhausted, 1_000)
        .await
        .unwrap();
    app.store.sync_model_notices(1_000).await.unwrap();
    let active = app
        .store
        .for_user("admin")
        .await
        .unwrap()
        .notices()
        .await
        .unwrap();
    assert_eq!(active["notices"][0]["kind"], "model_inactive");
    assert_eq!(active["notices"][0]["action"], "check_model");
    // Remove the model from its only roster while its connection and entry stay.
    let mut catalog = app.store.model_catalog_of("admin").await.unwrap();
    let roster = catalog.agent_models.get_mut("shared_default").unwrap();
    roster.entry_ids.retain(|id| id != "default-subscription");
    roster
        .roles
        .remove(&crate::model_selection::ModelRole::Standard);
    roster
        .roles
        .remove(&crate::model_selection::ModelRole::Compaction);
    roster.prune_references();
    app.store
        .save_model_catalog(&catalog, catalog.revision)
        .await
        .unwrap();
    app.store.sync_model_notices(2_000).await.unwrap();
    let closed = app
        .store
        .for_user("admin")
        .await
        .unwrap()
        .notices()
        .await
        .unwrap();
    let list = closed["notices"].as_array().unwrap();
    assert_eq!(list.len(), 1, "{closed}");
    assert_eq!(list[0]["kind"], "model_closed");
    assert!(
        list[0]["message"]
            .as_str()
            .unwrap()
            .contains("no longer used"),
        "{closed}"
    );
    assert!(list[0].get("action").is_none());
    assert!(app
        .store
        .model_catalog_of("admin")
        .await
        .unwrap()
        .connections
        .contains_key("default-subscription"));
}

#[tokio::test]
async fn health_view_uses_the_picker_ladder_and_health_controls_check_owner() {
    use webagent_models::api::health::{check, clear, Request};
    use webagent_models::health::{own_target, HealthReason};
    let (_root, app) = fixture().await;
    let mut catalog = selection_fixture(&app).await;
    // A third roster entry that no picker ladder reaches: Standard is "two", whose only
    // backup is the alias "one".
    let mut connection = catalog.connections["one"].clone();
    connection.id = "three".into();
    connection.credential_ref = "credential:three".into();
    catalog.connections.insert("three".into(), connection);
    let mut entry = catalog.entries["one"].clone();
    entry.id = "three".into();
    entry.connection_id = "three".into();
    entry.upstream_model = "model-three".into();
    entry.display_name = "model-three".into();
    catalog.entries.insert("three".into(), entry);
    catalog
        .agent_models
        .get_mut("agent-a")
        .unwrap()
        .entry_ids
        .push("three".into());
    let repo = app.store.models_repository();
    let two = own_target("two", "model-two");
    let one = own_target("one", "model-one");
    repo.record_model_failure(&two, HealthReason::QuotaExhausted, 1_000)
        .await
        .unwrap();
    // The alias backup is in use, not the unreachable roster entry "three".
    let view = repo
        .health_view(
            &catalog,
            Some("agent-a"),
            "admin",
            false,
            &std::collections::BTreeSet::new(),
        )
        .await
        .unwrap();
    assert_eq!(view["two"]["active"], false);
    assert_eq!(view["two"]["reason"], "quota_exhausted");
    assert_eq!(view["two"]["backup_in_use"], "model-one");
    assert!(view["two"]["can_clear"].as_bool().unwrap());
    // With every ladder candidate inactive, no backup is named while "three" is active.
    repo.record_model_failure(&one, HealthReason::InvalidCredentials, 1_000)
        .await
        .unwrap();
    let view = repo
        .health_view(
            &catalog,
            Some("agent-a"),
            "admin",
            false,
            &std::collections::BTreeSet::new(),
        )
        .await
        .unwrap();
    assert!(view["three"]["active"].as_bool().unwrap());
    assert!(view["two"]["backup_in_use"].is_null());
    // A reader who is not the connection owner cannot Clear; anyone who can read may Check now.
    let member = app
        .store
        .create_user_account(
            "health_reader",
            concat!("fixture-only-", "pass", "word-hash"),
        )
        .await
        .unwrap()["user_id"]
        .as_str()
        .unwrap()
        .to_owned();
    app.store
        .update_account_access(&member, 1, crate::access::AccountStatus::Active, "free")
        .await
        .unwrap();
    app.store
        .assign_agent_membership(
            "admin",
            &member,
            "agent-a",
            crate::access::Relationship::Member,
            false,
            0,
        )
        .await
        .unwrap();
    let as_member = repo
        .health_view(
            &catalog,
            Some("agent-a"),
            &member,
            false,
            &std::collections::BTreeSet::new(),
        )
        .await
        .unwrap();
    assert!(!as_member["two"]["can_clear"].as_bool().unwrap());
    let runtime = app.models_runtime();
    let request = || Request {
        entry_id: "two".into(),
        agent_id: Some("agent-a".into()),
        catalog: false,
    };
    check(&runtime, json!({"_user_id": &member}), request())
        .await
        .unwrap();
    assert!(repo
        .due_probe_requests(crate::now())
        .await
        .unwrap()
        .contains(&two));
    let refused = clear(&runtime, json!({"_user_id": &member}), request())
        .await
        .map_err(crate::ApiError::from)
        .unwrap_err();
    assert_eq!(refused.0, StatusCode::FORBIDDEN);
    clear(&runtime, json!({"_user_id": "admin"}), request())
        .await
        .unwrap();
    assert!(repo.model_health(&two).await.unwrap().is_none());
    assert!(repo
        .due_probe_requests(crate::now())
        .await
        .unwrap()
        .contains(&two));
}

#[tokio::test]
async fn health_view_skips_a_refused_catalog_backup_for_an_own_backup() {
    use webagent_models::health::{own_target, HealthReason};
    use webagent_models::model_selection::Transport;
    let (_root, app) = fixture().await;
    let mut catalog = selection_fixture(&app).await;
    // A catalog model "platform:p" is Standard's first backup after the own model "two";
    // the second backup is the own model "one".
    let mut connection = catalog.connections["one"].clone();
    connection.id = "platform:p".into();
    connection.credential_ref = "credential:platform-p".into();
    connection.transport = Transport::DEEPSEEK;
    catalog.connections.insert("platform:p".into(), connection);
    let mut entry = catalog.entries["one"].clone();
    entry.id = "platform:p".into();
    entry.connection_id = "platform:p".into();
    entry.upstream_model = "deepseek-chat".into();
    entry.display_name = "Catalog P".into();
    catalog.entries.insert("platform:p".into(), entry);
    catalog.platform_sources.insert(
        "platform:p".into(),
        crate::account_catalog::PlatformPin {
            publication_revision: 1,
            entry: crate::platform_catalog::Entry {
                id: "p".into(),
                display_name: "Catalog P".into(),
                upstream_model: "deepseek-chat".into(),
                transport: Transport::DEEPSEEK,
                capabilities: std::collections::BTreeSet::from(["text".into()]),
                bridge_client: None,
                bridge_route: None,
                compaction: Default::default(),
                effort: None,
                backups: Vec::new(),
                auto_resume_on_usage_reset: false,
                administrators_only: false,
            },
            credential_generation: "g".into(),
        },
    );
    let roster = catalog.agent_models.get_mut("agent-a").unwrap();
    roster.entry_ids.push("platform:p".into());
    roster
        .aliases
        .insert("two".into(), vec!["platform:p".into(), "one".into()]);
    let repo = app.store.models_repository();
    let two = own_target("two", "model-two");
    repo.record_model_failure(&two, HealthReason::QuotaExhausted, 1_000)
        .await
        .unwrap();
    let active = repo
        .health_view(
            &catalog,
            Some("agent-a"),
            "admin",
            false,
            &std::collections::BTreeSet::new(),
        )
        .await
        .unwrap();
    assert_eq!(active["two"]["backup_in_use"], "Catalog P");
    // When the owner's switch refuses the catalog model, the ladder skips it and names "one".
    let refused = std::collections::BTreeSet::from(["platform:p".to_owned()]);
    let view = repo
        .health_view(&catalog, Some("agent-a"), "admin", false, &refused)
        .await
        .unwrap();
    assert_eq!(view["two"]["active"], false);
    assert_eq!(view["two"]["backup_in_use"], "model-one");
}
