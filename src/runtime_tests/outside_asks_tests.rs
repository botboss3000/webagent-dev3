//! Runtime acceptance tests: asks of outside agents (`webagent_outside_protocols`) through the
//! app's own admission and engine (docs/outside-agents/protocols.md).
use super::*;
use crate::api::outside_port::Chats;
use crate::store::participation::ParticipationStoreExt;
use crate::store::session::FollowupQueueStoreExt;
use webagent_outside_agents::{Connection, EndReason, Standing, Way};
use webagent_outside_protocols::{
    ask, cancel, read, schema, Admitted, Ask, Asked, ChatPort, Message, OutsideMessage, State as At,
};

fn seconds() -> i64 {
    i64::try_from(now()).unwrap()
}

/// The fixture's app with the ask table and one connection by `way`.
async fn asking(way: Way) -> (TempDir, App, Connection) {
    let (root, app) = fixture().await;
    schema(&app.store.app_pool).await.unwrap();
    let connection = connected(&app, way).await;
    (root, app, connection)
}

async fn put(app: &App, from: &Connection, text: &str, chat: Option<&str>) -> Asked {
    let message = Message {
        text,
        chat,
        message_id: None,
    };
    ask(app, &Chats, from, message).await.unwrap()
}

async fn asked(app: &App, from: &Connection, text: &str, chat: Option<&str>) -> Ask {
    match put(app, from, text, chat).await {
        Asked::Ask(ask) => ask,
        other => panic!("not asked: {other:?}"),
    }
}

async fn now_at(app: &App, from: &Connection, id: &str) -> Ask {
    read(app, &Chats, from, id).await.unwrap().unwrap()
}

async fn run_of(app: &App, ask: &Ask) -> String {
    sqlx::query_scalar("SELECT run_id FROM outside_ask WHERE id=?")
        .bind(&ask.id)
        .fetch_one(&app.store.app_pool)
        .await
        .unwrap()
}

async fn execute(app: &App, id: &str) -> Value {
    // The loop loads the stored conversation before it starts a run.
    let mut run = app.run(id).await.unwrap();
    let sid = run["session_id"].as_str().unwrap().to_owned();
    run["input"] = json!(app.store.context(&sid).await.unwrap());
    run["context_hydration_pending"] = json!(false);
    app.store.put(&key("run", id), &run).await.unwrap();
    running(app, id, "asked").await;
    execute_run(
        app.clone(),
        id.to_owned(),
        "asked".into(),
        CancellationToken::new(),
    )
    .await
    .unwrap();
    app.run(id).await.unwrap()
}

/// Rewrite the stored record of chat `sid`, past the writers that guard its server fields.
async fn rewrite(app: &App, sid: &str, change: impl FnOnce(&mut Value)) {
    let mut session = app.store.get(&key("session", sid)).await.unwrap().unwrap();
    change(&mut session);
    sqlx::query("UPDATE docs SET value=? WHERE key=?")
        .bind(app.store.seal(&session).unwrap())
        .bind(key("session", sid))
        .execute(&app.store.pool)
        .await
        .unwrap();
}

async fn rows(app: &App) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM outside_ask")
        .fetch_one(&app.store.app_pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn an_ask_runs_and_its_answer_is_read_back() {
    use axum::routing::post;
    for way in [Way::A2a, Way::McpAgent] {
        let (_root, mut app, from) = asking(way).await;
        let bodies = Arc::new(Mutex::new(Vec::<Value>::new()));
        let mock = Router::new()
            .route(
                "/responses",
                post(
                    |AxumState(bodies): AxumState<Arc<Mutex<Vec<Value>>>>,
                     Json(body): Json<Value>| async move {
                        bodies.lock().await.push(body);
                        let event = json!({"type":"response.completed","response":{
                            "status":"completed","output":[{"type":"message","role":"assistant",
                            "content":[{"type":"output_text","text":"Forty-two."}]}]}});
                        (
                            [("content-type", "text/event-stream")],
                            format!("data: {event}\n\n"),
                        )
                    },
                ),
            )
            .with_state(bodies.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, mock).await.unwrap();
        });
        app.provider = provider::Provider::for_test(format!("http://{address}/responses"));

        let ask = asked(&app, &from, "What is the answer?", None).await;
        assert_eq!((ask.state, &ask.text), (At::Submitted, &None));
        let chat = ask.chat.clone().unwrap();
        let session = app.store.get(&key("session", &chat)).await.unwrap();
        let label = session.unwrap()["outside_agent"].clone();
        assert_eq!(label["way"], way.as_str());
        assert_eq!(label["line_id"], from.line_id.as_str());

        let run = run_of(&app, &ask).await;
        let mark = app.run(&run).await.unwrap()["outside"].clone();
        assert_eq!(mark["kind"], "ask");
        assert_eq!(mark["connection_id"], from.id.as_str());
        assert_eq!(execute(&app, &run).await["status"], "completed");
        let done = now_at(&app, &from, &ask.id).await;
        assert_eq!(done.state, At::Completed);
        assert_eq!(done.text.as_deref(), Some("Forty-two."));
        // The model is told who wrote; the person reads the plain words.
        assert!(json!(*bodies.lock().await)
            .to_string()
            .contains("Message from the outside agent"));
        let (messages, _) = app.store.chat_snapshot(&chat).await.unwrap();
        assert_eq!(messages[0]["content"], "What is the answer?");

        // An ended ask is no longer the one a repeat joins, and its state is final.
        let next = asked(&app, &from, "And why?", Some(&chat)).await;
        assert_ne!(next.id, ask.id);
        assert_eq!(now_at(&app, &from, &ask.id).await.state, At::Completed);
        let kept = cancel(&app, &Chats, &from, &ask.id).await.unwrap().unwrap();
        assert_eq!(kept.state, At::Completed);
        server.abort();
    }
}

#[tokio::test]
async fn the_word_stop_is_asked_and_a_repeat_or_a_second_question_starts_nothing() {
    let (_root, app, from) = asking(Way::McpAgent).await;
    let first = asked(&app, &from, "stop", None).await;
    let chat = first.chat.clone().unwrap();
    let run = run_of(&app, &first).await;
    assert_eq!(app.run(&run).await.unwrap()["status"], "queued");

    // The chat is busy, and nothing waits there for its turn.
    let Asked::Busy(Some(live)) = put(&app, &from, "Another question", Some(&chat)).await else {
        panic!("the chat has live work");
    };
    assert_eq!(live.id, first.id);
    let queue = app.store.followup_queue(&chat).await.unwrap();
    assert!(queue["entries"].as_array().is_none_or(Vec::is_empty));
    assert_eq!(rows(&app).await, 1);

    // Two first messages are two questions, each in a chat of its own.
    let second = asked(&app, &from, "stop", None).await;
    assert_ne!(second.chat, first.chat);
    assert_eq!(app.store.list("run:").await.unwrap().len(), 2);

    let ended = cancel(&app, &Chats, &from, &first.id).await.unwrap();
    assert_eq!(ended.unwrap().state, At::Cancelled);
    assert_eq!(app.run(&run).await.unwrap()["status"], "cancelled");
    let third = asked(&app, &from, "stop", Some(&chat)).await;
    let again = asked(&app, &from, "stop", Some(&chat)).await;
    assert_eq!(third.id, again.id);
    assert_eq!(app.store.list("run:").await.unwrap().len(), 3);
}

#[tokio::test]
async fn a_message_id_names_one_ask_for_good() {
    let (_root, app, from) = asking(Way::A2a).await;
    let send = |text: &'static str| {
        let (app, from) = (app.clone(), from.clone());
        async move {
            let message = Message {
                text,
                chat: None,
                message_id: Some("m-1"),
            };
            ask(&app, &Chats, &from, message).await.unwrap()
        }
    };
    let Asked::Ask(first) = send("Hello").await else {
        panic!("not asked");
    };
    cancel(&app, &Chats, &from, &first.id).await.unwrap();
    let Asked::Ask(again) = send("Hello").await else {
        panic!("not found again");
    };
    assert_eq!((again.id, again.state), (first.id, At::Cancelled));
    assert!(matches!(send("Something else").await, Asked::Reused));
    assert_eq!(rows(&app).await, 1);
}

#[tokio::test]
async fn another_connection_and_a_hidden_chat_get_the_answer_of_an_unknown_id() {
    let (_root, app, from) = asking(Way::A2a).await;
    let ask = asked(&app, &from, "Mine", None).await;
    let chat = ask.chat.clone().unwrap();
    let run = run_of(&app, &ask).await;
    // Another app of the same person, and the same app by its other way in.
    let mut other_app = from.clone();
    other_app.line_id = "another-line".into();
    let other_way = connected(&app, Way::McpAgent).await;
    for other in [&other_app, &other_way] {
        for id in [ask.id.as_str(), "never-made"] {
            assert!(read(&app, &Chats, other, id).await.unwrap().is_none());
            assert!(cancel(&app, &Chats, other, id).await.unwrap().is_none());
        }
        for id in [chat.as_str(), "never-made"] {
            let answer = put(&app, other, "Go on", Some(id)).await;
            assert!(matches!(answer, Asked::UnknownChat), "{answer:?}");
        }
    }
    let mut other_person = from.clone();
    other_person.user_id = "somebody-else".into();
    assert!(read(&app, &Chats, &other_person, &ask.id).await.is_err());
    assert_eq!(app.run(&run).await.unwrap()["status"], "queued");

    // The person's own chat is no chat of the outside agent either.
    let own = conversation(&app).await;
    let answer = put(&app, &from, "Go on", Some(&own)).await;
    assert!(matches!(answer, Asked::UnknownChat));

    for flag in ["designer_hidden", "module_silent"] {
        rewrite(&app, &chat, |session| session[flag] = json!(true)).await;
        assert!(read(&app, &Chats, &from, &ask.id).await.unwrap().is_none());
        assert!(cancel(&app, &Chats, &from, &ask.id)
            .await
            .unwrap()
            .is_none());
        let answer = put(&app, &from, "Go on", Some(&chat)).await;
        assert!(matches!(answer, Asked::UnknownChat));
        rewrite(&app, &chat, |session| session[flag] = Value::Null).await;
    }
    assert_eq!(app.run(&run).await.unwrap()["status"], "queued");
    assert_eq!(now_at(&app, &from, &ask.id).await.state, At::Submitted);

    rewrite(&app, &chat, |session| session["status"] = json!("deleted")).await;
    assert!(read(&app, &Chats, &from, &ask.id).await.unwrap().is_none());
    assert_eq!(rows(&app).await, 0);
}

#[tokio::test]
async fn one_way_alone_answers_and_a_closed_one_asks_nothing() {
    for (way, other) in [(Way::A2a, Way::McpAgent), (Way::McpAgent, Way::A2a)] {
        let (_root, app, from) = asking(way).await;
        switches(&app, other, true, false).await;
        assert_eq!(asked(&app, &from, "Hello", None).await.state, At::Submitted);
        for (app_open, level_open) in [(false, true), (true, false)] {
            switches(&app, way, app_open, level_open).await;
            let answer = put(&app, &from, "Again", None).await;
            assert!(matches!(answer, Asked::Closed(Standing::Paused(_))));
        }
        switches(&app, way, true, true).await;
        assert_eq!(rows(&app).await, 1);
    }
    let (_root, app, from) = asking(Way::McpTools).await;
    let message = Message {
        text: "Hello",
        chat: None,
        message_id: None,
    };
    assert!(ask(&app, &Chats, &from, message).await.is_err());
}

#[tokio::test]
async fn a_connection_ended_in_the_middle_of_an_ask_stops_it() {
    let (_root, app, from) = asking(Way::A2a).await;
    let ask = asked(&app, &from, "Hello", None).await;
    let ended =
        webagent_outside_agents_host::end(&app.store, &from.id, EndReason::Person, seconds());
    assert!(ended.await.unwrap());
    let run = execute(&app, &run_of(&app, &ask).await).await;
    assert_eq!(run["status"], "stopped");
    let stopped = now_at(&app, &from, &ask.id).await;
    assert_eq!(stopped.state, At::Failed);
    assert_eq!(stopped.reason.as_deref(), Some("stopped"));
    assert_eq!(stopped.text.as_deref(), Some("Access changed; run stopped"));
    let answer = put(&app, &from, "Again", ask.chat.as_deref()).await;
    assert!(matches!(answer, Asked::Closed(Standing::Ended(_))));
}

#[tokio::test]
async fn a_renewed_connection_takes_its_chat_along() {
    let (_root, app, from) = asking(Way::A2a).await;
    let ask = asked(&app, &from, "Hello", None).await;
    let chat = ask.chat.clone().unwrap();
    cancel(&app, &Chats, &from, &ask.id).await.unwrap();
    let renewed = connected(&app, Way::A2a).await;
    assert_eq!(renewed.line_id, from.line_id);
    assert_ne!(renewed.id, from.id);
    let next = asked(&app, &renewed, "Go on", Some(&chat)).await;
    let session = app.store.get(&key("session", &chat)).await.unwrap();
    let label = session.unwrap()["outside_agent"].clone();
    assert_eq!(label["connection_id"], renewed.id.as_str());
    assert_eq!(label["line_id"], from.line_id.as_str());
    let run = app.run(&run_of(&app, &next).await).await.unwrap();
    assert_eq!(run["outside"]["connection_id"], renewed.id.as_str());
    assert!(read(&app, &Chats, &renewed, &ask.id)
        .await
        .unwrap()
        .is_some());
}

#[tokio::test]
async fn a_restart_around_the_admission_loses_no_ask() {
    let (_root, app, from) = asking(Way::A2a).await;
    let ask = asked(&app, &from, "Hello", None).await;
    let run = run_of(&app, &ask).await;
    let set = |sql: &'static str| {
        let app = app.clone();
        async move {
            sqlx::query(sql).execute(&app.store.app_pool).await.unwrap();
        }
    };
    // Stopped after the admission: the message's receipt names the run.
    set("UPDATE outside_ask SET run_id=NULL").await;
    assert_eq!(now_at(&app, &from, &ask.id).await.state, At::Submitted);
    assert_eq!(run_of(&app, &ask).await, run);
    // Stopped before it: after a minute the ask never started.
    set("UPDATE outside_ask SET id='lost',run_id=NULL").await;
    assert_eq!(now_at(&app, &from, "lost").await.state, At::Submitted);
    set("UPDATE outside_ask SET created_at=1").await;
    let lost = now_at(&app, &from, "lost").await;
    assert_eq!(lost.state, At::Failed);
    assert_eq!(lost.reason.as_deref(), Some("not_started"));
}

#[tokio::test]
async fn an_ask_that_is_not_taken_leaves_nothing_behind() {
    let (_root, app, from) = asking(Way::A2a).await;
    let refused = put(&app, &from, "  ", None).await;
    assert!(matches!(refused, Asked::Refused(_)));

    // A chat opened for a message that was refused goes again, one with content stays.
    let unused = Chats.open_chat(&app, &from).await.unwrap();
    Chats.close_unused_chat(&app, &unused).await.unwrap();
    let left = app.store.get(&key("session", &unused)).await.unwrap();
    assert!(left.is_none_or(|session| session["status"] == "deleted"));
    let chat = asked(&app, &from, "Hello", None).await.chat.unwrap();
    Chats.close_unused_chat(&app, &chat).await.unwrap();
    let kept = app.store.get(&key("session", &chat)).await.unwrap();
    assert_eq!(kept.unwrap()["status"], "active");

    // The person switched the agent off in the chat: nothing is stored there.
    let quiet = Chats.open_chat(&app, &from).await.unwrap();
    let state = app.store.participation_state(&quiet).await.unwrap();
    let user = app.store.current_user_id().to_owned();
    let revision = state["revision"].as_u64().unwrap_or(0);
    app.store
        .set_participation(&quiet, &user, false, revision, "off")
        .await
        .unwrap();
    let message = OutsideMessage {
        ask_id: "direct",
        text: "Hello",
        files: &[],
    };
    let sent = Chats.send(&app, &from, &quiet, message).await.unwrap();
    assert!(matches!(sent, Admitted::AgentOff));
    let turned_away = asked(&app, &from, "Hello", Some(&quiet)).await;
    assert_eq!(turned_away.state, At::Rejected);
    assert_eq!(turned_away.reason.as_deref(), Some("agent_off"));
    let (messages, _) = app.store.chat_snapshot(&quiet).await.unwrap();
    assert!(messages.is_empty());
}

#[tokio::test]
async fn a_stopped_outside_agent_asks_nothing_until_the_person_lets_it_continue() {
    let (_root, app, from) = asking(Way::A2a).await;
    let chat = asked(&app, &from, "Hello", None).await.chat.unwrap();
    let session = app.store.get(&key("session", &chat)).await.unwrap();
    crate::api::session_stop::stop_client(&app, &chat, &session.unwrap())
        .await
        .unwrap();
    let before = (
        rows(&app).await,
        app.store.recent_runs(None).await.unwrap().len(),
    );
    let mut requests = Vec::new();
    for chat in [Some(chat.as_str()), None] {
        match put(&app, &from, "Go on", chat).await {
            Asked::Held(request) => requests.push(request),
            other => panic!("not held: {other:?}"),
        }
    }
    assert_eq!(requests[0], requests[1]);
    let after = (
        rows(&app).await,
        app.store.recent_runs(None).await.unwrap().len(),
    );
    assert_eq!(before, after, "nothing was stored");
    let (messages, _) = app.store.chat_snapshot(&chat).await.unwrap();
    assert_eq!(messages.len(), 1);

    webagent_person_requests::hold::release(&app.store, &requests[0])
        .await
        .unwrap();
    let next = asked(&app, &from, "Go on", Some(&chat)).await;
    assert_eq!(next.state, At::Submitted);
}

/// Work of the person's own that is paused in the chat goes on later; no ask ends it.
#[tokio::test]
async fn an_ask_never_ends_paused_work_of_the_person() {
    let (_root, app, from) = asking(Way::A2a).await;
    let first = asked(&app, &from, "Hello", None).await;
    let chat = first.chat.clone().unwrap();
    // Its own stopped work is replaced.
    let id = run_of(&app, &first).await;
    let mut stopped = app.run(&id).await.unwrap();
    stopped["status"] = json!("stopped");
    app.save(&mut stopped).await.unwrap();
    let second = asked(&app, &from, "Hello again", Some(&chat)).await;
    assert_eq!(app.run(&id).await.unwrap()["status"], "cancelled");
    cancel(&app, &Chats, &from, &second.id).await.unwrap();

    let own = uuid();
    let mut run = json!({"id":own,"session_id":chat,"status":"paused","limit_wait":{"until":1},
        "agent_id":"shared_default","requester_user_id":from.user_id,"input":[]});
    app.save(&mut run).await.unwrap();
    let still_paused = || async {
        let run = app.run(&own).await.unwrap();
        run["status"] == "paused" && run["limit_wait"]["until"] == 1
    };
    let answer = put(&app, &from, "Go on", Some(&chat)).await;
    assert!(matches!(answer, Asked::Busy(None)), "{answer:?}");
    assert!(still_paused().await);

    let session = app.store.get(&key("session", &chat)).await.unwrap();
    crate::api::session_stop::stop_client(&app, &chat, &session.unwrap())
        .await
        .unwrap();
    let answer = put(&app, &from, "Go on", Some(&chat)).await;
    assert!(matches!(answer, Asked::Held(_)), "{answer:?}");
    assert!(still_paused().await);

    // Also when it was paused only after the ask had looked; the person's message replaces it.
    use crate::api::message_admission::supersede_stopped_runs;
    let replaced = supersede_stopped_runs(&app, &chat, "ask", true).await;
    assert!(replaced.is_ok() && still_paused().await);
    let replaced = supersede_stopped_runs(&app, &chat, "message", false).await;
    assert!(replaced.is_ok());
    assert_eq!(app.run(&own).await.unwrap()["status"], "cancelled");
}

#[tokio::test]
async fn a_question_to_the_person_is_waiting_until_the_ask_is_cancelled() {
    use webagent_person_requests::requests;
    let (_root, app, from) = asking(Way::A2a).await;
    let ask = asked(&app, &from, "Hello", None).await;
    let chat = ask.chat.clone().unwrap();
    let run = run_of(&app, &ask).await;
    let outside = app.run(&run).await.unwrap()["outside"].clone();
    let request = requests::NewRequest {
        id: "row",
        session_id: &chat,
        run_id: &run,
        call_id: "call",
        kind: "form",
        outside: &outside,
        expires_at: None,
        tool: "write_component",
        need: "Fill in the form in the chat.",
    };
    let mut tx = app.store.pool.begin().await.unwrap();
    requests::open_in(&mut tx, &app.store, &request)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let waiting = now_at(&app, &from, &ask.id).await;
    assert_eq!(waiting.state, At::Waiting);
    assert_eq!(waiting.waiting.unwrap().id, "row");
    let ended = cancel(&app, &Chats, &from, &ask.id).await.unwrap();
    assert_eq!(ended.unwrap().state, At::Cancelled);
    let row = requests::look_up(&app.store, "row").await.unwrap().unwrap();
    assert_eq!(row.state, requests::State::Cancelled);
}
