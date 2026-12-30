//! The agent owner's catalog switch through a whole chat: turned off while a tool call waits for
//! approval, before that tool runs, and under a queued run. The tool of an answer already
//! received still runs, no new model call is sent, and the run waits until the switch is on again
//! (`balance_waits_tests.rs`).
use super::*;
use crate::account_catalog::AccountModelsStoreExt;
use crate::model_selection::ModelSelectionStoreExt;
use crate::platform_catalog::PlatformModelsStoreExt;
use crate::plus_tier_moved_tests::{member, owned_agent};
use crate::store::session::FollowupQueueStoreExt;
use axum::routing::post;
use std::collections::{BTreeMap, BTreeSet};
use webagent_access_host_storage::AccessPolicyStore;
use webagent_access_host_storage::AccessRepositoryStore;
use webagent_access_host_storage::CapabilityStore;
use webagent_models::catalog_switch::{OWNER_TEXT, READER_TEXT};

/// Publishes the catalog text model "cloud", adds it to `owner`'s `agent` and makes it the
/// agent's model.
async fn catalog_model(app: &App, owner: &str, agent: &str) {
    use crate::account_catalog::{platform_id, Adoption, Origin, Source};
    use crate::platform_catalog::{Entry, Mutation};
    let cloud = Entry {
        id: "cloud".into(),
        display_name: "Cloud".into(),
        upstream_model: "cloud-model".into(),
        transport: model_selection::Transport::Deepseek,
        capabilities: BTreeSet::from(["text".into()]),
        bridge_client: None,
        bridge_route: None,
        compaction: Default::default(),
        effort: None,
        backups: Vec::new(),
        auto_resume_on_usage_reset: false,
        administrators_only: false,
    };
    let entries = BTreeMap::from([("cloud".into(), cloud)]);
    let store = &app.store;
    store
        .mutate_platform_roster(0, Mutation::Draft { entries }, "admin")
        .await
        .unwrap();
    store
        .platform_credential_set("cloud", 1, Some("catalog-fixture-key"), "admin")
        .await
        .unwrap();
    store
        .mutate_platform_roster(2, Mutation::Publish { rollback: None }, "admin")
        .await
        .unwrap();
    let input = Adoption {
        client_request_id: "cloud-once".into(),
        expected_roster_revision: 0,
        source: Source {
            origin: Origin::Platform,
            entry_id: platform_id("cloud"),
        },
        alias: "Cloud".into(),
    };
    let adopted = store.adopt_byo_source(owner, agent, &input).await.unwrap();
    let mut catalog = store.model_catalog_of(owner).await.unwrap();
    catalog.agent_models.get_mut(agent).unwrap().roles.insert(
        model_selection::ModelRole::Standard,
        model_selection::RoleAssignment::new(adopted["entry_id"].as_str().unwrap()),
    );
    store
        .save_model_catalog(&catalog, catalog.revision)
        .await
        .unwrap();
}

async fn chat(app: &App, agent: &str) -> String {
    let Json(session) = create_session(
        State(app.clone()),
        Json(json!({"client_request_id":uuid(),"agent_id":agent})),
    )
    .await
    .unwrap();
    session["id"].as_str().unwrap().to_owned()
}

async fn execute(app: &App, id: &str, generation: &str) -> Value {
    running(app, id, generation).await;
    execute_fixture_journey(
        app.clone(),
        id.into(),
        generation.into(),
        CancellationToken::new(),
    )
    .await;
    app.run(id).await.unwrap()
}

async fn refusal(app: &App, sid: &str) -> (StatusCode, String) {
    let error = send(
        State(app.clone()),
        Path(sid.to_owned()),
        Json(json!({"client_message_id":uuid(),"text":"hello"})),
    )
    .await
    .expect_err("the message is refused");
    (error.0, error.1.to_string())
}

/// The owner's chat on a catalog model, whose first answer asks for a webhook that now waits for
/// the owner's approval. Every later answer is "Done.".
struct Waiting {
    _root: TempDir,
    app: App,
    /// `app` as the agent's owner.
    mine: App,
    owner: String,
    agent: String,
    sid: String,
    run: Value,
    calls: Arc<std::sync::atomic::AtomicUsize>,
    /// Turns the switch off while the next answer is on its way.
    off_during_call: Arc<std::sync::atomic::AtomicBool>,
    server: tokio::task::JoinHandle<()>,
}

impl Waiting {
    fn sent(&self) -> usize {
        self.calls.load(std::sync::atomic::Ordering::SeqCst)
    }
    async fn switch(&self, on: bool) {
        self.app
            .store
            .set_catalog_models(&self.owner, Some(on))
            .await
            .unwrap();
    }
    fn id(&self) -> &str {
        self.run["id"].as_str().unwrap()
    }
    async fn approve(&self) {
        let approval_id = self.run["pending"]["id"].as_str().unwrap().to_owned();
        let approved = approval(
            State(self.mine.clone()),
            Path(approval_id),
            Json(json!({"client_request_id":uuid(),"decision":"approve"})),
        )
        .await
        .unwrap();
        assert_eq!(approved.0["status"], "queued");
    }
    async fn webhooks(&self) -> usize {
        self.mine.store.list("core_webhook:").await.unwrap().len()
    }
    /// What the notice on the chat's run says to `reader`.
    async fn notice(&self, reader: &str) -> Value {
        self.notice_row(reader).await["error"].clone()
    }
    async fn notice_row(&self, reader: &str) -> Value {
        let mut rows = self.mine.store.chat_snapshot(&self.sid).await.unwrap().0;
        rows.retain(|row| row["role"] == "notice");
        assert_eq!(rows.len(), 1);
        crate::api::chat_sessions::reader_messages(&self.mine, reader, &self.agent, &mut rows)
            .await
            .unwrap();
        rows.remove(0)["content"].clone()
    }
}

/// `user` as a member of `agent`.
async fn reader(app: &App, name: &str, agent: &str) -> String {
    let guest = member(app, name, "free").await;
    app.store
        .set_agent_membership(&guest, agent, access::Relationship::Member, 0)
        .await
        .unwrap();
    guest
}

/// Connects the owner's own model "mine", with "cloud" ahead of it on the agent's list.
async fn own_model(app: &App, owner: &str, agent: &str) {
    use crate::model_selection::{Connection, ModelEntry, Transport};
    let mut catalog = app.store.model_catalog_of(owner).await.unwrap();
    let credential_ref = "credential:mine".to_owned();
    let secret = json!({"api_key":concat!("synthetic-", "own-key")});
    app.store
        .put_model_credential(owner, &credential_ref, &secret)
        .await
        .unwrap();
    let allowed_agents = BTreeSet::from([agent.to_owned()]);
    catalog.connections.insert(
        "mine".into(),
        Connection {
            id: "mine".into(),
            owner_id: owner.into(),
            transport: Transport::Deepseek,
            credential_ref,
            allowed_agents: allowed_agents.clone(),
            revision: 1,
            revoked: false,
        },
    );
    catalog.entries.insert(
        "mine".into(),
        ModelEntry {
            id: "mine".into(),
            owner_id: owner.into(),
            connection_id: "mine".into(),
            upstream_model: "own-model".into(),
            display_name: "Mine".into(),
            capabilities: BTreeSet::from(["text".into()]),
            allowed_agents,
            bridge_clients: Vec::new(),
            bridge_route: None,
            auto_resume_on_usage_reset: false,
            revision: 1,
        },
    );
    let roster = catalog.agent_models.get_mut(agent).unwrap();
    roster.entry_ids.push("mine".into());
    app.store
        .save_model_catalog(&catalog, catalog.revision)
        .await
        .unwrap();
}

async fn waiting() -> Waiting {
    let (root, mut app) = fixture().await;
    let owner = member(&app, "catalog-payer", "free").await;
    app.store
        .set_catalog_models(&owner, Some(true))
        .await
        .unwrap();
    let agent = owned_agent(&app, &owner).await;
    let mut levels = app.store.capability_levels(&agent).await.unwrap();
    for id in ["operator", "member", "visitor"] {
        let mut level = levels.levels[id].clone();
        level.ability_exposure.insert(
            "webhooks".into(),
            crate::access::capabilities::Exposure::Loaded,
        );
        levels = app
            .store
            .save_capability_level(&agent, level, levels.revision)
            .await
            .unwrap();
    }
    catalog_model(&app, &owner, &agent).await;
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = calls.clone();
    let off_during_call = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (off, store, payer) = (off_during_call.clone(), app.store.clone(), owner.clone());
    let mock = Router::new().route(
        "/chat",
        post(move || {
            let call = counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let off = off.load(std::sync::atomic::Ordering::SeqCst);
            let (store, payer) = (store.clone(), payer.clone());
            async move {
                if off {
                    store.set_catalog_models(&payer, Some(false)).await.unwrap();
                }
                let choice = if call == 0 {
                    let arguments = json!({"name":"Orders"}).to_string();
                    json!({"delta":{"tool_calls":[{"index":0,"id":"hook-call",
                        "function":{"name":"register_webhook","arguments":arguments}}]},
                        "finish_reason":"tool_calls"})
                } else {
                    json!({"delta":{"content":"Done."},"finish_reason":"stop"})
                };
                let event = json!({"choices":[choice]});
                (
                    [("content-type", "text/event-stream")],
                    format!("data: {event}\n\ndata: [DONE]\n\n"),
                )
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, mock).await.unwrap();
    });
    app.provider = provider::Provider::for_test(format!("http://{address}/chat"));
    let mut mine = app.clone();
    mine.store = app.store.for_user(&owner).await.unwrap();
    let sid = chat(&mine, &agent).await;
    let _ = session_mode_set(
        State(mine.clone()),
        Path(sid.clone()),
        Json(SessionModeBody {
            mode: "ask".into(),
            expected_revision: Some(
                session_mode(&mine, &sid).await.unwrap()["revision"]
                    .as_u64()
                    .unwrap(),
            ),
            confirm_write: true,
        }),
    )
    .await
    .unwrap();
    let id = queued(&mine, &sid).await;
    let run = execute(&mine, &id, "first").await;
    assert_eq!(run["status"], "waiting_approval", "{}", run["error"]);
    let waiting = Waiting {
        _root: root,
        app,
        mine,
        owner,
        agent,
        sid,
        run,
        calls,
        off_during_call,
        server,
    };
    assert_eq!(waiting.sent(), 1);
    waiting
}

#[tokio::test]
async fn an_approved_tool_runs_and_only_the_next_model_call_is_refused() {
    let w = waiting().await;
    let (app, mine, owner, agent) = (&w.app, &w.mine, &w.owner, &w.agent);
    // Off while the approval is open: the approval still counts, and a new process (another
    // generation) runs the tool, then sends nothing more.
    w.switch(false).await;
    let live = app.store.live_access(owner, agent).await.unwrap();
    assert!(!live.owner_catalog.allowed);
    assert_eq!(
        w.run["pending"]["access_revision"],
        json!(live.revision),
        "the switch leaves the rights of a running tool alone"
    );
    assert!(mine.run_model_authorized(&w.run).await);
    w.approve().await;
    let paused = execute(mine, w.id(), "second").await;
    assert_eq!((w.webhooks().await, w.sent()), (1, 1));
    assert_eq!(paused["status"], "paused");
    assert_eq!(paused["error"], READER_TEXT);
    assert_eq!(paused["provider_recovery"]["safe_to_resume"], true);

    // The notice names the plan to the agent's owner alone.
    let guest = reader(app, "catalog-reader", agent).await;
    assert_eq!(w.notice(owner).await, OWNER_TEXT);
    assert_eq!(w.notice(&guest).await, READER_TEXT);
    let public = webagent_run_presentation::public_run(&paused);
    assert_eq!(public["error"], READER_TEXT);
    let mut rows = vec![public.clone()];
    crate::shared_projection::runs(mine, &mut rows)
        .await
        .unwrap();
    assert_eq!(rows[0]["error"], OWNER_TEXT);
    let mut watching = mine.clone();
    watching.chat_actor = Some(guest.clone());
    let mut rows = vec![public];
    crate::shared_projection::runs(&watching, &mut rows)
        .await
        .unwrap();
    assert!(rows[0]["error"].is_null());

    // A message in this chat is refused too, and the run goes on waiting.
    let refused = (StatusCode::CONFLICT, OWNER_TEXT.to_owned());
    assert_eq!(refusal(mine, &w.sid).await, refused);
    let kept = mine.run(w.id()).await.unwrap();
    assert_eq!(kept["status"], "paused");
    assert_eq!(kept["balance_wait"], paused["balance_wait"]);
    assert!(kept.get("superseded_by_message").is_none());

    // A new message is refused before it is saved, with the text for who sends it. An
    // automation's message takes the same path and gets the same text.
    let next = chat(mine, agent).await;
    assert_eq!(refusal(mine, &next).await, refused);
    let body = json!({"client_message_id":uuid(),"text":"from an automation"});
    let error = crate::api::chat::prepare_message(mine, &next, &body, None)
        .await
        .err()
        .unwrap();
    assert_eq!(error.1, OWNER_TEXT);
    let mut theirs = app.clone();
    theirs.store = app.store.for_user(&guest).await.unwrap();
    let their_chat = chat(&theirs, agent).await;
    let refused = (StatusCode::CONFLICT, READER_TEXT.to_owned());
    assert_eq!(refusal(&theirs, &their_chat).await, refused);

    // Off again between the message and its first call: the queued run sends nothing.
    w.switch(true).await;
    let waiting = queued(mine, &next).await;
    w.switch(false).await;
    let paused = execute(mine, &waiting, "third").await;
    assert_eq!(w.sent(), 1);
    assert_eq!(
        (&paused["status"], &paused["error"]),
        (&json!("paused"), &json!(READER_TEXT))
    );

    // With catalog models back, the same chat answers.
    w.switch(true).await;
    let last = chat(mine, agent).await;
    let answered = queued(mine, &last).await;
    let answered = execute(mine, &answered, "fourth").await;
    assert_eq!(answered["status"], "completed", "{}", answered["error"]);
    assert!(w.sent() > 1);
    w.server.abort();
}

/// Resume of a run that stopped with an approved tool still to run: the tool runs, and only the
/// model call after it is refused. Resuming that one is refused at once.
#[tokio::test]
async fn resuming_a_stopped_run_still_finishes_its_received_tools() {
    let w = waiting().await;
    w.approve().await;
    w.switch(false).await;
    let mut run = w.mine.run(w.id()).await.unwrap();
    assert_eq!(run["phase"], "tools");
    let plan = run["selection_plan"].clone();
    run["status"] = json!("stopped");
    run["error"] = json!("Stopped by global shutoff");
    w.mine.save(&mut run).await.unwrap();
    let resume = || {
        command(
            State(w.mine.clone()),
            Path((w.id().to_owned(), "resume".into())),
            Json(json!({"client_request_id":uuid()})),
        )
    };
    let Json(resumed) = resume().await.unwrap();
    assert_eq!(resumed["status"], "queued");
    assert_eq!(
        w.mine.run(w.id()).await.unwrap()["selection_plan"],
        plan,
        "the run keeps the plan it had"
    );
    let stopped = execute(&w.mine, w.id(), "second").await;
    assert_eq!((w.webhooks().await, w.sent()), (1, 1));
    assert_eq!(
        (&stopped["status"], &stopped["error"]),
        (&json!("paused"), &json!(READER_TEXT))
    );
    let error = resume().await.unwrap_err();
    assert_eq!(
        (error.0, error.1),
        (StatusCode::CONFLICT, OWNER_TEXT.into())
    );
    w.switch(true).await;
    let _ = resume().await.unwrap();
    let answered = execute(&w.mine, w.id(), "third").await;
    assert_eq!(answered["status"], "completed", "{}", answered["error"]);
    w.server.abort();
}

/// What background work reports to a chat whose agent has no model left: the chat keeps the text
/// once, with the reason no reply comes, and the agent reads it in its next run. While a run of
/// the chat can still go on the report waits for it, so that run reads it.
#[tokio::test]
async fn a_background_notice_of_a_blocked_agent_is_kept_in_the_chat() {
    let w = waiting().await;
    let mine = &w.mine;
    let sid = chat(mine, &w.agent).await;
    w.switch(false).await;
    let record = json!({"source":"tool","title":"python","status":"completed","task_id":"t",
        "reply":"forty-two"});
    mine.engine()
        .stage_background_notice(&sid, "tool:t", record)
        .await
        .unwrap();
    for _ in 0..2 {
        crate::followup_queue::scheduler_tick(mine).await.unwrap();
        let staged = mine.store.list("background_notice:").await.unwrap();
        assert!(staged.is_empty());
        let queue = mine.store.followup_queue(&sid).await.unwrap();
        let entries = queue["entries"].as_array().unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0]["status"], "delivered");
        let row = &entries[0]["platform_notice"]["notices"][0];
        assert_eq!(row["reason"], READER_TEXT);
    }
    assert!(mine.store.followup_last_run(&sid).await.unwrap().is_none());
    let context = json!(mine.store.context(&sid).await.unwrap()).to_string();
    assert!(context.contains("forty-two"));
    // A run waits for approval in the owner's other chat: the notice stays staged for it.
    let record = json!({"source":"tool","title":"python","status":"completed","task_id":"u",
        "reply":"forty-three"});
    mine.engine()
        .stage_background_notice(&w.sid, "tool:u", record)
        .await
        .unwrap();
    let seen = || async {
        let rows = json!(mine.store.chat_snapshot(&w.sid).await.unwrap().0).to_string();
        let context = json!(mine.store.context(&w.sid).await.unwrap()).to_string();
        let staged = mine.store.list("background_notice:").await.unwrap();
        (
            rows.matches("forty-three").count() > 0,
            context.matches("forty-three").count(),
            staged.len(),
        )
    };
    for _ in 0..2 {
        crate::followup_queue::scheduler_tick(mine).await.unwrap();
        assert_eq!(seen().await, (false, 0, 1));
    }
    assert_eq!(w.sent(), 1);
    // With catalog models back it joins the run, whose next model call reads it once.
    w.switch(true).await;
    w.approve().await;
    crate::followup_queue::scheduler_tick(mine).await.unwrap();
    let answered = execute(mine, w.id(), "second").await;
    assert_eq!(answered["status"], "completed", "{}", answered["error"]);
    assert_eq!(seen().await, (true, 1, 0));
    w.server.abort();
}

/// The same for a run that never goes on: once it has ended, the report it kept back is stored
/// for the chat's next run.
#[tokio::test]
async fn a_background_notice_waits_for_a_blocked_run_only_until_it_ends() {
    let w = waiting().await;
    let mine = &w.mine;
    w.switch(false).await;
    let record = json!({"source":"tool","title":"python","status":"completed","task_id":"v",
        "reply":"forty-four"});
    mine.engine()
        .stage_background_notice(&w.sid, "tool:v", record)
        .await
        .unwrap();
    crate::followup_queue::scheduler_tick(mine).await.unwrap();
    let staged = mine.store.list("background_notice:").await.unwrap();
    assert_eq!(staged.len(), 1);
    let _ = command(
        State(mine.clone()),
        Path((w.id().to_owned(), "cancel".into())),
        Json(json!({"client_request_id":uuid()})),
    )
    .await
    .unwrap();
    assert_eq!(mine.run(w.id()).await.unwrap()["status"], "cancelled");
    crate::followup_queue::scheduler_tick(mine).await.unwrap();
    let staged = mine.store.list("background_notice:").await.unwrap();
    assert!(staged.is_empty());
    let context = json!(mine.store.context(&w.sid).await.unwrap()).to_string();
    assert_eq!(context.matches("forty-four").count(), 1);
    assert_eq!(w.sent(), 1);
    w.server.abort();
}

/// A run paused at the daily limit whose agent has no model left the next day: it waits for its
/// payer from then on, instead of being resumed again every hour.
#[tokio::test]
async fn a_limited_run_of_a_blocked_agent_is_tried_once() {
    use webagent_engine::due::{passed, set, LIMIT_RESUME};
    let w = waiting().await;
    let mine = &w.mine;
    let sid = chat(mine, &w.agent).await;
    let id = queued(mine, &sid).await;
    let mut run = mine.run(&id).await.unwrap();
    run["status"] = json!("paused");
    run["error"] = json!("Daily usage limit reached: it resets at 00:00 UTC.");
    mine.save_override(&mut run).await.unwrap();
    w.switch(false).await;
    let pool = &mine.store.app_pool;
    let at = crate::now();
    set(pool, &w.owner, LIMIT_RESUME, Some(at)).await.unwrap();
    let resumed = crate::access_jobs::resume_limited_runs(&w.app, at).await;
    assert_eq!(resumed.unwrap(), 0);
    let run = mine.run(&id).await.unwrap();
    assert_eq!(
        (&run["status"], &run["error"]),
        (&json!("paused"), &json!(READER_TEXT))
    );
    assert!(run["limit_wait"].is_null() && run["balance_wait"]["wait"].is_u64());
    let due = passed(pool, LIMIT_RESUME, u64::MAX / 2).await.unwrap();
    assert!(due.is_empty());
    w.server.abort();
}

/// A due automation of a blocked agent, through its real admission: it ends without naming the
/// reason, also to the owner who pays, and leaves no chat behind; with catalog models back the same one starts its run.
#[tokio::test]
async fn a_due_automation_of_a_blocked_agent_ends_without_the_reason() {
    use crate::modules::{admit_current, Admitted};
    let w = waiting().await;
    let (mine, agent) = (&w.mine, &w.agent);
    let mut levels = mine.store.capability_levels(agent).await.unwrap();
    for id in ["operator", "member", "visitor"] {
        let mut level = levels.levels[id].clone();
        level.ability_exposure.insert(
            "automation".into(),
            crate::access::capabilities::Exposure::Loaded,
        );
        levels = mine
            .store
            .save_capability_level(agent, level, levels.revision)
            .await
            .unwrap();
    }
    let grants = mine.store.agent_ability_permissions(agent).await.unwrap();
    let mut permissions: BTreeMap<String, access::Permission> =
        serde_json::from_value(grants["ability_permissions"].clone()).unwrap();
    permissions.insert("automation".into(), access::Permission::Auto);
    mine.store
        .set_agent_ability_permissions(agent, grants["revision"].as_u64().unwrap(), permissions)
        .await
        .unwrap();
    let due = json!({"occurrence_id":"job:1:1","automation_id":"job","revision":1,"attempt":0,
        "agent_id":agent,"prompt":"Say hello","destination":{"kind":"new_session"}});
    let admit = || {
        let definition = Value::Null;
        let due = due.clone();
        async move {
            let receipt = "receipt:module:automation:job".to_owned();
            admit_current(
                mine,
                "automation",
                "generation",
                &due,
                &definition,
                receipt,
                Value::Null,
            )
            .await
            .unwrap()
        }
    };
    let chats = || async { mine.store.list("session:").await.unwrap().len() };
    let before = chats().await;
    w.switch(false).await;
    let Admitted::Refused { ended, reason } = admit().await else {
        panic!("admitted without a model");
    };
    assert_eq!((ended, reason.as_str()), (false, READER_TEXT));
    assert_eq!(chats().await, before);
    w.switch(true).await;
    assert!(matches!(admit().await, Admitted::Run(_)));
    assert_eq!(chats().await, before + 1);
    w.server.abort();
}

/// A side call whose answer arrives after the switch went off keeps the answer; the next one is
/// refused and sends nothing.
#[tokio::test]
async fn a_side_call_keeps_the_answer_it_already_paid_for() {
    let w = waiting().await;
    let role = model_selection::ModelRole::Standard;
    let input = || vec![json!({"role":"user","content":"hello"})];
    let engine = w.mine.engine();
    let run = engine.lane_run(&w.sid, role).await.unwrap();
    w.off_during_call
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let answer = engine
        .lane_answer(&run, input(), "Answer briefly.")
        .await
        .unwrap();
    assert_eq!((answer.as_str(), w.sent()), ("Done.", 2));
    let again = engine.lane_answer(&run, input(), "Answer briefly.").await;
    assert!(format!("{:?}", again.unwrap_err()).contains(OWNER_TEXT));
    assert_eq!(w.sent(), 2);
    w.server.abort();
}

/// The composer lists what a message would run on: the refused entry goes, the owner's own model
/// stays under its own name, and a chat that had picked the refused one answers with it.
#[tokio::test]
async fn a_chat_that_picked_a_refused_model_uses_the_owners_own() {
    let w = waiting().await;
    let (mine, agent) = (&w.mine, &w.agent);
    own_model(mine, &w.owner, agent).await;
    let sid = chat(mine, agent).await;
    let shown = || async {
        let Json(controls) = chat_controls_get(State(mine.clone()), Path(sid.clone()))
            .await
            .unwrap();
        controls["models"]
            .as_array()
            .unwrap()
            .iter()
            .map(|model| (model["entry_id"].clone(), model["model"].clone()))
            .collect::<Vec<_>>()
    };
    let before = shown().await;
    let models: Vec<_> = before.iter().map(|(_, model)| model.clone()).collect();
    assert_eq!(
        models,
        ["cloud-model", "cloud-model", "own-model"].map(Value::from)
    );
    let picked = before[1].0.as_str().unwrap().to_owned();
    let _ = chat_model_set(
        State(mine.clone()),
        Path(sid.clone()),
        Json(ChatModelBody {
            entry_id: Some(picked.clone()),
            expected_revision: 0,
            client_request_id: uuid(),
            effort: None,
        }),
    )
    .await
    .unwrap();
    w.switch(false).await;
    let own = (json!("mine"), json!("own-model"));
    assert_eq!(shown().await, [(Value::Null, json!("own-model")), own]);
    let id = queued(mine, &sid).await;
    let run = mine.run(&id).await.unwrap();
    let plan = &run["selection_plan"];
    assert_eq!(plan["custom_entry_id"], json!(picked), "the pick stays");
    assert_eq!(plan["candidates"].as_array().unwrap().len(), 1);
    assert_eq!(plan["candidates"][0]["entry_id"], "mine");
    assert_eq!(
        run["compaction_selection_plan"]["candidates"][0]["entry_id"],
        "mine"
    );
    w.server.abort();
}

#[path = "balance_waits_tests.rs"]
mod balance_waits;
