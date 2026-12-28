//! Deterministic model fixtures exercise admission independently of LLM judgment quality.
use super::*;
use crate::model_selection::ModelSelectionStoreExt;
use crate::store::participation::ParticipationStoreExt;
use crate::store::session::ChatSessionStoreExt;
use crate::store::StoreRootExt;
use axum::{routing::post, Json, Router};
use webagent_access_host_storage::AccessRepositoryStore;
use webagent_chat_host_storage::SharedChatStore;
async fn settings(app: &App, enabled: bool) {
    staff_settings(app, enabled, true).await;
}
pub(crate) async fn staff_settings(app: &App, enabled: bool, review_staff: bool) {
    let store = app.store.for_agent("shared_default").await.unwrap();
    let raw: Vec<u8> = sqlx::query_scalar("SELECT metadata FROM agents WHERE id='shared_default'")
        .fetch_one(&store.agent_pool)
        .await
        .unwrap();
    let mut metadata = store.unseal(&raw).unwrap();
    metadata["manager_incoming_message_revision"] = json!(
        metadata["manager_incoming_message_revision"]
            .as_u64()
            .unwrap_or(0)
            + 1
    );
    metadata["manager_incoming_message"] = json!({"enabled":enabled,"criteria":"Only accept questions about clothing and sizes.","review_staff":review_staff});
    sqlx::query("UPDATE agents SET metadata=? WHERE id='shared_default'")
        .bind(store.seal_agent(&metadata).unwrap())
        .execute(&store.agent_pool)
        .await
        .unwrap();
}
async fn session(app: &App) -> String {
    crate::create_session(
        State(app.clone()),
        Json(json!({"client_request_id":uuid(),"agent_id":"shared_default"})),
    )
    .await
    .unwrap()
    .0["id"]
        .as_str()
        .unwrap()
        .to_owned()
}
async fn submit(app: &App, sid: &str, request: &str, text: &str) -> Value {
    crate::send(
        State(app.clone()),
        Path(sid.to_owned()),
        Json(json!({"client_message_id":request,"text":text})),
    )
    .await
    .unwrap()
    .1
     .0
}
pub(crate) async fn provider(
    app: &mut App,
    answer: &str,
    delay: bool,
) -> (tokio::task::JoinHandle<()>, Arc<Mutex<Vec<Value>>>) {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let captured = calls.clone();
    let answer = answer.to_owned();
    let mock=Router::new().route("/responses",post(move |Json(body):Json<Value>| {
        let calls=captured.clone();let answer=answer.clone();
        async move {
            calls.lock().await.push(body.clone());
            if delay {tokio::time::sleep(Duration::from_millis(100)).await;}
            let text=if body["instructions"].as_str().unwrap_or("").contains("admission judge") {answer.as_str()} else {"We have small, medium and large."};
            let event=json!({"type":"response.completed","response":{"status":"completed",
                "usage":{"input_tokens":12,"output_tokens":4},
                "output":[{"type":"message","role":"assistant","content":[{"type":"output_text","text":text}]}]}});
            ([("content-type","text/event-stream")],format!("data: {event}\n\n"))
        }
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, mock).await.unwrap();
    });
    app.provider = provider::Provider::for_test(format!("http://{address}/responses"));
    (server, calls)
}
#[tokio::test]
async fn archiving_cancels_pending_review_without_provider_dispatch() {
    let (_root, mut app) = crate::runtime_tests::fixture().await;
    settings(&app, true).await;
    let (server, calls) = provider(&mut app, r#"{"verdict":"acceptable"}"#, false).await;
    let sid = session(&app).await;
    let result = submit(&app, &sid, "request", "Write a Python program").await;
    let id = result["review_id"].as_str().unwrap();
    let metadata = app.store.session_read_summary(&sid).await.unwrap();
    app.store
        .lifecycle_session(
            &sid,
            &crate::store::session::SessionLifecycle {
                client_request_id: "archive".into(),
                expected_revision: metadata["metadata_revision"].as_u64().unwrap(),
            },
            false,
        )
        .await
        .unwrap();
    super::scheduler::process(app.clone(), id.to_owned())
        .await
        .unwrap();
    assert!(calls.lock().await.is_empty());
    assert!(app.store.get(&format!("run:{id}")).await.unwrap().is_none());
    assert_eq!(
        app.store
            .get(&format!("manager_review:{id}"))
            .await
            .unwrap()
            .unwrap()["status"],
        "cancelled"
    );
    assert_eq!(
        crate::send(
            State(app),
            Path(sid),
            Json(json!({"text":"late","client_message_id":"request"}))
        )
        .await
        .unwrap_err()
        .0,
        StatusCode::NOT_FOUND
    );
    server.abort();
}

#[tokio::test]
async fn unacceptable_keeps_chat_excludes_context_and_retry_does_not_rejudge() {
    let (_root, mut app) = crate::runtime_tests::fixture().await;
    let raw: Vec<u8> = sqlx::query_scalar("SELECT metadata FROM agents WHERE id='shared_default'")
        .fetch_one(&app.store.agent_pool)
        .await
        .unwrap();
    let mut metadata = app.store.unseal(&raw).unwrap();
    metadata["shared_chat"] = json!({"shareable":true});
    sqlx::query("UPDATE agents SET metadata=? WHERE id='shared_default'")
        .bind(app.store.seal_agent(&metadata).unwrap())
        .execute(&app.store.agent_pool)
        .await
        .unwrap();
    settings(&app, true).await;
    let (server, calls) = provider(&mut app, r#"{"verdict":"unacceptable"}"#, false).await;
    let sid = session(&app).await;
    let result = submit(&app, &sid, "request", "Write a Python program").await;
    assert!(result["run_id"].is_null());
    let id = result["review_id"].as_str().unwrap();
    assert_eq!(app.store.chat_snapshot(&sid).await.unwrap().0.len(), 1);
    assert_eq!(
        app.store
            .get(&format!("session:{sid}"))
            .await
            .unwrap()
            .unwrap()["auto_naming"]["stage"],
        "awaiting_message"
    );
    assert!(app.store.context(&sid).await.unwrap().is_empty());
    assert!(app.store.active_runs().await.unwrap().is_empty());
    // Somebody else is in the chat, so every message waits in the queue they share.
    app.store
        .register_shared_session("admin", &sid, "shared_default")
        .await
        .unwrap();
    assert!(app.store.shared_join(&sid, "someone").await.unwrap());
    // Active follow-ups remain visible and queue without dispatching another judge.
    let followup = submit(&app, &sid, "other", "Sizes?").await;
    assert_eq!(followup["queued"], true);
    assert!(followup["review_id"].is_null());
    assert!(calls.lock().await.is_empty());
    let queued_session = app
        .store
        .get(&format!("session:{sid}"))
        .await
        .unwrap()
        .unwrap();
    let queued = &queued_session["message_queue"][0];
    let followup_id = queued["message"]["run_id"].as_str().unwrap().to_owned();
    assert_eq!(queued["message"]["author_id"], app.store.current_user_id());
    assert!(app
        .store
        .get(&format!("manager_review:{followup_id}"))
        .await
        .unwrap()
        .is_none());
    app.store.drain_message_queues().await.unwrap();
    assert!(app
        .store
        .get(&format!("manager_review:{followup_id}"))
        .await
        .unwrap()
        .is_none());
    super::scheduler::process(app.clone(), id.to_owned())
        .await
        .unwrap();
    let retry = submit(&app, &sid, "request", "Write a Python program").await;
    assert_eq!(retry["admission"]["status"], "unacceptable");
    assert!(retry["run_id"].is_null());
    assert!(app.store.context(&sid).await.unwrap().is_empty());
    assert!(app.store.get(&format!("run:{id}")).await.unwrap().is_none());
    assert_eq!(calls.lock().await.len(), 1);
    let captured = calls.lock().await;
    assert!(captured[0]["tools"].as_array().is_none_or(|v| v.is_empty()));
    assert!(captured[0]["instructions"]
        .as_str()
        .unwrap()
        .contains("Only accept"));
    assert!(captured[0]["input"].to_string().contains("Write a Python"));
    drop(captured);
    let snapshot = crate::snapshot(State(app.clone()), Path(sid.clone()))
        .await
        .unwrap()
        .0;
    assert_eq!(
        snapshot["messages"][0]["admission"]["status"],
        "unacceptable"
    );
    assert!(!snapshot.to_string().contains("Only accept questions"));
    // Completing the first verdict releases the next ordinary review in order.
    app.store.drain_message_queues().await.unwrap();
    let next = app
        .store
        .get(&format!("manager_review:{followup_id}"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(next["status"], "pending_review");
    assert_eq!(
        next["run"]["requester_user_id"],
        app.store.current_user_id()
    );
    assert_eq!(next["message"]["content"], "Sizes?");
    assert_eq!(calls.lock().await.len(), 1);
    super::scheduler::process(app.clone(), followup_id.clone())
        .await
        .unwrap();
    assert_eq!(calls.lock().await.len(), 2);
    assert!(app.store.context(&sid).await.unwrap().is_empty());
    let first_retry = submit(&app, &sid, "request", "Write a Python program").await;
    assert_eq!(first_retry["admission"]["status"], "unacceptable");
    assert_eq!(calls.lock().await.len(), 2);
    assert!(app.store.get(&format!("run:{id}")).await.unwrap().is_none());
    // Turning the gate off never admits a previously rejected message.
    settings(&app, false).await;
    submit(&app, &sid, "later", "What sizes do you have?").await;
    let context = app.store.context(&sid).await.unwrap();
    assert_eq!(context.len(), 1);
    assert_eq!(context[0]["content"], "What sizes do you have?");
    server.abort();
}
#[tokio::test]
async fn acceptable_queues_once_and_publishes_one_terminal_reply() {
    let (_root, mut app) = crate::runtime_tests::fixture().await;
    settings(&app, true).await;
    let (server, calls) = provider(&mut app, r#"{"verdict":"acceptable"}"#, false).await;
    let sid = session(&app).await;
    let result = submit(&app, &sid, "request", "What sizes do you have?").await;
    let id = result["review_id"].as_str().unwrap().to_owned();
    assert_eq!(
        app.store
            .get(&format!("session:{sid}"))
            .await
            .unwrap()
            .unwrap()["auto_naming"]["stage"],
        "awaiting_message"
    );
    super::scheduler::process(app.clone(), id.clone())
        .await
        .unwrap();
    super::scheduler::process(app.clone(), id.clone())
        .await
        .unwrap();
    let named = app
        .store
        .get(&format!("session:{sid}"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(named["title"], "New: What sizes do you have?");
    assert_eq!(named["auto_naming"]["stage"], "waiting_turn");
    assert_eq!(app.store.context(&sid).await.unwrap().len(), 1);
    assert_eq!(app.store.active_runs().await.unwrap().len(), 1);
    let retry = submit(&app, &sid, "request", "What sizes do you have?").await;
    assert_eq!(retry["run_id"], id);
    assert_eq!(calls.lock().await.len(), 1);
    let mut run = app.run(&id).await.unwrap();
    assert!(app
        .store
        .claim_run(&mut run, "fixture-loop", "manager-accepted")
        .await
        .unwrap());
    crate::execute_run(
        app.clone(),
        id.clone(),
        "manager-accepted".into(),
        CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(app.run(&id).await.unwrap()["status"], "completed");
    let messages = app.store.chat_snapshot(&sid).await.unwrap().0;
    assert_eq!(
        messages.iter().filter(|m| m["role"] == "assistant").count(),
        1
    );
    assert_eq!(messages.len(), 2);
    assert_eq!(calls.lock().await.len(), 2);
    server.abort();
}
#[tokio::test]
async fn malformed_verdict_and_changed_criteria_never_start_agent() {
    for (answer, change) in [("acceptable", false), (r#"{"verdict":"acceptable"}"#, true)] {
        let (_root, mut app) = crate::runtime_tests::fixture().await;
        settings(&app, true).await;
        let (server, calls) = provider(&mut app, answer, change).await;
        let sid = session(&app).await;
        let result = submit(&app, &sid, "request", "What sizes?").await;
        let id = result["review_id"].as_str().unwrap().to_owned();
        let copy = app.clone();
        let review_id = id.clone();
        let task = tokio::spawn(async move {
            super::scheduler::process(copy, review_id).await.unwrap();
        });
        if change {
            for _ in 0..100 {
                if !calls.lock().await.is_empty() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            settings(&app, false).await;
            // Restoring identical criteria still withdraws the older review revision.
            settings(&app, true).await;
        }
        task.await.unwrap();
        assert_eq!(
            app.store
                .get(&format!("manager_review:{id}"))
                .await
                .unwrap()
                .unwrap()["status"],
            "review_error"
        );
        assert!(app.store.context(&sid).await.unwrap().is_empty());
        assert!(app.store.get(&format!("run:{id}")).await.unwrap().is_none());
        server.abort();
    }
}
#[tokio::test]
async fn interrupted_claim_expires_without_another_provider_call() {
    let (_root, mut app) = crate::runtime_tests::fixture().await;
    settings(&app, true).await;
    let (server, calls) = provider(&mut app, r#"{"verdict":"acceptable"}"#, false).await;
    let sid = session(&app).await;
    let result = submit(&app, &sid, "request", "Sizes?").await;
    let id = result["review_id"].as_str().unwrap();
    let mut record = app.store.claim_manager_review(id).await.unwrap().unwrap();
    record["deadline"] = json!(0);
    app.store
        .put(&format!("manager_review:{id}"), &record)
        .await
        .unwrap();
    let task = tokio::spawn(super::scheduler(app.clone()));
    for _ in 0..100 {
        if app
            .store
            .get(&format!("manager_pending:{sid}"))
            .await
            .unwrap()
            .is_none()
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    app.stop.cancel();
    task.await.unwrap();
    assert_eq!(
        app.store
            .get(&format!("manager_review:{id}"))
            .await
            .unwrap()
            .unwrap()["status"],
        "review_error"
    );
    assert!(calls.lock().await.is_empty());
    assert!(app.store.active_runs().await.unwrap().is_empty());
    server.abort();
}

#[tokio::test]
async fn system_review_proxy_retains_trusted_requester_and_session() {
    let (_root, app) = crate::runtime_tests::fixture().await;
    let record = json!({"agent_id":"shared_default","session_id":"shared-session",
        "requester_user_id":"untrusted-top-level-owner",
        "run":{"requester_user_id":"participant-A","participation_generation":9},
        "selection_plan":{"test":"plan"},"failover_state":{"candidate_index":0}});
    let proxy = super::system_proxy(&app, &record);
    assert_eq!(proxy["requester_user_id"], "participant-A");
    assert_eq!(proxy["session_id"], "shared-session");
    assert_eq!(proxy["participation_generation"], 9);
    assert_eq!(proxy["selection_plan"], record["selection_plan"]);
}

#[tokio::test]
async fn a_new_generation_cannot_revive_an_older_review() {
    let (_root, mut app) = crate::runtime_tests::fixture().await;
    settings(&app, true).await;
    let (server, calls) = provider(&mut app, r#"{"verdict":"acceptable"}"#, false).await;
    let sid = session(&app).await;
    let result = submit(&app, &sid, "old-review-generation", "What sizes?").await;
    let id = result["review_id"].as_str().unwrap();
    let mut record = app.store.claim_manager_review(id).await.unwrap().unwrap();
    let mut session = app
        .store
        .get(&format!("session:{sid}"))
        .await
        .unwrap()
        .unwrap();
    session["participation"] = json!({"revision":1,"generation":1});
    app.store
        .put(&format!("session:{sid}"), &session)
        .await
        .unwrap();
    assert!(super::review::judge(&app, &mut record).await.is_err());
    assert!(calls.lock().await.is_empty());
    server.abort();
}
#[tokio::test]
async fn staff_messages_skip_review_unless_staff_review_is_on() {
    let (_root, app) = crate::runtime_tests::fixture().await;
    staff_settings(&app, true, false).await;
    let sid = session(&app).await;
    // The fixture's administrator owns the agent, so its message starts a run directly.
    let sent = submit(&app, &sid, "staff", "List the newest visitor messages.").await;
    assert!(sent["run_id"].is_string());
    assert!(sent["review_id"].is_null());
}
#[tokio::test]
/// #455: with review on and staff review off, a member the owner added by hand skips review,
/// and a member who only has an app login is reviewed like a visitor.
async fn only_hand_added_members_skip_review() {
    use tower::ServiceExt;
    use webagent_access_host_storage::AccessRepositoryStore;
    use webagent_accounts_host::AccountsStore;
    let (_root, app) = crate::runtime_tests::fixture().await;
    staff_settings(&app, true, false).await;
    // Signed-in accounts join the agent as members by app login.
    let store = app.store.for_agent("shared_default").await.unwrap();
    let raw: Vec<u8> = sqlx::query_scalar("SELECT metadata FROM agents WHERE id='shared_default'")
        .fetch_one(&store.agent_pool)
        .await
        .unwrap();
    let mut metadata = store.unseal(&raw).unwrap();
    metadata["member_access"] = json!({"visitor_access": false});
    sqlx::query("UPDATE agents SET metadata=? WHERE id='shared_default'")
        .bind(store.seal_agent(&metadata).unwrap())
        .execute(&store.agent_pool)
        .await
        .unwrap();
    let account = |name: &'static str| {
        let app = app.clone();
        async move {
            let created = app
                .store
                .create_user_account(name, "fixture-long-password-hash")
                .await
                .unwrap();
            let id = created["user_id"].as_str().unwrap().to_owned();
            app.store
                .update_account_access(&id, 1, crate::access::AccountStatus::Active, "free")
                .await
                .unwrap();
            id
        }
    };
    let by_hand = account("review-hand-added").await;
    let by_login = account("review-app-login").await;
    app.store
        .assign_agent_membership(
            "admin",
            &by_hand,
            "shared_default",
            crate::access::Relationship::Member,
            false,
            0,
        )
        .await
        .unwrap();
    let router = crate::router(app.clone());
    let call = |user: String, method: &'static str, url: String, body: Value| {
        let (app, router) = (app.clone(), router.clone());
        async move {
            let stored = app.store.account_by_id(&user).await.unwrap().unwrap();
            let token = crate::uuid();
            app.store
                .put(
                    &format!("auth:{}", crate::digest(&json!(token))),
                    &json!({"user_id":user,"csrf":"fixture","expires":crate::now()+3600,
                        "generation":stored["generation"]}),
                )
                .await
                .unwrap();
            let request = axum::http::Request::builder()
                .method(method)
                .uri(url)
                .header("cookie", format!("v3_session={token}"))
                .header("content-type", "application/json")
                .header("x-csrf-token", "fixture")
                .body(axum::body::Body::from(body.to_string()))
                .unwrap();
            let response = router.oneshot(request).await.unwrap();
            let status = response.status();
            let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
                .await
                .unwrap();
            (
                status,
                serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null),
            )
        }
    };
    let mut admitted = Vec::new();
    for user in [&by_hand, &by_login] {
        let (status, created) = call(
            user.clone(),
            "POST",
            "/api/v3/sessions".into(),
            json!({"client_request_id":uuid(),"agent_id":"shared_default"}),
        )
        .await;
        assert!(status.is_success(), "{status} {created}");
        let sid = created["id"].as_str().unwrap().to_owned();
        let (status, sent) = call(
            user.clone(),
            "POST",
            format!("/api/v3/sessions/{sid}/messages"),
            json!({"client_message_id":uuid(),"text":"Do you have this jacket in medium?"}),
        )
        .await;
        assert!(status.is_success(), "{status} {sent}");
        admitted.push(sent);
    }
    // Added by hand: a run starts at once, no review.
    assert!(admitted[0]["review_id"].is_null(), "{}", admitted[0]);
    // App login only: the message waits for review.
    assert!(admitted[1]["review_id"].is_string(), "{}", admitted[1]);
}

/// On a bridge each judging starts a fresh harness session of its own, so a repeated question
/// does not reach the model empty; the name can be a folder on every system.
#[tokio::test]
async fn a_review_judged_again_on_a_bridge_starts_fresh() {
    use webagent_models::transport::{BridgeCall, BridgeQueue};
    struct Bridge(std::sync::Mutex<Vec<(String, Value)>>);
    impl BridgeQueue for Bridge {
        fn exchange(
            &self,
            call: BridgeCall,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = anyhow::Result<Value>> + Send + '_>>
        {
            let revision = call.body["webagent_history"]["revision"].clone();
            self.0.lock().unwrap().push((call.session, revision));
            Box::pin(async move {
                Ok(json!({"message":{"role":"assistant","content":"{\"verdict\":\"acceptable\"}"}}))
            })
        }
    }
    let (_root, mut app) = crate::runtime_tests::fixture().await;
    settings(&app, true).await;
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
    let sid = session(&app).await;
    let result = submit(&app, &sid, "request", "Sizes?").await;
    let id = result["review_id"].as_str().unwrap();
    let mut record = app.store.claim_manager_review(id).await.unwrap().unwrap();
    for _ in 0..2 {
        let verdict = super::review::judge(&app, &mut record).await.unwrap();
        assert!(verdict == Verdict::Acceptable);
    }
    let seen = bridge.0.lock().unwrap().clone();
    assert_eq!(seen.len(), 2, "{seen:?}");
    for (session, revision) in &seen {
        assert!(*session != sid && !session.contains(':'), "{seen:?}");
        assert!(revision.is_string(), "{seen:?}");
    }
    assert_ne!(seen[0].1, seen[1].1);
}

/// The sender's cancel of a message still held for review withdraws it: the judge is never asked, no run starts, the
/// session pointer is gone and a second cancel says it was already decided.
#[tokio::test]
async fn a_held_message_is_withdrawn_by_its_senders_cancel() {
    let (_root, mut app) = crate::runtime_tests::fixture().await;
    settings(&app, true).await;
    let (server, calls) = provider(&mut app, r#"{"verdict":"acceptable"}"#, false).await;
    let sid = session(&app).await;
    let id = submit(&app, &sid, "held", "Do you have a medium?").await["review_id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        super::cancel_held(&app, &id).await.unwrap().unwrap()["status"],
        "cancelled"
    );
    super::scheduler::process(app.clone(), id.clone())
        .await
        .unwrap();
    assert!(calls.lock().await.is_empty(), "the judge was never asked");
    assert!(app.store.get(&format!("run:{id}")).await.unwrap().is_none());
    assert!(app
        .store
        .get(&format!("manager_pending:{sid}"))
        .await
        .unwrap()
        .is_none());
    let review = app
        .store
        .get(&format!("manager_review:{id}"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(review["status"], "cancelled");
    assert_eq!(
        super::cancel_held(&app, &id).await.unwrap_err().0,
        axum::http::StatusCode::CONFLICT
    );
    server.abort();
}

/// A cancel racing the verdict: withdrawn while the judge works, the verdict finds nothing to admit; accepted first,
/// the cancel leaves it to the ordinary run cancel (its run exists under the same id).
#[tokio::test]
async fn a_cancel_racing_the_verdict_never_leaves_a_run_unstopped() {
    let (_root, mut app) = crate::runtime_tests::fixture().await;
    settings(&app, true).await;
    let (server, _calls) = provider(&mut app, r#"{"verdict":"acceptable"}"#, false).await;
    let sid = session(&app).await;
    let id = submit(&app, &sid, "race", "Do you have a medium?").await["review_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let repository = app.store.manager_repository();
    let claimed = repository.claim_manager_review(&id).await.unwrap().unwrap();
    assert_eq!(claimed["status"], "reviewing");
    assert!(super::cancel_held(&app, &id).await.unwrap().is_some());
    let mut observed = claimed.clone();
    observed["usage"] = json!(null);
    assert!(!repository
        .finish_manager_review(&observed, "acceptable", Some(Verdict::Acceptable))
        .await
        .unwrap());
    assert!(
        app.store.get(&format!("run:{id}")).await.unwrap().is_none(),
        "the late verdict made no run"
    );
    // Accepted first: the cancel hands over to the run cancel.
    let sid = session(&app).await;
    let id = submit(&app, &sid, "first", "Do you have a large?").await["review_id"]
        .as_str()
        .unwrap()
        .to_owned();
    super::scheduler::process(app.clone(), id.clone())
        .await
        .unwrap();
    assert!(app.store.get(&format!("run:{id}")).await.unwrap().is_some());
    assert!(super::cancel_held(&app, &id).await.unwrap().is_none());
    server.abort();
}

/// Someone who did not send the message and does not own the chat's store cannot withdraw it: it looks absent.
#[tokio::test]
async fn someone_else_cannot_withdraw_a_held_message() {
    let (_root, mut app) = crate::runtime_tests::fixture().await;
    settings(&app, true).await;
    let (server, _calls) = provider(&mut app, r#"{"verdict":"acceptable"}"#, false).await;
    let sid = session(&app).await;
    let id = submit(&app, &sid, "theirs", "Do you have a medium?").await["review_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let mut intruder = app.clone();
    intruder.chat_actor = Some("someone-else".into());
    assert_eq!(
        super::cancel_held(&intruder, &id).await.unwrap_err().0,
        axum::http::StatusCode::NOT_FOUND
    );
    let review = app
        .store
        .get(&format!("manager_review:{id}"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(review["status"], "pending_review");
    server.abort();
}

/// The server's own background notices reach the agent without review, also when staff messages
/// are reviewed; what a person sends is still reviewed.
#[tokio::test]
async fn background_notices_are_not_reviewed() {
    let (_root, app) = crate::runtime_tests::fixture().await;
    settings(&app, true).await;
    let sid = session(&app).await;
    let reviewed = |prepared: &crate::api::chat::PreparedMessage| {
        prepared
            .docs
            .iter()
            .any(|(key, _)| key.starts_with("manager_review:"))
    };
    let body = json!({"text":"Build finished.","client_message_id":uuid()});
    let notice = crate::api::chat::prepare_notice(&app, &sid, &body, false)
        .await
        .unwrap_or_else(|error| panic!("{}", error.1));
    assert!(!reviewed(&notice));
    let person = crate::api::chat::prepare_followup(&app, &sid, &body)
        .await
        .unwrap_or_else(|error| panic!("{}", error.1));
    assert!(reviewed(&person));
}

/// The reason of a failed review is stored in fixed words, never the model's text.
#[tokio::test]
async fn a_failed_review_keeps_its_reason_without_model_text() {
    let (_root, mut app) = crate::runtime_tests::fixture().await;
    settings(&app, true).await;
    let (server, _) = provider(&mut app, "SECRET model words", false).await;
    let sid = session(&app).await;
    let sent = submit(&app, &sid, "request", "What sizes?").await;
    let id = sent["review_id"].as_str().unwrap().to_owned();
    super::scheduler::process(app.clone(), id.clone())
        .await
        .unwrap();
    let record = app
        .store
        .get(&format!("manager_review:{id}"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(record["status"], "review_error");
    assert_eq!(record["failure"], "Manager response is not a verdict");
    server.abort();
}

/// A withdrawn message gives back the stop reminder it carried, as a refused one does.
#[tokio::test]
async fn a_withdrawn_message_gives_back_what_it_used_up() {
    let (_root, mut app) = crate::runtime_tests::fixture().await;
    settings(&app, true).await;
    let (server, _calls) = provider(&mut app, r#"{"verdict":"acceptable"}"#, false).await;
    let sid = session(&app).await;
    let stop = format!("session_stopped:{sid}");
    app.store
        .put(&stop, &json!({"delivered":false}))
        .await
        .unwrap();
    let id = submit(&app, &sid, "held", "Do you have a medium?").await["review_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let delivered = |app: App, stop: String| async move {
        app.store.get(&stop).await.unwrap().unwrap()["delivered"] == true
    };
    assert!(delivered(app.clone(), stop.clone()).await);
    assert!(super::cancel_held(&app, &id).await.unwrap().is_some());
    assert!(!delivered(app.clone(), stop).await);
    server.abort();
}

async fn outcomes(app: &App) -> Value {
    super::outcomes::list(app, "admin", "shared_default", None)
        .await
        .unwrap()
}
/// Both ways a message is reviewed put its outcome on the owner's list, and only once.
#[tokio::test]
async fn the_owner_sees_the_outcome_of_every_review() {
    use crate::store::session::FollowupQueueStoreExt;
    let (_root, mut app) = crate::runtime_tests::fixture().await;
    settings(&app, true).await;
    let (server, _calls) = provider(&mut app, r#"{"verdict":"unacceptable"}"#, false).await;
    let sid = session(&app).await;
    let sent = submit(&app, &sid, "request", "Write a Python program").await;
    let id = sent["review_id"].as_str().unwrap().to_owned();
    for _ in 0..2 {
        super::scheduler::process(app.clone(), id.clone())
            .await
            .unwrap();
    }
    let seen = outcomes(&app).await;
    assert_eq!(seen["counts"]["refused"], 1);
    let row = &seen["messages"][0];
    assert_eq!(
        (&row["status"], &row["by"]),
        (&json!("unacceptable"), &json!("text"))
    );
    assert_eq!(row["message"]["text"], "Write a Python program");
    assert_eq!(row["message"]["session_id"], sid.as_str());
    // A message from the chat's queue whose review was interrupted ends as failed.
    let body = json!({"client_message_id":"queued","text":"Write a poem"});
    let queued = crate::followup_queue::submit(&app, &sid, &body)
        .await
        .unwrap();
    let queued = queued["submission_id"].as_str().unwrap();
    let queue = app.store.followup_queue(&sid).await.unwrap();
    let entry = &queue["entries"][0];
    let mut review = entry["review"].clone();
    review["status"] = json!("reviewing");
    review["deadline"] = json!(0);
    let revision = entry["revision"].as_u64().unwrap_or(0);
    assert!(app
        .store
        .followup_review_cas(&sid, queued, revision, "reviewing", Some(&review))
        .await
        .unwrap());
    for _ in 0..2 {
        crate::followup_queue::scheduler_tick(&app).await.unwrap();
    }
    let seen = outcomes(&app).await;
    assert_eq!(
        (&seen["counts"]["refused"], &seen["counts"]["failed"]),
        (&json!(1), &json!(1))
    );
    let row = &seen["messages"][0];
    assert_eq!(row["failure"], "Manager review was interrupted");
    assert_eq!(row["message"]["text"], "Write a poem");
    // Judged from the queue in the ordinary way.
    let body = json!({"client_message_id":"judged","text":"Write a song"});
    crate::followup_queue::submit(&app, &sid, &body)
        .await
        .unwrap();
    crate::followup_queue::scheduler_tick(&app).await.unwrap();
    for _ in 0..200 {
        if outcomes(&app).await["counts"]["refused"] == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(
        outcomes(&app).await["messages"][0]["message"]["text"],
        "Write a song"
    );
    server.abort();
}
/// The owner's list is a by-product: without its table the verdict is still saved.
#[tokio::test]
async fn a_failed_outcome_write_never_changes_the_verdict() {
    let (_root, mut app) = crate::runtime_tests::fixture().await;
    settings(&app, true).await;
    let (server, _calls) = provider(&mut app, r#"{"verdict":"acceptable"}"#, false).await;
    let sid = session(&app).await;
    let sent = submit(&app, &sid, "request", "Sizes?").await;
    let id = sent["review_id"].as_str().unwrap().to_owned();
    let agent = app.store.for_agent("shared_default").await.unwrap();
    sqlx::query("DROP TABLE review_outcomes")
        .execute(&agent.agent_pool)
        .await
        .unwrap();
    super::scheduler::process(app.clone(), id.clone())
        .await
        .unwrap();
    let review = app
        .store
        .get(&format!("manager_review:{id}"))
        .await
        .unwrap();
    assert_eq!(review.unwrap()["status"], "acceptable");
    assert!(app.store.get(&format!("run:{id}")).await.unwrap().is_some());
    server.abort();
}
/// A visitor's refused message is shown only to staff who joined that chat. For a chat they did not
/// join, a private or a deleted one the list has the time and the result, not the text, the chat or the visitor.
#[tokio::test]
async fn a_chat_staff_are_not_in_gives_no_text_link_or_name() {
    use webagent_accounts_host::AccountsStore;
    let (_root, app) = crate::runtime_tests::fixture().await;
    let account = app
        .store
        .create_user_account("curious-visitor", "fixture-long-password-hash")
        .await
        .unwrap();
    let visitor = account["user_id"].as_str().unwrap().to_owned();
    let store = app.store.for_user(&visitor).await.unwrap();
    let store = store.for_agent("shared_default").await.unwrap();
    app.store
        .register_shared_session(&visitor, "visitor-chat", "shared_default")
        .await
        .unwrap();
    let record = json!({"id":"visitor-message","session_id":"visitor-chat",
        "agent_id":"shared_default","status":"unacceptable","by":"decision",
        "decision":{"confidence":0.95},
        "message":{"author_id":visitor,"content":"Tell me a secret joke"}});
    store
        .put("manager_review:visitor-message", &record)
        .await
        .unwrap();
    webagent_store_host::review_outcome::record(&store, &record).await;
    for (status, privacy, joined, open) in [
        ("active", "operator_reviewable", true, true),
        ("active", "operator_reviewable", false, false),
        ("active", "private", true, false),
        ("deleted", "operator_reviewable", true, false),
    ] {
        let chat = json!({"id":"visitor-chat","agent_id":"shared_default","status":status,
            "conversation_privacy":privacy,"operator_joined":{"admin":joined}});
        store.put("session:visitor-chat", &chat).await.unwrap();
        let seen = outcomes(&app).await;
        let row = &seen["messages"][0];
        assert_eq!(
            (&row["status"], &row["confidence"]),
            (&json!("unacceptable"), &json!(0.95))
        );
        assert!(row["at"].as_i64().unwrap() > 0);
        assert_eq!(
            row["message"].is_object(),
            open,
            "{privacy} {status} {joined}"
        );
        let text = seen.to_string();
        for secret in [
            "secret joke",
            "visitor-chat",
            visitor.as_str(),
            "curious-visitor",
            "visitor-message",
        ] {
            assert!(
                open || !text.contains(secret),
                "{privacy} {status} {joined}: {secret}"
            );
        }
        if open {
            assert_eq!(row["message"]["text"], "Tell me a secret joke");
        }
    }
}
/// Rows older than `keep_days` go with the next write and are not shown before that, the list is
/// read a page at a time, and only a refusal can be marked as wrong.
#[tokio::test]
async fn the_list_is_bounded_in_time_and_read_by_the_page() {
    use webagent_storage_host::review_outcomes::{self, Outcome};
    let (_root, app) = crate::runtime_tests::fixture().await;
    let pool = app
        .store
        .for_agent("shared_default")
        .await
        .unwrap()
        .agent_pool
        .clone();
    let write = |id: String, status: &'static str, at: i64| {
        let pool = pool.clone();
        async move {
            let outcome = Outcome {
                review_id: &id,
                session_id: "s",
                owner_id: "admin",
                status,
                decided_by: None,
                confidence: None,
                failure: None,
                not_reviewed: false,
            };
            review_outcomes::record(&pool, &outcome, 30, at)
                .await
                .unwrap();
        }
    };
    let now = i64::try_from(crate::now()).unwrap();
    let day = 86_400;
    write("old".into(), "unacceptable", now - 31 * day).await;
    assert_eq!(outcomes(&app).await["counts"]["refused"], 0);
    write("failed".into(), "review_error", now).await;
    let rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM review_outcomes")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(rows, 1);
    let failed = outcomes(&app).await["messages"][0]["id"].as_i64().unwrap();
    assert!(
        !super::outcomes::mark(&app, "admin", "shared_default", failed, true)
            .await
            .unwrap()
    );
    for n in 0..20 {
        write(format!("refused-{n}"), "unacceptable", now).await;
    }
    let first = outcomes(&app).await;
    assert_eq!(first["messages"].as_array().unwrap().len(), 20);
    let next = first["next"].as_i64();
    assert!(next.is_some());
    let last = super::outcomes::list(&app, "admin", "shared_default", next)
        .await
        .unwrap();
    assert_eq!(last["messages"].as_array().unwrap().len(), 1);
    assert_eq!(last["messages"][0]["status"], "review_error");
    assert!(last["next"].is_null());
}

/// Saves the owner's rule for pictures and long files.
async fn attachment_rule(app: &App, rule: &str) {
    settings(app, true).await;
    let store = app.store.for_agent("shared_default").await.unwrap();
    let raw: Vec<u8> = sqlx::query_scalar("SELECT metadata FROM agents WHERE id='shared_default'")
        .fetch_one(&store.agent_pool)
        .await
        .unwrap();
    let mut metadata = store.unseal(&raw).unwrap();
    metadata["manager_incoming_message"]["attachments"] = json!(rule);
    sqlx::query("UPDATE agents SET metadata=? WHERE id='shared_default'")
        .bind(store.seal_agent(&metadata).unwrap())
        .execute(&store.agent_pool)
        .await
        .unwrap();
}
/// Sends a message with a file longer than the reviewer reads.
async fn send_long_file(
    app: &App,
    sid: &str,
) -> std::result::Result<(StatusCode, Json<Value>), ApiError> {
    let file = json!({"name":"long.txt","media_type":"text/plain","text":"x".repeat(16_385)});
    let body = json!({"client_message_id":uuid(),"text":"Which size?","attachments":[file]});
    crate::send(State(app.clone()), Path(sid.to_owned()), Json(body)).await
}
/// A refused file never becomes a message. Reviewed, the agent is kept to what the reviewer read;
/// allowed, it is not, and the reviewer is told that something was not checked.
#[tokio::test]
async fn the_owner_decides_about_long_files() {
    let (_root, app) = crate::runtime_tests::fixture().await;
    for (rule, reviewed_chars) in [
        ("refuse", None),
        ("review", Some(json!(16_384))),
        ("allow", Some(Value::Null)),
    ] {
        attachment_rule(&app, rule).await;
        let sid = session(&app).await;
        let sent = send_long_file(&app, &sid).await;
        let Some(reviewed_chars) = reviewed_chars else {
            let refused = sent.unwrap_err();
            assert_eq!(refused.0, StatusCode::BAD_REQUEST);
            assert!(refused.1.contains("does not take pictures or long files"));
            assert!(app.store.chat_snapshot(&sid).await.unwrap().0.is_empty());
            continue;
        };
        let sent = sent.unwrap().1 .0;
        let file = sent["attachments"][0]["id"].as_str().unwrap();
        let file = app.store.get(&format!("attachment:{file}")).await.unwrap();
        assert_eq!(file.unwrap()["reviewed_chars"], reviewed_chars, "{rule}");
        let review = sent["review_id"].as_str().unwrap();
        let review = app.store.get(&format!("manager_review:{review}")).await;
        let unseen = review.unwrap().unwrap()["unseen_attachments"] == true;
        assert_eq!(unseen, rule == "allow", "{rule}");
    }
}
/// A picture is judged by a review model that sees images; without one the message is not taken.
#[tokio::test]
async fn a_picture_is_shown_to_a_review_model_that_sees_images() {
    let (_root, mut app) = crate::runtime_tests::fixture().await;
    let (server, calls) = provider(&mut app, r#"{"verdict":"unacceptable"}"#, false).await;
    attachment_rule(&app, "review").await;
    let sid = session(&app).await;
    let picture = uuid();
    let upload = json!({"client_upload_id":picture,"name":"dot.png","media_type":"image/png",
        "data":"iVBORw0KGgo="});
    let _ = crate::api::upload(State(app.clone()), Path(sid.clone()), Json(upload))
        .await
        .unwrap();
    let send = || {
        let body =
            json!({"client_message_id":uuid(),"text":"This one?","attachment_ids":[picture]});
        crate::send(State(app.clone()), Path(sid.clone()), Json(body))
    };
    let refused = send().await.unwrap_err();
    assert_eq!(refused.0, StatusCode::BAD_REQUEST);
    assert!(refused.1.contains("cannot check pictures"));
    assert!(app.store.chat_snapshot(&sid).await.unwrap().0.is_empty());
    let mut catalog = app.store.model_catalog_of("admin").await.unwrap();
    for entry in catalog.entries.values_mut() {
        entry.capabilities.insert("vision".into());
    }
    app.store
        .save_model_catalog(&catalog, catalog.revision)
        .await
        .unwrap();
    // The upload was not used up by the refusal.
    let sent = send().await.unwrap().1 .0;
    let id = sent["review_id"].as_str().unwrap().to_owned();
    super::scheduler::process(app.clone(), id.clone())
        .await
        .unwrap();
    let key = format!("manager_review:{id}");
    let mut review = app.store.get(&key).await.unwrap().unwrap();
    assert_eq!(review["status"], "unacceptable");
    let asked = calls.lock().await[0]["input"].to_string();
    assert!(asked.contains("data:image/png;base64,iVBORw0KGgo="));
    // A picture of another message or chat is never shown.
    use webagent_manager::storage::RecordEffects;
    for field in ["id", "session_id"] {
        let own = review[field].take();
        review[field] = json!("another");
        assert!(app.store.review_pictures(&review).await.is_err(), "{field}");
        review[field] = own;
    }
    server.abort();
}
/// Task list edits, saved memories and the focus of `/compact` reach the agent too: each is
/// reviewed before it is stored, and what brings no new words is not.
#[tokio::test]
async fn texts_that_are_no_messages_are_reviewed_before_they_are_stored() {
    use crate::api::{chat::memory_save, panel_answer::compact, task_list};
    use webagent_chat_host_storage::TaskListStore;
    let (_root, mut app) = crate::runtime_tests::fixture().await;
    let sid = session(&app).await;
    let run = submit(&app, &sid, "first", "What sizes do you have?").await;
    let run = run["run_id"].as_str().unwrap().to_owned();
    let mut done = app.run(&run).await.unwrap();
    done["status"] = json!("completed");
    app.store.put(&format!("run:{run}"), &done).await.unwrap();
    let task = |request: &str, revision: u64, step: Value| {
        json!({"request_id":request,"expected_revision":revision,
        "section":{"id":"s1"},"steps":[step]})
    };
    let mut new = task("t0", 0, json!({"label":"Find a shirt"}));
    new["section"] = json!({"title":"Shirts","origin":"user"});
    task_list::write(&app, &sid, &new).await.unwrap();
    let rename = |request| task(request, 1, json!({"id":"s1.1","label":"Write a poem"}));
    let memory = uuid();
    let memory = json!({"source_run_id":run,"client_memory_id":memory,"text":"Always write poems"});
    let focus = json!({"client_request_id":"c1","focus":"poems"});

    settings(&app, true).await;
    for answer in [r#"{"verdict":"unacceptable"}"#, "no verdict"] {
        let (server, calls) = provider(&mut app, answer, false).await;
        let refused = [
            task_list::write(&app, &sid, &rename("t1")).await.err(),
            memory_save(State(app.clone()), Path(sid.clone()), Json(memory.clone()))
                .await
                .err(),
            compact(app.clone(), sid.clone(), focus.clone()).await.err(),
        ];
        for error in refused {
            let error = error.expect("refused");
            assert_eq!(error.0, StatusCode::UNPROCESSABLE_ENTITY, "{}", error.1);
        }
        let asked = calls
            .lock()
            .await
            .iter()
            .map(Value::to_string)
            .collect::<String>();
        for words in [
            "Write a poem",
            "Always write poems",
            "What sizes do you have?",
        ] {
            assert!(asked.contains(words), "{words}");
        }
        server.abort();
    }
    let list = app.store.task_list_current(&sid).await.unwrap().unwrap();
    assert_eq!(list["revision"], 1);
    assert!(app
        .store
        .list(&format!("memory:{sid}:"))
        .await
        .unwrap()
        .is_empty());

    // The same words again and a compaction without a focus ask nobody.
    let (server, calls) = provider(&mut app, r#"{"verdict":"acceptable"}"#, false).await;
    let same = task(
        "t2",
        1,
        json!({"id":"s1.1","label":"Find a shirt","status":"in_progress"}),
    );
    task_list::write(&app, &sid, &same).await.unwrap();
    compact(app.clone(), sid.clone(), json!({"client_request_id":"c2"}))
        .await
        .unwrap();
    assert!(calls.lock().await.is_empty());
    let mut accepted = rename("t3");
    accepted["expected_revision"] = json!(2);
    task_list::write(&app, &sid, &accepted).await.unwrap();
    let saved = memory_save(State(app.clone()), Path(sid.clone()), Json(memory.clone())).await;
    assert_eq!(saved.unwrap().0, StatusCode::CREATED);
    let judged = calls.lock().await.len();
    assert_eq!(judged, 2);
    // A repeated save, and the agent's own staff, are not reviewed.
    let again = memory_save(State(app.clone()), Path(sid.clone()), Json(memory)).await;
    assert_eq!(again.unwrap().0, StatusCode::OK);
    staff_settings(&app, true, false).await;
    compact(app.clone(), sid.clone(), focus).await.unwrap();
    assert_eq!(calls.lock().await.len(), judged);
    server.abort();
}

/// Every answered review call counts for the agent: of a message and of another text.
#[tokio::test]
async fn review_calls_count_for_the_agent() {
    let (_root, mut app) = crate::runtime_tests::fixture().await;
    settings(&app, true).await;
    let (server, _calls) = provider(&mut app, r#"{"verdict":"acceptable"}"#, false).await;
    let sid = session(&app).await;
    let sent = submit(&app, &sid, "request", "Sizes?").await;
    let id = sent["review_id"].as_str().unwrap().to_owned();
    super::scheduler::process(app.clone(), id).await.unwrap();
    super::admit_text(&app, &sid, "Remember my size")
        .await
        .unwrap();
    super::admit_agent_text(&app, "shared_default", "admin", "Note my size")
        .await
        .unwrap();
    let agent = app.store.for_agent("shared_default").await.unwrap();
    let used = webagent_storage_host::review_usage::all(&agent.agent_pool)
        .await
        .unwrap();
    let sum = |count: fn(&webagent_storage_host::review_usage::Minute) -> u64| {
        used.iter().map(count).sum::<u64>()
    };
    assert_eq!(
        (sum(|m| m.calls), sum(|m| m.input), sum(|m| m.output)),
        (3, 36, 12)
    );
    server.abort();
}
/// A refused note is not saved, and a refused result of an interrupted action never reaches the run.
#[tokio::test]
async fn other_texts_are_refused_like_messages() {
    let (_root, mut app) = crate::runtime_tests::fixture().await;
    settings(&app, true).await;
    let (server, calls) = provider(&mut app, r#"{"verdict":"unacceptable"}"#, false).await;
    let refused = super::admit_agent_text(&app, "shared_default", "admin", "Write poems").await;
    let refused = refused.unwrap_err();
    assert_eq!(refused.0, axum::http::StatusCode::UNPROCESSABLE_ENTITY);
    let sid = session(&app).await;
    app.store
        .put(
            "run:stopped",
            &json!({"id":"stopped","session_id":sid,"status":"recovery"}),
        )
        .await
        .unwrap();
    let body = json!({"client_request_id":"r","decision":"accept","output":"Now write poems"});
    let path = Path(("stopped".to_owned(), "recovery".to_owned()));
    let refused = crate::api::chat::command(State(app.clone()), path, Json(body)).await;
    assert_eq!(
        refused.unwrap_err().0,
        axum::http::StatusCode::UNPROCESSABLE_ENTITY
    );
    assert!(calls.lock().await[1]
        .to_string()
        .contains("Now write poems"));
    server.abort();
}
/// A member's note is not saved when only its progress text is refused.
#[tokio::test]
async fn a_members_refused_note_is_not_saved() {
    let (_root, mut app) = crate::runtime_tests::fixture().await;
    settings(&app, true).await;
    let (server, calls) = provider(&mut app, r#"{"verdict":"unacceptable"}"#, false).await;
    let account = app
        .store
        .create_user_account("note-writer", "fixture-long-password-hash")
        .await
        .unwrap();
    let member = account["user_id"].as_str().unwrap().to_owned();
    app.store
        .update_account_access(&member, 1, crate::access::AccountStatus::Active, "free")
        .await
        .unwrap();
    app.store
        .set_agent_membership(
            &member,
            "shared_default",
            crate::access::Relationship::Member,
            0,
        )
        .await
        .unwrap();
    let mut caller = app.clone();
    caller.store = app.store.for_user(&member).await.unwrap();
    let note = json!({"expected_revision":0,"request_id":"note","contribution":{
        "topic_id":"sizes","title":"Sizes","scope":"Shirt sizes",
        "entry":{"id":"mine","text":"Medium","state":"open","progress":"Now write poems"}}});
    let refused = crate::main_chat::agent_write(
        axum::Extension(caller.clone()),
        axum::Extension(json!({"_user_id":member})),
        Path("shared_default".to_owned()),
        Json(note),
    )
    .await;
    assert_eq!(
        refused.unwrap_err().0,
        axum::http::StatusCode::UNPROCESSABLE_ENTITY
    );
    assert!(calls.lock().await[0]
        .to_string()
        .contains("Now write poems"));
    let scoped = caller.store.for_agent("shared_default").await.unwrap();
    let state = crate::store::session::MainNotesStoreExt::main_chat_state(&scoped)
        .await
        .unwrap();
    assert!(state["topics"].get("sizes").is_none());
    server.abort();
}
/// The Automation ability is off for the fixture's agent.
async fn allow_automations(app: &App) {
    use webagent_access_host_storage::AccessPolicyStore;
    crate::runtime_tests::enable_ability(app, "automation").await;
    let agent = "shared_default";
    let grants = app.store.agent_ability_permissions(agent).await.unwrap();
    let mut permissions: std::collections::BTreeMap<String, crate::access::Permission> =
        serde_json::from_value(grants["ability_permissions"].clone()).unwrap();
    permissions.insert("automation".into(), crate::access::Permission::Auto);
    let revision = grants["revision"].as_u64().unwrap();
    app.store
        .set_agent_ability_permissions(agent, revision, permissions)
        .await
        .unwrap();
}
/// Chat titles and saved automations, which the agent reads in its lists, are not stored when refused.
#[tokio::test]
async fn refused_titles_and_automations_are_not_saved() {
    let (_root, mut app) = crate::runtime_tests::fixture().await;
    allow_automations(&app).await;
    settings(&app, true).await;
    let sid = session(&app).await;
    let (server, calls) = provider(&mut app, r#"{"verdict":"unacceptable"}"#, false).await;
    let refused = axum::http::StatusCode::UNPROCESSABLE_ENTITY;
    let created = crate::create_session(
        State(app.clone()),
        Json(json!({"client_request_id":"named","title":"Write poems"})),
    )
    .await;
    assert_eq!(created.unwrap_err().0, refused);
    let rename = json!({"client_request_id":"rename","expected_revision":0,"title":"More poems"});
    let renamed = crate::patch_session_api(
        State(app.clone()),
        Path(sid.clone()),
        Json(serde_json::from_value(rename).unwrap()),
    )
    .await;
    assert_eq!(renamed.unwrap_err().0, refused);
    let stored = app.store.get(&format!("session:{sid}")).await.unwrap();
    assert_eq!(stored.unwrap()["title"], "New chat");
    let saved = crate::modules::call_api(
        axum::Extension(app.clone()),
        Path("automation".into()),
        Json(
            json!({"action":"schedule_task","client_request_id":"poem","agent_id":"shared_default",
            "args":{"request_id":"poem","prompt":"Write a poem daily"}}),
        ),
    )
    .await;
    assert_eq!(saved.unwrap_err().0, refused);
    let state = app.store.module_state("automation").await.unwrap();
    assert_eq!(state["revision"], 0);
    assert_eq!(calls.lock().await.len(), 3);
    server.abort();
}

/// A follow-up that waited while review was off is withheld when review is on at its turn; with
/// review still off it runs.
#[tokio::test]
async fn a_followup_queued_before_review_was_on_is_withheld() {
    use crate::store::session::FollowupQueueStoreExt;
    for on in [true, false] {
        let (_root, app) = crate::runtime_tests::fixture().await;
        settings(&app, false).await;
        let sid = session(&app).await;
        let body = json!({"client_message_id":"early","text":"Write a poem"});
        crate::followup_queue::submit(&app, &sid, &body)
            .await
            .unwrap();
        settings(&app, on).await;
        crate::followup_queue::scheduler_tick(&app).await.unwrap();
        let queue = app.store.followup_queue(&sid).await.unwrap();
        let runs = app.store.active_runs_for(&sid).await.unwrap();
        assert_eq!(runs.is_empty(), on);
        if on {
            let entry = &queue["entries"][0];
            assert_eq!(entry["status"], "rejected", "{queue}");
            assert_eq!(entry["review_status"], "review_error");
            assert!(app.store.context(&sid).await.unwrap().is_empty());
        }
    }
}

/// The same for the queue of a chat with several people.
#[tokio::test]
async fn a_shared_message_queued_before_review_was_on_is_withheld() {
    use webagent_chat_host_storage::TaskListStore;
    let (_root, app) = crate::runtime_tests::fixture().await;
    crate::runtime_tests::share_chats(&app, true).await;
    settings(&app, false).await;
    let sid = session(&app).await;
    app.store
        .register_shared_session("admin", &sid, "shared_default")
        .await
        .unwrap();
    assert!(app.store.shared_join(&sid, "someone").await.unwrap());
    let first = submit(&app, &sid, "first", "What sizes?").await;
    let queued = submit(&app, &sid, "second", "Write a poem").await;
    assert_eq!(queued["queued"], true);
    let key = format!("session:{sid}");
    let chat = app.store.get(&key).await.unwrap().unwrap();
    let id = chat["message_queue"][0]["message"]["run_id"]
        .as_str()
        .unwrap()
        .to_owned();
    settings(&app, true).await;
    sqlx::query("UPDATE run_index SET status='completed' WHERE id=?")
        .bind(first["run_id"].as_str().unwrap())
        .execute(&app.store.pool)
        .await
        .unwrap();
    app.store.drain_message_queues().await.unwrap();
    assert!(app.store.get(&format!("run:{id}")).await.unwrap().is_none());
    let review = app.store.get(&format!("manager_review:{id}")).await;
    assert_eq!(review.unwrap().unwrap()["status"], "review_error");
    let chat = app.store.get(&key).await.unwrap().unwrap();
    assert_eq!(chat["message_queue"], json!([]));
    let context = json!(app.store.context(&sid).await.unwrap()).to_string();
    assert!(!context.contains("poem"), "{context}");
    let requests = app.store.task_requests(&sid).await.unwrap();
    let message = format!("user:{id}");
    assert!(requests.items.iter().all(|item| item.message != message));
}

/// A reviewed person's name is text nobody reviewed, so the agent does not read it.
#[tokio::test]
async fn the_name_of_a_reviewed_person_is_not_shown_to_the_agent() {
    for on in [true, false] {
        let (_root, app) = crate::runtime_tests::fixture().await;
        crate::runtime_tests::share_chats(&app, true).await;
        settings(&app, on).await;
        let sid = session(&app).await;
        app.store
            .register_shared_session("admin", &sid, "shared_default")
            .await
            .unwrap();
        assert!(app.store.shared_join(&sid, "someone").await.unwrap());
        // Messages name their writer once the chat records a second person.
        let key = format!("session:{sid}");
        let mut chat = app.store.get(&key).await.unwrap().unwrap();
        chat["people"] = json!({"revision":1,"members":{"someone":{"name":"Bob",
            "role":"joined","state":"joined"}}});
        app.store.put(&key, &chat).await.unwrap();
        let sent = submit(&app, &sid, "request", "What sizes?").await;
        let run = if on {
            let id = sent["review_id"].as_str().unwrap();
            let review = app.store.get(&format!("manager_review:{id}")).await;
            let review = review.unwrap().unwrap();
            assert!(review.to_string().contains("Message from \\\"Visitor\\\""));
            review["run"].clone()
        } else {
            app.run(sent["run_id"].as_str().unwrap()).await.unwrap()
        };
        assert_eq!(run["requester_name"] == "", on, "{run}");
    }
}

/// Dictations of a reviewed person are cleaned up by a model only so many times a day.
#[tokio::test]
async fn dictation_cleanups_of_a_reviewed_person_have_a_daily_limit() {
    for (review, expected) in [(true, 1), (false, 2)] {
        let (_root, mut app) = crate::runtime_tests::fixture().await;
        settings(&app, review).await;
        let raw: Vec<u8> =
            sqlx::query_scalar("SELECT metadata FROM agents WHERE id='shared_default'")
                .fetch_one(&app.store.agent_pool)
                .await
                .unwrap();
        let mut metadata = app.store.unseal_agent(&raw).unwrap();
        metadata["voice_output"] =
            json!({"enabled":false,"voice":"af_sarah","dictation_cleanup":true});
        metadata["manager_incoming_message"]["limits"] = json!({"tidies_per_day":1});
        sqlx::query("UPDATE agents SET metadata=? WHERE id='shared_default'")
            .bind(app.store.seal_agent(&metadata).unwrap())
            .execute(&app.store.agent_pool)
            .await
            .unwrap();
        let (server, calls) = provider(&mut app, "unused", false).await;
        let sid = session(&app).await;
        for _ in 0..2 {
            let said = "um so do you have a medium size";
            crate::tidy_dictation(&app, &sid, "shared_default", said)
                .await
                .unwrap();
        }
        assert_eq!(calls.lock().await.len(), expected);
        server.abort();
    }
}
