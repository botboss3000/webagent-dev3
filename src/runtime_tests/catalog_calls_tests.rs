//! Every call to a Model catalog model leaves one record, with the agent's owner as its payer,
//! through whole chats; and a source check that finds a model call sent past the record.
use super::*;
use crate::account_catalog::{platform_id, AccountModelsStoreExt, Adoption, Origin, Source};
use crate::model_selection::{ModelRole, ModelSelectionStoreExt, RoleAssignment, Transport};
use crate::platform_catalog::{Entry, Mutation, PlatformModelsStoreExt};
use crate::plus_tier_moved_tests::{member, owned_agent};
use axum::routing::post;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path as FilePath, PathBuf};
use std::sync::atomic::AtomicUsize;
use webagent_access_host_storage::{AccessRepositoryStore, CapabilityStore};
use webagent_chat_host_storage::TaskListStore;
use webagent_models::transport::Recorder;
use webagent_usage::catalog_calls::{unread, Outcome, Row, DRAIN_LIMIT};

/// Text of a message, a reply and a tool's arguments that no record may hold.
const MARKER: &str = "marker-7f3a";

/// The fake provider: counts the chat calls, holds one open and answers the others.
struct Script {
    calls: AtomicUsize,
    /// The chat call (0 is the first) that sends some text and then never ends.
    hold: AtomicUsize,
    held: tokio::sync::Notify,
    /// The first chat answer asks for a webhook.
    asks_tool: bool,
    /// Whether decision answers are usable.
    decides: bool,
}

impl Script {
    fn new(asks_tool: bool, decides: bool) -> Arc<Self> {
        Arc::new(Self {
            calls: AtomicUsize::new(0),
            hold: AtomicUsize::new(usize::MAX),
            held: tokio::sync::Notify::new(),
            asks_tool,
            decides,
        })
    }

    /// Answers a chat request, or a picture request (one with a plain prompt).
    async fn answer(self: Arc<Self>, body: Value) -> axum::response::Response {
        use axum::response::IntoResponse;
        if body["prompt"].is_string() {
            let picture = "iVBORw0KGgpmaXh0dXJl";
            let usage = json!({"input_tokens":12,"output_tokens":900});
            return Json(json!({"data":[{"b64_json":picture}],"usage":usage})).into_response();
        }
        let call = self.calls.fetch_add(1, Ordering::SeqCst);
        let text = |text: &str| json!({"choices":[{"delta":{"content":text}}]});
        if call == self.hold.load(Ordering::SeqCst) {
            self.held.notify_one();
            let part = format!("data: {}\n\n", text("Half an answer"));
            let part = futures_util::stream::once(async { Ok::<_, Infallible>(part) });
            return (
                [("content-type", "text/event-stream")],
                Body::from_stream(part.chain(futures_util::stream::pending())),
            )
                .into_response();
        }
        let choice = if self.asks_tool && call == 0 {
            let arguments = json!({"name":MARKER}).to_string();
            json!({"delta":{"tool_calls":[{"index":0,"id":"hook-call",
                "function":{"name":"register_webhook","arguments":arguments}}]},
                "finish_reason":"tool_calls"})
        } else {
            let content = format!("Done. {MARKER}");
            json!({"delta":{"content":content},"finish_reason":"stop"})
        };
        let event = json!({"choices":[choice],
            "usage":{"prompt_tokens":1000,"completion_tokens":20,
                "prompt_tokens_details":{"cached_tokens":400}}});
        (
            [("content-type", "text/event-stream")],
            format!("data: {event}\n\ndata: [DONE]\n\n"),
        )
            .into_response()
    }

    /// Answers a decision request with the first option of every question.
    fn decide(&self, body: &Value) -> Value {
        if !self.decides {
            return json!({"answers":{},"usage":{"input_tokens":30,"output_tokens":1}});
        }
        let questions = body["questions"].as_object().unwrap();
        let answers: serde_json::Map<String, Value> = questions
            .iter()
            .map(|(name, question)| {
                let first = question["criteria"]
                    .as_object()
                    .unwrap()
                    .keys()
                    .next()
                    .unwrap();
                (name.clone(), json!({"choice":first,"confidence":0.9}))
            })
            .collect();
        json!({"answers":answers,"usage":{"input_tokens":30,"output_tokens":1}})
    }
}

/// Serves `script` and points `app` at it, with its records kept in memory.
async fn serve(app: &mut App, script: &Arc<Script>) -> tokio::task::JoinHandle<()> {
    let (chat, decide) = (script.clone(), script.clone());
    let mock = Router::new()
        .route(
            "/chat",
            post(move |Json(body): Json<Value>| chat.clone().answer(body)),
        )
        .route(
            "/chat/v1/systemone",
            post(move |Json(body): Json<Value>| {
                let decide = decide.clone();
                async move { Json(decide.decide(&body)) }
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    app.provider = provider::Provider::for_test(format!("http://{address}/chat"));
    tokio::spawn(async move {
        axum::serve(listener, mock).await.unwrap();
    })
}

/// Publishes three catalog models (chat, decisions and pictures), adds them to `owner`'s `agent`
/// and gives them every role. Returns the agent's own id of each.
pub(crate) async fn catalog_models(
    app: &App,
    owner: &str,
    agent: &str,
) -> BTreeMap<&'static str, String> {
    let entry = |id: &str, transport, capability: &str| Entry {
        id: id.into(),
        display_name: id.into(),
        upstream_model: format!("{id}-model"),
        transport,
        capabilities: BTreeSet::from([capability.into()]),
        bridge_client: None,
        bridge_route: None,
        compaction: Default::default(),
        effort: None,
        backups: Vec::new(),
        auto_resume_on_usage_reset: false,
        administrators_only: false,
    };
    let entries = BTreeMap::from([
        ("cloud".into(), entry("cloud", Transport::DEEPSEEK, "text")),
        (
            "judge".into(),
            entry("judge", Transport::Typesafe, "decision"),
        ),
        (
            "painter".into(),
            entry("painter", Transport::OPENROUTER, "image"),
        ),
    ]);
    let store = &app.store;
    store
        .mutate_platform_roster(0, Mutation::Draft { entries }, "admin")
        .await
        .unwrap();
    let ids = ["cloud", "judge", "painter"];
    for (revision, id) in (1..).zip(ids) {
        store
            .platform_credential_set(id, revision, Some("catalog-fixture-key"), "admin")
            .await
            .unwrap();
    }
    store
        .mutate_platform_roster(4, Mutation::Publish { rollback: None }, "admin")
        .await
        .unwrap();
    let mut adopted = BTreeMap::new();
    for id in ids {
        let catalog = store.model_catalog_of(owner).await.unwrap();
        let input = Adoption {
            client_request_id: format!("{id}-once"),
            expected_roster_revision: catalog
                .agent_models
                .get(agent)
                .map_or(0, |roster| roster.revision),
            source: Source {
                origin: Origin::Platform,
                entry_id: platform_id(id),
            },
            alias: id.into(),
        };
        let saved = store.adopt_byo_source(owner, agent, &input).await.unwrap();
        adopted.insert(id, saved["entry_id"].as_str().unwrap().to_owned());
    }
    let mut catalog = store.model_catalog_of(owner).await.unwrap();
    let roles = &mut catalog.agent_models.get_mut(agent).unwrap().roles;
    for (id, served) in [
        (
            "cloud",
            &[
                ModelRole::Standard,
                ModelRole::SystemDefault,
                ModelRole::Helper,
                ModelRole::Compaction,
                ModelRole::SessionNaming,
                ModelRole::RunStatus,
                ModelRole::Manager,
            ][..],
        ),
        ("judge", &[ModelRole::DecisionDefault][..]),
        ("painter", &[ModelRole::Image][..]),
    ] {
        for role in served {
            roles.insert(*role, RoleAssignment::new(&adopted[id]));
        }
    }
    store
        .save_model_catalog(&catalog, catalog.revision)
        .await
        .unwrap();
    adopted
}

/// An agent whose owner pays for catalog models, and a member who chats with it.
struct Desk {
    _root: TempDir,
    app: App,
    /// `app` as the agent's owner.
    mine: App,
    /// `app` as the member.
    theirs: App,
    owner: String,
    guest: String,
    agent: String,
    /// The agent's own ids of the catalog models.
    models: BTreeMap<&'static str, String>,
    script: Arc<Script>,
    server: tokio::task::JoinHandle<()>,
}

impl Drop for Desk {
    fn drop(&mut self) {
        self.server.abort();
    }
}

async fn desk(script: Arc<Script>) -> Desk {
    let (root, mut app) = fixture().await;
    let owner = member(&app, "record-payer", "free").await;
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
    let models = catalog_models(&app, &owner, &agent).await;
    let guest = member(&app, "record-guest", "free").await;
    app.store
        .set_agent_membership(&guest, &agent, access::Relationship::Member, 0)
        .await
        .unwrap();
    let server = serve(&mut app, &script).await;
    let (mut mine, mut theirs) = (app.clone(), app.clone());
    mine.store = app.store.for_user(&owner).await.unwrap();
    theirs.store = app.store.for_user(&guest).await.unwrap();
    Desk {
        _root: root,
        app,
        mine,
        theirs,
        owner,
        guest,
        agent,
        models,
        script,
        server,
    }
}

impl Desk {
    fn rows(&self) -> Vec<Row> {
        self.app.provider.recorder().unwrap().rows()
    }

    /// What each record says a call was for and how it ended, in the order the calls ended.
    fn kinds(&self) -> Vec<(&'static str, Outcome)> {
        ends(&self.rows())
    }

    async fn chat(&self, app: &App) -> String {
        let body = json!({"client_request_id":uuid(),"agent_id":self.agent});
        let Json(session) = create_session(State(app.clone()), Json(body))
            .await
            .unwrap();
        session["id"].as_str().unwrap().to_owned()
    }

    /// Starts the member's run in chat `sid`, with chat call `hold` held open, and returns it
    /// once that call is open.
    async fn held(&self, sid: &str, hold: usize) -> Held {
        self.script.hold.store(hold, Ordering::SeqCst);
        let id = queued(&self.theirs, sid).await;
        held(&self.theirs, &self.script, id).await
    }
}

fn ends(rows: &[Row]) -> Vec<(&'static str, Outcome)> {
    rows.iter().map(|row| (row.kind, row.outcome)).collect()
}

/// A run whose model call is open.
struct Held {
    app: App,
    id: String,
    cancel: CancellationToken,
    step: tokio::task::JoinHandle<Result<()>>,
}

async fn held(app: &App, script: &Script, id: String) -> Held {
    running(app, &id, "held").await;
    let cancel = CancellationToken::new();
    app.active.lock().await.insert(id.clone(), cancel.clone());
    let step = tokio::spawn(execute_run(
        app.clone(),
        id.clone(),
        "held".into(),
        cancel.clone(),
    ));
    let opened = tokio::time::timeout(TEST_TIMEOUT, script.held.notified()).await;
    if opened.is_err() {
        panic!("no call was held: {}", app.run(&id).await.unwrap());
    }
    Held {
        app: app.clone(),
        id,
        cancel,
        step,
    }
}

impl Held {
    /// Presses Stop and waits for the run to end.
    async fn stop(self) {
        let stopped = command(
            State(self.app.clone()),
            Path((self.id.clone(), "cancel".into())),
            Json(json!({"client_request_id":uuid()})),
        );
        let _ = tokio::time::timeout(TEST_TIMEOUT, stopped)
            .await
            .unwrap()
            .unwrap();
        self.end().await;
    }

    async fn end(self) {
        tokio::time::timeout(TEST_TIMEOUT, self.step)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
    }
}

#[tokio::test]
async fn a_members_calls_are_recorded_for_the_agents_owner() {
    let d = desk(Script::new(false, true)).await;
    let sid = d.chat(&d.theirs).await;
    let id = queued(&d.theirs, &sid).await;
    running(&d.theirs, &id, "first").await;
    execute_fixture_journey(
        d.theirs.clone(),
        id.clone(),
        "first".into(),
        CancellationToken::new(),
    )
    .await;
    let run = d.theirs.run(&id).await.unwrap();
    assert_eq!(run["status"], "completed", "{}", run["error"]);
    let rows = d.rows();
    let row = rows.iter().find(|row| row.kind == "reply").unwrap();
    assert_eq!(row.outcome, Outcome::Completed);
    assert_eq!(
        (&row.owner, &row.agent, &row.requester),
        (&d.owner, &d.agent, &d.guest)
    );
    assert_eq!(
        (row.entry_id.as_str(), row.model.as_str(), row.billable),
        ("cloud", "cloud-model", false)
    );
    let counts = &row.counts;
    assert_eq!(
        (counts.input, counts.cached_input, counts.output),
        (1000, 400, 20)
    );
    assert!(!counts.estimated);
    assert!(rows.iter().all(|row| row.owner == d.owner));

    // Side calls, by the role each one's model is chosen for.
    let engine = d.theirs.engine();
    for (role, kind) in [
        (ModelRole::Standard, "helper"),
        (ModelRole::Helper, "helper"),
        (ModelRole::Compaction, "summary"),
        (ModelRole::SessionNaming, "naming"),
        (ModelRole::RunStatus, "status"),
        (ModelRole::Manager, "safety_check"),
    ] {
        let before = d.rows().len();
        let lane = engine.lane_run(&sid, role).await.unwrap();
        let input = vec![json!({"role":"user","content":"hello"})];
        engine
            .lane_answer(&lane, input, "Answer briefly.")
            .await
            .unwrap();
        let rows = d.rows();
        assert_eq!(rows.len(), before + 1, "{role:?}");
        let row = rows.last().unwrap();
        assert_eq!((row.kind, row.outcome), (kind, Outcome::Completed));
        assert_eq!((&row.owner, &row.requester), (&d.owner, &d.guest));
    }

    // While billing is connected and charges, each call is marked for it, and still belongs to the
    // agent's owner. Switched off again, it is not.
    for (on, state) in [(1, "charging"), (1, "waiting"), (0, "charging")] {
        sqlx::query(
            "UPDATE billing_link SET switched_on=?,first_connected_at=1,state=? WHERE id=1",
        )
        .bind(on)
        .bind(state)
        .execute(&d.app.store.app_pool)
        .await
        .unwrap();
        let lane = engine.lane_run(&sid, ModelRole::Standard).await.unwrap();
        let input = vec![json!({"role":"user","content":"hello"})];
        engine
            .lane_answer(&lane, input, "Answer briefly.")
            .await
            .unwrap();
        let rows = d.rows();
        let row = rows.last().unwrap();
        assert_eq!(row.billable, on == 1 && state == "charging", "{on} {state}");
        assert_eq!((&row.owner, &row.requester), (&d.owner, &d.guest));
    }

    // The critical tool guard's question, to a decision model and to a text model.
    for (model, entry) in [("judge", "judge"), ("cloud", "cloud")] {
        let before = d.rows().len();
        engine
            .guard_probe(
                &sid,
                &d.models[model],
                "register_webhook",
                &json!({"name":"Orders"}),
                vec![],
            )
            .await
            .unwrap();
        let rows = d.rows();
        assert!(rows.len() > before, "{model}");
        for row in &rows[before..] {
            assert_eq!((row.kind, row.entry_id.as_str()), ("safety_check", entry));
            assert_eq!(row.owner, d.owner);
        }
    }

    // A picture.
    let lane = engine.lane_run(&sid, ModelRole::Image).await.unwrap();
    let (selection, tokens) = engine.lane_selection(&lane).await.unwrap();
    d.theirs
        .provider
        .generate_image(
            &selection,
            &tokens,
            "A cat",
            false,
            &sid,
            CancellationToken::new(),
        )
        .await
        .unwrap();
    let rows = d.rows();
    let row = rows.last().unwrap();
    assert_eq!((row.kind, row.entry_id.as_str()), ("image", "painter"));
    assert_eq!((row.counts.input, row.counts.output), (12, 900));
    assert_eq!((&row.owner, &row.requester), (&d.owner, &d.guest));
}

#[tokio::test]
async fn a_reply_cut_off_by_its_reader_is_stopped_and_one_cut_off_by_a_restart_failed() {
    let d = desk(Script::new(false, true)).await;
    let sid = d.chat(&d.theirs).await;
    d.held(&sid, 0).await.stop().await;
    assert_eq!(d.kinds(), [("reply", Outcome::Stopped)]);
    let counts = d.rows()[0].counts.clone();
    assert!(counts.estimated && counts.input > 0 && counts.output > 0);

    // A message sent now replaces the open call, and the run goes on with another one.
    let sid = d.chat(&d.theirs).await;
    let run = d.held(&sid, 1).await;
    let entry = json!({"id":"forced","message_id":"user:forced","session_id":sid,
        "agent_id":d.agent,"revision":0,"choice":"steer","status":"pending",
        "review_status":"acceptable","content":"switch topic","context_content":"switch topic",
        "attachments":[]});
    {
        use crate::store::session::FollowupQueueStoreExt;
        let store = &d.theirs.store;
        store
            .followup_submit(&sid, entry, vec![], "forced", "digest", &json!({}))
            .await
            .unwrap();
        store
            .followup_choice(&sid, Some("forced"), 0, "now", &json!({"choice":"now"}))
            .await
            .unwrap();
    }
    run.end().await;
    assert_eq!(
        d.kinds()[1..3],
        [("reply", Outcome::Stopped), ("reply", Outcome::Completed)]
    );

    // The process ends: nobody asked for that.
    let before = d.rows().len();
    let calls = d.script.calls.load(Ordering::SeqCst);
    let sid = d.chat(&d.theirs).await;
    let run = d.held(&sid, calls).await;
    d.app.stop.cancel();
    run.cancel.cancel();
    run.end().await;
    assert_eq!(d.kinds()[before..], [("reply", Outcome::Failed)]);
}

/// A Stop that was reviewed and continued is over: what cuts off the run's next reply is not that
/// Stop. Nor is it a person's Stop when the process ends at the same time.
#[tokio::test]
async fn a_reply_after_a_continued_stop_or_under_a_shutdown_is_failed() {
    let d = desk(Script::new(false, true)).await;
    let sid = d.chat(&d.theirs).await;
    let id = queued(&d.theirs, &sid).await;
    let mut run = d.theirs.run(&id).await.unwrap();
    let call = json!({"type":"function_call","call_id":"effect-call","name":"file_write",
        "arguments":"{\"path\":\"effect.txt\",\"content\":\"content\"}"});
    run["phase"] = json!("tools");
    run["calls"] = json!([call]);
    run["input"].as_array_mut().unwrap().push(call);
    run["pending"] = json!({"id":"effect-approval","name":"file_write",
        "call_id":"effect-call","state":"executing","decision":"consumed"});
    workflow::record(
        &mut run,
        &workflow::Policy::resolve(None).unwrap(),
        &checkpoint_pre_tool("file_write"),
        workflow::Decision::Pass,
    )
    .unwrap();
    d.theirs.save(&mut run).await.unwrap();
    for (action, body, status) in [
        ("cancel", json!({}), "recovery"),
        (
            "recovery",
            json!({"decision":"accept","output":"done"}),
            "queued",
        ),
    ] {
        let mut body = body;
        body["client_request_id"] = json!(uuid());
        let path = Path((id.clone(), action.into()));
        let _ = command(State(d.theirs.clone()), path, Json(body))
            .await
            .unwrap();
        let run = d.theirs.run(&id).await.unwrap();
        assert_eq!(run["status"], status);
        assert_eq!(run["stopped_by"] == "user", action == "cancel");
    }
    d.script.hold.store(0, Ordering::SeqCst);
    // Cut off without anybody's Stop, as by a lost lease.
    let run = held(&d.theirs, &d.script, id).await;
    run.cancel.cancel();
    run.end().await;
    assert_eq!(d.kinds(), [("reply", Outcome::Failed)]);

    let sid = d.chat(&d.theirs).await;
    let run = d.held(&sid, 1).await;
    d.app.stop.cancel();
    run.stop().await;
    assert_eq!(d.kinds()[1..], [("reply", Outcome::Failed)]);
}

/// The status question is not the reply the reader stops: it stays a failed call, and so does a
/// decision model's answer that cannot be used.
#[tokio::test]
async fn a_status_question_cut_off_by_stop_is_failed() {
    let d = desk(Script::new(false, false)).await;
    let mut runtime: Value =
        serde_json::from_slice(&std::fs::read(&d.app.runtime_path).unwrap()).unwrap();
    runtime["workflow"]["modules"] = json!({"publication":["closing_status"]});
    std::fs::write(&d.app.runtime_path, serde_json::to_vec(&runtime).unwrap()).unwrap();
    let sid = d.chat(&d.theirs).await;
    let list = json!({"revision":1,"next_section":1,"sections":[{"id":"s1","title":"Release",
        "origin":"user","status":"open","steps":[{"id":"s1.1","label":"Run the checks",
        "status":"in_progress"}],"next_step":1}]});
    d.theirs
        .store
        .task_list_user_write(&sid, "seed", 0, &list, &json!(["s1 added"]), &json!({}))
        .await
        .unwrap();
    d.held(&sid, 1).await.stop().await;
    assert_eq!(
        d.kinds(),
        [
            ("reply", Outcome::Completed),
            ("decision", Outcome::Failed),
            ("status", Outcome::Failed)
        ]
    );
    let judged = d.rows()[1].clone();
    assert_eq!(
        (judged.entry_id.as_str(), judged.counts.input),
        ("judge", 30)
    );
}

/// A history summary, finished and stopped, on the installation's default agent, whose limits
/// the shared fixtures set.
#[tokio::test]
async fn a_summary_is_recorded_as_one_and_stopped_with_its_run() {
    for stop in [false, true] {
        let (_root, mut app) = fixture().await;
        let script = Script::new(false, true);
        let server = serve(&mut app, &script).await;
        catalog_models(&app, "admin", "shared_default").await;
        shrink_to_base(&app.store, "shared_default").await;
        let mut config = context_compaction::Config::read(&app.compaction_config_path).unwrap();
        config.tail_tokens = 100;
        config.summary_tokens = 100;
        config.summary_reserve_bytes = 8_192;
        config.persist(&app.compaction_config_path).unwrap();
        let limits = webagent_models::compaction::ModelCompaction {
            trigger_tokens: Some(20_000),
            ceiling_tokens: Some(24_000),
            output_tokens: Some(4_000),
            summarizer: webagent_models::compaction::ModelSummarizer::Compaction,
            ..Default::default()
        };
        standard_compaction_row(&app, limits).await;
        let sid = conversation(&app).await;
        let id = queued(&app, &sid).await;
        let mut run = app.run(&id).await.unwrap();
        run["input"] = json!([{"role":"user","content":"old".repeat(30_000)},
            {"role":"assistant","content":"done"},{"role":"user","content":"latest"}]);
        app.save(&mut run).await.unwrap();
        let expected = if stop {
            script.hold.store(0, Ordering::SeqCst);
            held(&app, &script, id.clone()).await.stop().await;
            vec![("summary", Outcome::Stopped)]
        } else {
            running(&app, &id, "first").await;
            execute_fixture_journey(app.clone(), id, "first".into(), CancellationToken::new())
                .await;
            vec![
                ("summary", Outcome::Completed),
                ("reply", Outcome::Completed),
            ]
        };
        let rows = app.provider.recorder().unwrap().rows();
        assert_eq!(ends(&rows), expected);
        assert_eq!(
            (rows[0].owner.as_str(), rows[0].agent.as_str()),
            ("admin", "shared_default")
        );
        server.abort();
    }
}

/// With the owner's catalog models off, the tool of an answer already received still runs, and
/// the call after it is neither sent nor recorded. Everything goes through the real writer here:
/// the tables hold none of the chat's text.
#[tokio::test]
async fn a_tool_after_the_catalog_switch_went_off_adds_no_record_and_no_text_is_kept() {
    let mut d = desk(Script::new(true, true)).await;
    let recorder = Recorder::start(&d.app.store.app_pool, unread());
    for app in [&mut d.app, &mut d.mine, &mut d.theirs] {
        app.provider = app.provider.clone().with_recorder(recorder.clone());
    }
    let mine = &d.mine;
    let sid = d.chat(mine).await;
    let revision = session_mode(mine, &sid).await.unwrap()["revision"].as_u64();
    let _ = session_mode_set(
        State(mine.clone()),
        Path(sid.clone()),
        Json(SessionModeBody {
            mode: "ask".into(),
            expected_revision: revision,
            confirm_write: true,
        }),
    )
    .await
    .unwrap();
    let body = json!({"client_message_id":uuid(),"text":format!("Make a webhook {MARKER}")});
    let (_, Json(sent)) = send(State(mine.clone()), Path(sid.clone()), Json(body))
        .await
        .unwrap();
    let id = sent["run_id"].as_str().unwrap().to_owned();
    let step = |generation: &'static str| {
        let id = id.clone();
        async move {
            running(mine, &id, generation).await;
            let cancel = CancellationToken::new();
            execute_fixture_journey(mine.clone(), id, generation.into(), cancel).await;
        }
    };
    let recorded = || async {
        let sql = "SELECT kind || ' ' || outcome FROM catalog_calls ORDER BY seq";
        let rows: Vec<String> = sqlx::query_scalar(sql)
            .fetch_all(&d.app.store.app_pool)
            .await
            .unwrap();
        rows
    };
    step("first").await;
    let run = mine.run(&id).await.unwrap();
    assert_eq!(run["status"], "waiting_approval", "{}", run["error"]);
    d.app
        .store
        .set_catalog_models(&d.owner, Some(false))
        .await
        .unwrap();
    let approval_id = run["pending"]["id"].as_str().unwrap().to_owned();
    let _ = approval(
        State(mine.clone()),
        Path(approval_id),
        Json(json!({"client_request_id":uuid(),"decision":"approve"})),
    )
    .await
    .unwrap();
    step("second").await;
    assert_eq!(mine.store.list("core_webhook:").await.unwrap().len(), 1);
    assert_eq!(d.script.calls.load(Ordering::SeqCst), 1);
    assert_eq!(recorder.drain(DRAIN_LIMIT).await, 0);
    assert_eq!(recorded().await, ["reply completed"]);
    for table in ["catalog_calls", "catalog_feed"] {
        let sql = format!("SELECT name FROM pragma_table_info('{table}')");
        let columns: Vec<String> = sqlx::query_scalar(&sql)
            .fetch_all(&d.app.store.app_pool)
            .await
            .unwrap();
        assert!(!columns.is_empty());
        for column in columns {
            let sql = format!("SELECT COALESCE(CAST({column} AS TEXT),'') FROM {table}");
            let values: Vec<String> = sqlx::query_scalar(&sql)
                .fetch_all(&d.app.store.app_pool)
                .await
                .unwrap();
            assert!(!values.is_empty());
            assert!(values.iter().all(|value| !value.contains(MARKER)));
        }
    }
}

// The source check.

const CATALOG: &str = "crates/modules/models/src/account_catalog.rs";
const TRANSPORT: &str = "crates/modules/models/src/transport/mod.rs";
const DIRECT: &str = "crates/modules/models/src/transport/deepseek.rs";
const CLAUDE: &str = "crates/modules/models/src/transport/anthropic.rs";
const PICTURES: &str = "crates/modules/models/src/transport/images.rs";
const DISPATCH: &str = "crates/modules/models/src/transport/call.rs";
const DECISIONS: &str = "crates/modules/models/src/decision.rs";
/// Names the addresses of earlier keys.
const EARLIER: &str = "crates/modules/models/src/transport/wire.rs";

/// Where a model provider's address may stand, and why.
const ADDRESSES: &[(&str, &str)] = &[
    (
        EARLIER,
        "builds the addresses Provider::send sends to; whose keys were saved before that",
    ),
    (
        TRANSPORT,
        "the subscription's address, sent to by send_subscription; names of sign-in claims",
    ),
    (PICTURES, "sent to by send_image"),
    (DECISIONS, "sent to by Provider::decide"),
    (
        "crates/modules/models/src/transport/capabilities.rs",
        "reads a provider's public model list; no model answers",
    ),
    (
        "crates/modules/models/src/provider_test.rs",
        "the addresses of providers tested earlier, and a hint; its calls go through Provider::dispatch",
    ),
];

/// The functions of `webagent-models` that send a request, and why each is covered.
const SENDERS: &[(&str, &str, &str)] = &[
    (TRANSPORT, "send_subscription", "takes the call's meter"),
    (DIRECT, "send_compatible", "takes the call's meter"),
    (CLAUDE, "send_messages", "takes the call's meter"),
    (DISPATCH, "send", "takes the call's meter"),
    (
        PICTURES,
        "image_request",
        "only builds what send_image sends",
    ),
    (DECISIONS, "send_decision", "takes the call's meter"),
    (TRANSPORT, "device_start", "signs in; no model answers"),
    (TRANSPORT, "device_poll", "signs in; no model answers"),
    (
        TRANSPORT,
        "token_form",
        "renews a sign-in; no model answers",
    ),
];

/// Who may call a transport's send function: each measures the call first.
const CALLERS: &[(&str, &str, &str)] = &[
    (
        DISPATCH,
        "send",
        "called by Provider::dispatch, which measures it",
    ),
    (
        PICTURES,
        "send_image",
        "a subscription's picture, measured by generate_image",
    ),
    (PICTURES, "generate_image", "measures the picture"),
    (DECISIONS, "send_decision", "its own first line"),
    (DECISIONS, "decide", "measures the question"),
];

/// Who may fetch a catalog model's key: each key says who pays.
const KEYS: &[(&str, &str, &str)] = &[
    (
        CATALOG,
        "platform_dispatch_tokens",
        "adds what the call is for",
    ),
    (CATALOG, "pinned_tokens", "attaches who pays to the key"),
    (
        "crates/modules/models/src/runtime.rs",
        "tokens_for",
        "adds what the call is for",
    ),
    (
        "crates/modules/models/src/runtime.rs",
        "probe_tokens",
        "model health probe only; sent through Provider::dispatch and counted as probe usage",
    ),
    (
        "crates/modules/models/src/runtime.rs",
        "run_candidate",
        "checks that the key can still be had; its key is dropped",
    ),
    (
        "crates/modules/models/host/account_catalog.rs",
        "platform_dispatch_tokens",
        "passes the call on",
    ),
    (
        "crates/modules/abilities/host/native_host.rs",
        "dispatch_tokens",
        "a tool's decision request, sent with Provider::decide",
    ),
];

/// `text` without its comments and its inline test modules.
fn shipped(text: &str) -> String {
    let mut lines = text.lines().peekable();
    let mut kept = String::with_capacity(text.len());
    while let Some(line) = lines.next() {
        let code = line.trim_start();
        if code.starts_with("//") {
            continue;
        }
        if code.starts_with("#[cfg(test)]") || code.starts_with("#[cfg(all(test") {
            while lines
                .peek()
                .is_some_and(|next| next.trim_start().starts_with("#["))
            {
                lines.next();
            }
            if let Some(next) = lines.peek() {
                let start = next.trim_start();
                let start = start.strip_prefix("pub(crate) ").unwrap_or(start);
                if start.starts_with("mod ") && next.trim_end().ends_with('{') {
                    let indent = next.len() - next.trim_start().len();
                    let end = format!("{}}}", " ".repeat(indent));
                    lines.by_ref().find(|line| *line == end);
                    continue;
                }
            }
        }
        kept.push_str(line);
        kept.push('\n');
    }
    kept
}

/// The function that holds position `at` of `code`: the last one named before it.
fn function(code: &str, at: usize) -> &str {
    let Some(start) = code[..at].rfind("fn ") else {
        return "";
    };
    let name = &code[start + 3..];
    let end = name
        .find(|c: char| !c.is_alphanumeric() && c != '_')
        .unwrap_or(name.len());
    &name[..end]
}

/// Every use of one of `patterns` in `code` of `file` outside the functions `allowed` names.
fn uses(file: &str, code: &str, patterns: &[&str], allowed: &[(&str, &str, &str)]) -> Vec<String> {
    let mut found = Vec::new();
    for pattern in patterns {
        for (at, _) in code.match_indices(pattern) {
            let name = function(code, at);
            if !allowed.iter().any(|(f, n, _)| *f == file && *n == name) {
                found.push(format!("{file}: {pattern} in {name}"));
            }
        }
    }
    found
}

/// The host of every public address in the provider files under `folder`.
fn provider_hosts(folder: &FilePath) -> Vec<String> {
    std::fs::read_dir(folder)
        .unwrap()
        .filter_map(|file| {
            let text = std::fs::read_to_string(file.unwrap().path()).unwrap();
            let file: Value = serde_json::from_str(&text).unwrap();
            let address = file["base_url"]
                .as_str()
                .unwrap()
                .strip_prefix("https://")?;
            Some(address.split('/').next().unwrap().to_owned())
        })
        .collect()
}

/// What `code` of `file` does past the record of model calls.
fn unrecorded(file: &str, code: &str, hosts: &[String]) -> Vec<String> {
    let mut found = Vec::new();
    if !ADDRESSES.iter().any(|(path, _)| *path == file) {
        let fixed = [
            "chatgpt.com",
            "api.anthropic.com",
            "typesafe.ai",
            "/v1/systemone",
            "/chat/completions",
            "/v1/messages",
        ];
        for address in hosts.iter().map(String::as_str).chain(fixed) {
            if code.contains(address) {
                found.push(format!("{file}: names {address}"));
            }
        }
    }
    if file.starts_with("crates/modules/models/") {
        // A database statement's `.execute(` is no request.
        let requests = [
            ".post(",
            ".request(",
            "client.execute(",
            "client()?.execute(",
            ".exchange(",
        ];
        found.extend(uses(file, code, &requests, SENDERS));
    }
    let sends = [
        ".send_subscription(",
        ".send_compatible(",
        ".send_messages(",
        ".send_image(",
        "send_decision(",
    ];
    found.extend(uses(file, code, &sends, CALLERS));
    let keys = [
        ".platform_dispatch_tokens(",
        ".platform_call_tokens(",
        ".platform_tokens_with_access(",
        ".platform_tokens_pinned(",
    ];
    found.extend(uses(file, code, &keys, KEYS));
    found
}

/// Every source file under `dir` that is not a test file.
fn sources(dir: &FilePath, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let (path, name) = (entry.path(), entry.file_name());
        let name = name.to_string_lossy();
        if path.is_dir() {
            let skipped = matches!(&*name, "target" | ".git" | "node_modules" | "tests")
                || name.ends_with("_tests");
            if !skipped {
                sources(&path, out);
            }
        } else if name.ends_with(".rs")
            && !name.ends_with("_tests.rs")
            && !matches!(&*name, "tests.rs" | "fixtures.rs")
        {
            out.push(path);
        }
    }
}

#[test]
fn no_model_call_is_sent_past_the_record() {
    let root = FilePath::new(env!("CARGO_MANIFEST_DIR"));
    let hosts = provider_hosts(&root.join("config/models/providers"));
    assert!(hosts.len() > 10, "{hosts:?}");
    let mut files = Vec::new();
    for dir in ["src", "crates", "abilities"] {
        sources(&root.join(dir), &mut files);
    }
    assert!(files.len() > 400, "found too few files: {}", files.len());
    let mut found = Vec::new();
    for path in files {
        let file = path.strip_prefix(root).unwrap().to_string_lossy();
        let code = shipped(&std::fs::read_to_string(&path).unwrap());
        found.extend(unrecorded(&file, &code, &hosts));
    }
    assert!(
        found.is_empty(),
        "model calls must go through Provider::dispatch, generate_image or decide, which record \
         them; list a use here only with the reason it is no unrecorded model call:\n{}",
        found.join("\n")
    );
}

/// Each check reports a violation planted in it; without this a broken search would pass.
#[test]
fn the_source_check_finds_planted_violations() {
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(
        folder.path().join("new.json"),
        r#"{"base_url":"https://new.example.test/v1"}"#,
    )
    .unwrap();
    let hosts = provider_hosts(folder.path());
    assert_eq!(hosts, ["new.example.test"]);
    let other = "crates/modules/chat/src/lib.rs";
    let models = "crates/modules/models/src/new.rs";
    for (file, code) in [
        (other, "fn a() { get(\"https://new.example.test/x\") }"),
        (other, "fn a() { get(\"https://api.anthropic.com\") }"),
        (other, "fn a() { join(base, \"/v1/systemone\") }"),
        (models, "fn a() { self.client.post(url) }"),
        (models, "fn a() { client.request(method, url) }"),
        (models, "fn a() { self.client.execute(request) }"),
        (models, "fn a() { queue.exchange(call) }"),
        (DISPATCH, "fn send() {}\nfn a() { queue.exchange(call) }"),
        (other, "fn a() { provider.send_messages(body) }"),
        (DECISIONS, "fn ask() { send_decision(url, key, bytes) }"),
        (other, "fn a() { store.platform_dispatch_tokens(user) }"),
        (other, "fn a() { store.platform_call_tokens(user) }"),
        (CATALOG, "fn a() { self.platform_tokens_pinned(entry) }"),
    ] {
        assert_eq!(unrecorded(file, &shipped(code), &hosts).len(), 1, "{code}");
    }
    let allowed = "fn send() { queue.exchange(call) }";
    assert!(unrecorded(DISPATCH, allowed, &hosts).is_empty());
    // Comments and test modules hold fake calls; what follows a test module still counts.
    let mixed = "// self.client.post(url)\n#[cfg(test)]\nmod tests {\n    fn t() { a.post(url) }\n}\nfn a() { b.post(url) }\n";
    let found = unrecorded(models, &shipped(mixed), &hosts);
    assert_eq!(found, [format!("{models}: .post( in a")]);
}

/// Whole replies, counted: how often one more model call with one tool call asks for the caller's
/// access (#902).
mod access_checks {
    use super::*;
    use std::sync::atomic::{AtomicU64, AtomicUsize};
    use webagent_storage::statement_trace;

    /// Every full access check reads the agent's owner and the billing link in this one statement.
    const CHECK: &str = ") AS owner,";

    /// Answers chat requests; the first `tools` answers call `load_skill` with `arguments`, so
    /// the reply needs that many more calls.
    async fn provider(
        app: &mut App,
        arguments: &'static str,
    ) -> (Arc<AtomicUsize>, tokio::task::JoinHandle<()>) {
        let tools = Arc::new(AtomicUsize::new(0));
        let left = tools.clone();
        let decider = Script::new(false, true);
        let mock = Router::new()
            .route(
                "/chat",
                post(move |Json(_): Json<Value>| {
                    let more = left
                        .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
                        .is_ok();
                    let choice = if more {
                        json!({"delta":{"tool_calls":[{"index":0,"id":uuid(),"function":
                            {"name":"load_skill","arguments":arguments}}]},
                            "finish_reason":"tool_calls"})
                    } else {
                        json!({"delta":{"content":"Done."},"finish_reason":"stop"})
                    };
                    let event = json!({"choices":[choice],
                        "usage":{"prompt_tokens":1000,"completion_tokens":20}});
                    async move {
                        (
                            [("content-type", "text/event-stream")],
                            format!("data: {event}\n\ndata: [DONE]\n\n"),
                        )
                    }
                }),
            )
            .route(
                "/chat/v1/systemone",
                post(move |Json(body): Json<Value>| {
                    let decider = decider.clone();
                    async move { Json(decider.decide(&body)) }
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        app.provider = provider::Provider::for_test(format!("http://{address}/chat"));
        let server = tokio::spawn(async move {
            axum::serve(listener, mock).await.unwrap();
        });
        (tools, server)
    }

    /// One whole reply in chat `sid`: how often it asked for access. Each tool call ended as `works`.
    async fn checks(app: &App, sid: &str, counter: &AtomicU64, works: bool) -> u64 {
        let id = queued(app, sid).await;
        running(app, &id, "count").await;
        counter.store(0, Ordering::SeqCst);
        execute_fixture_journey(
            app.clone(),
            id.clone(),
            "count".into(),
            CancellationToken::new(),
        )
        .await;
        let count = counter.load(Ordering::SeqCst);
        let run = app.run(&id).await.unwrap();
        assert_eq!(run["status"], "completed", "{}", run["error"]);
        for item in run["input"].as_array().unwrap() {
            if item["type"] == "function_call_output" {
                let output = item["output"].to_string();
                assert_eq!(!output.contains("error"), works, "{output}");
            }
        }
        count
    }

    /// The checks one more model call adds for the agent's owner and for a member, when each call
    /// but the last one asks for one tool.
    async fn per_call(arguments: &'static str, works: bool) -> [u64; 2] {
        let mut d = desk(Script::new(false, true)).await;
        let (tools, server) = provider(&mut d.app, arguments).await;
        d.mine.provider = d.app.provider.clone();
        d.theirs.provider = d.app.provider.clone();
        let mut added = [0; 2];
        for (added, app) in added.iter_mut().zip([&d.mine, &d.theirs]) {
            let sid = d.chat(app).await;
            let counter = statement_trace::counter();
            statement_trace::attach_pool_matching(&app.store.app_pool, counter, CHECK)
                .await
                .unwrap();
            let mut counted = Vec::new();
            // The first reply also prepares the chat; it is not compared.
            for more in [0, 1, 2] {
                tools.store(more, Ordering::SeqCst);
                counted.push(checks(app, &sid, counter, works).await);
            }
            *added = counted[2] - counted[1];
        }
        server.abort();
        added
    }

    #[tokio::test]
    async fn a_model_call_with_a_skill_loaded_asks_for_access_18_times() {
        // Five more than below: the skill lookup's two and the checks before the tool runs.
        let added = per_call("{\"skill\":\"list_skills\"}", true).await;
        assert_eq!(added, [18, 18]);
    }

    #[tokio::test]
    async fn a_model_call_with_a_refused_tool_call_asks_for_access_13_times() {
        assert_eq!(per_call("{\"name\":\"none\"}", false).await, [13, 13]);
    }
}
