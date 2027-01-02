//! Runtime acceptance tests: typed messages, Stop and "Let it continue" in the chat of an
//! outside agent, and cancelling its connection (docs/outside-agents.md).
use super::*;
use crate::store::StoreRootExt;
use webagent_access_host_storage::{AccessRepositoryStore, AccountsInit};
use webagent_accounts_host::AccountsStore;
use webagent_outside_agents::{Basis, ClientFacts};
use webagent_outside_agents_host::{held_in, schema};
use webagent_person_requests::messages;
use webagent_store_host::followup_queue::FollowupQueueStoreExt;

const AGENT: &str = "shared_default";

/// A connection of `client` through `way` in the administrator's name.
pub(super) async fn connection(app: &App, id: &str, client: &str, way: &str) {
    let facts = ClientFacts {
        client_id: client.into(),
        name: "Claude".into(),
        host: client.into(),
        return_host: client.into(),
        checked: true,
    };
    let basis = Basis {
        generation: "fixture-generation".into(),
        level: "operator".into(),
        administrator: true,
    };
    let value = json!({"resource":"https://app.example/mcp","client":facts,"basis":basis});
    sqlx::query(
        "INSERT INTO outside_connections(id,line_id,user_id,agent_id,way,created_at,expires_at,\
         client_key,value) VALUES(?,?,'admin',?,?,1,4000000000,?,?)",
    )
    .bind(id)
    .bind(id)
    .bind(AGENT)
    .bind(way)
    .bind(client.as_bytes())
    .bind(app.store.seal(&value).unwrap())
    .execute(&app.store.app_pool)
    .await
    .unwrap();
}

/// A chat that the client of connection `id` started, made as the server makes one.
pub(super) async fn chat_of(app: &App, id: &str, way: &str) -> String {
    let body = json!({"client_request_id":uuid(),"title":"Claude, 25 December"});
    let mut prepared = crate::api::chat_sessions::prepare_session_id(app, &body, None)
        .await
        .unwrap();
    let sid = prepared.result["id"].as_str().unwrap().to_owned();
    prepared.docs[0].1["outside_agent"] =
        webagent_chat::session::outside_agent_label("Claude", way, id, id);
    app.store
        .atomic_docs_event(prepared.docs, &sid, "session_created", &prepared.result)
        .await
        .unwrap();
    crate::api::chat_sessions::finish_session_creation(&app.store, &prepared.result)
        .await
        .unwrap();
    sid
}

/// An unfinished run in `sid`, of connection `id` or, without one, the person's own.
async fn run(app: &App, sid: &str, id: Option<&str>, kind: &str, status: &str) -> String {
    let rid = uuid();
    let mut run = json!({"id":rid,"session_id":sid,"status":status,"agent_id":AGENT,
        "requester_user_id":"admin","input":[]});
    if let Some(id) = id {
        run["outside"] = json!({"kind":kind,"way":"a2a","connection_id":id,
            "client_name":"Claude","client_host":"claude.ai"});
        run["parked"] = json!(kind == "call");
    }
    app.save(&mut run).await.unwrap();
    rid
}

async fn status_of(app: &App, id: &str) -> String {
    let run = app.run(id).await.unwrap();
    run["status"].as_str().unwrap().to_owned()
}

pub(super) async fn say(app: &App, sid: &str, id: &str, text: &str) -> Value {
    let body = json!({"client_message_id":id,"text":text});
    let (_, Json(sent)) = send(State(app.clone()), Path(sid.to_owned()), Json(body))
        .await
        .unwrap();
    sent
}

async fn press_stop(app: &App, sid: &str) {
    let body = json!({"client_request_id":uuid()});
    let stopped =
        crate::api::session_stop::stop(State(app.clone()), Path(sid.to_owned()), Json(body)).await;
    assert!(stopped.is_ok());
}

async fn shown(app: &App, sid: &str) -> Value {
    let Json(chat) = snapshot(State(app.clone()), Path(sid.to_owned()))
        .await
        .unwrap();
    chat["outside"].clone()
}

/// The request that holds the client of chat `sid`.
async fn hold_of(app: &App, sid: &str) -> Option<String> {
    let chat = app.store.get(&key("session", sid)).await.unwrap().unwrap();
    held_in(&app.store, sid, &chat).await.unwrap()
}

/// A person with one client connected in two ways.
pub(super) async fn desk() -> (TempDir, App) {
    let (root, app) = fixture().await;
    schema(&app.store.app_pool).await.unwrap();
    connection(&app, "tools", "claude.ai", "mcp_tools").await;
    connection(&app, "asks", "claude.ai", "a2a").await;
    (root, app)
}

#[tokio::test]
async fn a_message_in_a_direct_chat_waits_for_the_outside_agent_without_a_run() {
    let (_root, app) = desk().await;
    let sid = chat_of(&app, "tools", "mcp_tools").await;
    // Its call is still running: an ordinary chat would queue the message behind it.
    run(&app, &sid, Some("tools"), "call", "running").await;
    let runs = app.store.recent_runs(Some(&sid)).await.unwrap().len();
    let sent = say(&app, &sid, "one", "Use the blue one").await;
    assert_eq!(sent["delivered_to"], "outside_agent");
    assert!(sent["run_id"].is_null() && sent["queued"] != true);
    // Sent again after a lost answer: the same message.
    assert_eq!(say(&app, &sid, "one", "Use the blue one").await, sent);
    assert_eq!(
        app.store.recent_runs(Some(&sid)).await.unwrap().len(),
        runs,
        "no run, so no model call"
    );
    let queue = app.store.followup_queue(&sid).await.unwrap();
    assert!(queue["entries"].as_array().is_none_or(Vec::is_empty));

    let unread = shown(&app, &sid).await["unread"].clone();
    assert_eq!(unread.as_array().unwrap().len(), 1);
    let taken = messages::take(&app.store, &sid, "answer").await.unwrap();
    assert_eq!(taken.len(), 1);
    assert_eq!(taken[0].text, "Use the blue one");
    assert_eq!(unread[0], taken[0].id.as_str());
    let again = messages::take(&app.store, &sid, "answer").await.unwrap();
    assert_eq!(again, taken);
    let next = messages::take(&app.store, &sid, "next").await.unwrap();
    assert!(next.is_empty());
    assert_eq!(shown(&app, &sid).await["unread"], json!([]));
}

/// A question of connection "tools" that waits in chat `sid`: the key of its panel and the id of
/// its request.
async fn question(app: &App, sid: &str) -> (String, String) {
    let form = json!({"schema_version":1,"revision":1,"kind":"component","id":"p1",
        "session_id":sid,"updated_by_run":"r0","created_at":1,"after_seq":0,
        "origin":{"run_id":"r0","call_id":"call"},
        "artifact":{"id":"p1","type":"choice","title":"Colour","placement":"inline",
            "data":{"prompt":"Which?","options":[{"id":"option-1","label":"Blue"},
                {"id":"option-2","label":"Red"}]},"lifecycle":{},"authority":"user_reply"}});
    let panel = format!("base_component:{sid}:p1");
    app.store.put(&panel, &form).await.unwrap();
    let row = webagent_person_requests::requests::form_row(sid, "p1", 1);
    let outside = json!({"connection_id":"tools","way":"mcp_tools"});
    let request = webagent_person_requests::requests::NewRequest {
        id: &row,
        session_id: sid,
        run_id: "r0",
        call_id: "call",
        kind: "form",
        outside: &outside,
        expires_at: None,
        tool: "offer_choices",
        need: "Choose one of the options in the chat.",
    };
    let mut tx = app.store.pool.begin().await.unwrap();
    webagent_person_requests::requests::open_in(&mut tx, &app.store, &request)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    (panel, row)
}

#[tokio::test]
async fn an_answered_form_in_a_direct_chat_goes_the_same_way_and_ends_its_request() {
    let (_root, app) = desk().await;
    let sid = chat_of(&app, "tools", "mcp_tools").await;
    let (panel, row) = question(&app, &sid).await;

    let answer = json!({"answer":{"option_id":"option-1"},"revision":1,
        "client_message_id":"answer"});
    let sent =
        crate::api::panel_answer::answer(app.clone(), sid.clone(), "p1".into(), answer).await;
    assert_eq!(sent.unwrap().1["delivered_to"], "outside_agent");
    let stored = app.store.get(&panel).await.unwrap().unwrap();
    assert_eq!(
        stored["artifact"]["lifecycle"]["user_state"], "answered",
        "the panel shows the answer"
    );
    let ended = webagent_person_requests::requests::look_up(&app.store, &row)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        ended.state,
        webagent_person_requests::requests::State::Completed
    );
    let taken = messages::take(&app.store, &sid, "answer").await.unwrap();
    assert!(taken[0].text.contains("Blue"), "{taken:?}");
}

#[tokio::test]
async fn an_ordinary_chat_and_an_ask_chat_still_start_a_run() {
    let (_root, app) = desk().await;
    for sid in [conversation(&app).await, chat_of(&app, "asks", "a2a").await] {
        assert!(say(&app, &sid, "one", "hello").await["run_id"].is_string());
        assert!(messages::unread(&app.store, &sid).await.unwrap().is_empty());
    }
    let ordinary = conversation(&app).await;
    assert!(shown(&app, &ordinary).await.is_null());
}

#[tokio::test]
async fn stop_reaches_the_clients_other_chats_and_ways_and_spares_the_persons_own_run() {
    let (_root, app) = desk().await;
    connection(&app, "other", "elsewhere.example", "a2a").await;
    let direct = chat_of(&app, "tools", "mcp_tools").await;
    let asked = chat_of(&app, "asks", "a2a").await;
    let own_chat = conversation(&app).await;
    let mut stopped = Vec::new();
    for status in ["queued", "running", "waiting_approval", "paused", "stopped"] {
        stopped.push(run(&app, &asked, Some("asks"), "ask", status).await);
    }
    stopped.push(run(&app, &direct, Some("tools"), "call", "running").await);
    // A sub-agent's chat carries no label; its run still names the connection.
    let child = conversation(&app).await;
    stopped.push(run(&app, &child, Some("asks"), "child", "running").await);
    let own = run(&app, &own_chat, None, "", "running").await;
    let of_another = run(&app, &own_chat, Some("other"), "ask", "running").await;
    let mut writing = app
        .run(&run(&app, &asked, Some("asks"), "ask", "running").await)
        .await
        .unwrap();
    writing["pending"] = json!({"name":"file_write","state":"executing","call_id":"w"});
    app.save(&mut writing).await.unwrap();

    press_stop(&app, &direct).await;
    for id in &stopped {
        assert_eq!(status_of(&app, id).await, "cancelled");
    }
    assert_eq!(status_of(&app, &own).await, "running");
    assert_eq!(status_of(&app, &of_another).await, "running");
    // A write whose outcome nobody knows is looked at, never repeated.
    let writing = status_of(&app, writing["id"].as_str().unwrap()).await;
    assert_eq!(writing, "recovery");
}

#[tokio::test]
async fn a_new_chat_after_a_stop_is_held_until_the_person_lets_it_continue() {
    let (_root, app) = desk().await;
    connection(&app, "other", "elsewhere.example", "a2a").await;
    let direct = chat_of(&app, "tools", "mcp_tools").await;
    press_stop(&app, &direct).await;
    press_stop(&app, &direct).await;
    let request = hold_of(&app, &direct).await.expect("held");
    // A chat the client starts afterwards, through its other way and a new connection.
    connection(&app, "renewed", "claude.ai", "a2a").await;
    let later = chat_of(&app, "renewed", "a2a").await;
    assert_eq!(hold_of(&app, &later).await, Some(request.clone()));
    assert_eq!(shown(&app, &later).await["held"], request.as_str());
    let others = chat_of(&app, "other", "a2a").await;
    assert_eq!(hold_of(&app, &others).await, None);

    let token = crate::runtime_tests::new_cookie();
    app.store
        .put_account_doc(
            &format!("auth:{}", digest(&json!(token))),
            &json!({"csrf":"fixture","expires":now()+3600,"generation":"fixture-generation"}),
        )
        .await
        .unwrap();
    let press = async |sid: &str, request_id: &str| {
        let sent = Request::builder()
            .method("POST")
            .uri(format!("/api/v3/outside-agents/chats/{sid}/continue"))
            .header("cookie", format!("v3_session={token}"))
            .header("x-csrf-token", "fixture")
            .header("content-type", "application/json")
            .body(Body::from(json!({"request_id":request_id}).to_string()))
            .unwrap();
        let response = router(app.clone()).oneshot(sent).await.unwrap();
        let status = response.status();
        let body = axum::body::to_bytes(response.into_body(), 64 * 1024)
            .await
            .unwrap();
        let body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
        (status, body)
    };
    let unknown = press(&uuid(), &request).await;
    assert_eq!(unknown.0, StatusCode::NOT_FOUND);
    // An ordinary chat, another client's chat, a hidden chat and an unknown request answer the
    // same as an unknown chat.
    let ordinary = conversation(&app).await;
    let hidden = chat_of(&app, "tools", "mcp_tools").await;
    let mut record = app
        .store
        .get(&key("session", &hidden))
        .await
        .unwrap()
        .unwrap();
    record["designer_hidden"] = json!(true);
    sqlx::query("UPDATE docs SET value=? WHERE key=?")
        .bind(app.store.encode_user_record(&record).unwrap())
        .bind(key("session", &hidden))
        .execute(&app.store.pool)
        .await
        .unwrap();
    for sid in [&ordinary, &others, &hidden] {
        assert_eq!(press(sid, &request).await, unknown);
    }
    assert_eq!(press(&later, "nothing").await, unknown);
    // Another person's chat with the same client: this account cannot end that hold.
    let account = app.store.create_guest_account().await.unwrap();
    let guest = app
        .store
        .for_user(account["user_id"].as_str().unwrap())
        .await
        .unwrap();
    let outside = json!({"connection_id":"theirs","way":"a2a"});
    let theirs = webagent_person_requests::hold::hold(&guest, "client", "their-chat", &outside)
        .await
        .unwrap();
    assert_eq!(press("their-chat", &theirs).await, unknown);
    assert_eq!(press(&later, &theirs).await, unknown);
    assert!(hold_of(&app, &later).await.is_some());

    let done = (StatusCode::OK, json!({"state":"completed"}));
    for _ in 0..2 {
        assert_eq!(press(&later, &request).await, done);
        assert_eq!(hold_of(&app, &direct).await, None);
    }
    let standing = webagent_person_requests::hold::standing(&guest)
        .await
        .unwrap();
    assert_eq!(standing.len(), 1);
}

#[tokio::test]
async fn a_typed_stop_holds_the_client_with_and_without_work_in_the_chat() {
    let (_root, app) = desk().await;
    let direct = chat_of(&app, "tools", "mcp_tools").await;
    let asked = chat_of(&app, "asks", "a2a").await;
    let elsewhere = run(&app, &asked, Some("asks"), "ask", "running").await;
    // Nothing runs in the direct chat itself.
    let stopped = say(&app, &direct, "one", "stop").await;
    assert_eq!(stopped["stopped"], "outside_agent");
    assert_eq!(say(&app, &direct, "one", "stop").await, stopped);
    assert_eq!(status_of(&app, &elsewhere).await, "cancelled");
    let request = hold_of(&app, &direct).await.expect("held");
    webagent_person_requests::hold::release(&app.store, &request)
        .await
        .unwrap();
    // A repeat of the old request does not stop it again.
    say(&app, &direct, "one", "stop").await;
    assert_eq!(hold_of(&app, &direct).await, None);

    let here = run(&app, &asked, Some("asks"), "ask", "running").await;
    say(&app, &asked, "two", "Please stop.").await;
    assert_eq!(status_of(&app, &here).await, "cancelled");
    assert!(hold_of(&app, &asked).await.is_some());
    assert!(messages::unread(&app.store, &direct)
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn a_stop_reaches_the_connection_at_work_when_the_chat_began_with_another() {
    let (_root, app) = desk().await;
    connection(&app, "other", "elsewhere.example", "a2a").await;
    let sid = chat_of(&app, "asks", "a2a").await;
    let elsewhere = conversation(&app).await;
    let here = run(&app, &sid, Some("other"), "ask", "running").await;
    let same_client = run(&app, &elsewhere, Some("other"), "child", "running").await;
    press_stop(&app, &sid).await;
    assert_eq!(status_of(&app, &here).await, "cancelled");
    assert_eq!(status_of(&app, &same_client).await, "cancelled");
}

#[tokio::test]
async fn someone_who_only_joined_the_chat_does_not_hold_the_owners_agent() {
    let (_root, app) = desk().await;
    let direct = chat_of(&app, "tools", "mcp_tools").await;
    let asked = chat_of(&app, "asks", "a2a").await;
    let elsewhere = run(&app, &asked, Some("asks"), "ask", "running").await;
    let mut joined = app.clone();
    joined.chat_actor = Some("someone-else".into());
    press_stop(&joined, &direct).await;
    assert_eq!(hold_of(&app, &direct).await, None);
    assert_eq!(status_of(&app, &elsewhere).await, "running");
}

/// Signs `user` in; the cookie of that sign-in.
async fn signed_in(app: &App, user: &str) -> String {
    let account = app.store.account_by_id(user).await.unwrap().unwrap();
    let token = crate::runtime_tests::new_cookie();
    app.store
        .put_account_doc(
            &format!("auth:{}", digest(&json!(token))),
            &json!({"user_id":user,"csrf":"fixture","expires":now()+3600,
                "generation":account["generation"]}),
        )
        .await
        .unwrap();
    format!("v3_session={token}")
}

/// Sends one request of `user` about their own connections through the whole router.
async fn as_person(app: &App, user: &str, method: &str, path: &str) -> (StatusCode, Value) {
    routed(app, user, method, &format!("/outside-connections{path}")).await
}

async fn routed(app: &App, user: &str, method: &str, path: &str) -> (StatusCode, Value) {
    let sent = Request::builder()
        .method(method)
        .uri(format!("/api/v3{path}"))
        .header("cookie", signed_in(app, user).await)
        .header("x-csrf-token", "fixture")
        .body(Body::empty())
        .unwrap();
    let response = router(app.clone()).oneshot(sent).await.unwrap();
    let status = response.status();
    let body = axum::body::to_bytes(response.into_body(), 64 * 1024)
        .await
        .unwrap();
    (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
}

async fn stopped_at(app: &App, id: &str) -> Option<i64> {
    sqlx::query_scalar("SELECT stopped_at FROM outside_connections WHERE id=?")
        .bind(id)
        .fetch_one(&app.store.app_pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn cancel_ends_one_connection_with_its_work_and_spares_the_persons_own_run() {
    let (_root, app) = desk().await;
    let direct = chat_of(&app, "tools", "mcp_tools").await;
    let asked = chat_of(&app, "asks", "a2a").await;
    let mut its = Vec::new();
    for status in ["queued", "running", "waiting_approval"] {
        its.push(run(&app, &direct, Some("tools"), "call", status).await);
    }
    let own_chat = conversation(&app).await;
    its.push(run(&app, &own_chat, Some("tools"), "child", "running").await);
    let own = run(&app, &direct, None, "", "running").await;
    let of_another = run(&app, &asked, Some("asks"), "ask", "running").await;
    let (panel, _) = question(&app, &direct).await;
    sqlx::query(
        "INSERT INTO handover_pages(token_hash,user_id,generation,session_id,agent_id,\
         connection_id,created_at,expires_at) VALUES(x'01','admin','g',?,'shared_default','tools',\
         1,4000000000)",
    )
    .bind(&direct)
    .execute(&app.store.app_pool)
    .await
    .unwrap();

    let ended = (StatusCode::OK, json!({"ended":true,"stopping":false}));
    assert_eq!(as_person(&app, "admin", "DELETE", "/tools").await, ended);
    for id in &its {
        assert_eq!(status_of(&app, id).await, "cancelled");
    }
    assert_eq!(status_of(&app, &own).await, "running");
    assert_eq!(status_of(&app, &of_another).await, "running");
    // Its question no longer waits on the person's screen.
    let card = app.store.get(&panel).await.unwrap().unwrap();
    assert_eq!(card["artifact"]["lifecycle"]["user_state"], "dismissed");
    let open_pages: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM handover_pages WHERE ended_at IS NULL")
            .fetch_one(&app.store.app_pool)
            .await
            .unwrap();
    assert_eq!(open_pages, 0);
    // Pressed again, and in a list that was still open elsewhere.
    assert_eq!(as_person(&app, "admin", "DELETE", "/tools").await, ended);
    let chat = app.store.get(&key("session", &direct)).await.unwrap();
    assert!(chat.is_some_and(|chat| chat["status"] != "deleted"));
    let (status, list) = as_person(&app, "admin", "GET", "").await;
    assert_eq!(status, StatusCode::OK);
    let left = list["connections"].as_array().unwrap();
    assert!(left.iter().all(|one| one["id"] != "tools"));
}

#[tokio::test]
async fn who_manages_the_agent_cancels_there_and_nobody_else_touches_a_token() {
    let (_root, app) = desk().await;
    connection(&app, "fixed", "token:1", "mcp_tools").await;
    let member = app
        .store
        .create_user_account("member", "fixture-only-password-hash")
        .await
        .unwrap()["user_id"]
        .as_str()
        .unwrap()
        .to_owned();
    app.store
        .update_account_access(&member, 1, crate::access::AccountStatus::Active, "free")
        .await
        .unwrap();
    let on_agent = |id: &str| format!("/outside-agents/agents/{AGENT}/connections/{id}");
    let (status, _) = routed(&app, &member, "DELETE", &on_agent("fixed")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let replace = "/outside-tokens/fixed/replace";
    let (status, _) = routed(&app, &member, "POST", replace).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // Neither attempt ended a connection or made one.
    let rows = "SELECT COUNT(*),COUNT(ended_at) FROM outside_connections";
    let count: (i64, i64) = sqlx::query_as(rows)
        .fetch_one(&app.store.app_pool)
        .await
        .unwrap();
    assert_eq!(count, (3, 0));

    let sid = chat_of(&app, "tools", "mcp_tools").await;
    // One of the member's own, cancelled by the agent's owner.
    sqlx::query("UPDATE outside_connections SET user_id=? WHERE id='asks'")
        .bind(&member)
        .execute(&app.store.app_pool)
        .await
        .unwrap();
    let elsewhere = "/outside-agents/agents/another/connections/asks";
    let (status, _) = routed(&app, "admin", "DELETE", elsewhere).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let ended = (StatusCode::OK, json!({"ended":true,"stopping":false}));
    let cancelled = routed(&app, "admin", "DELETE", &on_agent("asks")).await;
    assert_eq!(cancelled, ended);
    // The owner's own, on the same page: its running call stops.
    let call = run(&app, &sid, Some("tools"), "call", "running").await;
    let cancelled = routed(&app, "admin", "DELETE", &on_agent("tools")).await;
    assert_eq!(cancelled, ended);
    assert_eq!(status_of(&app, &call).await, "cancelled");
    let reasons: Vec<(String, Option<String>)> =
        sqlx::query_as("SELECT id,end_reason FROM outside_connections ORDER BY id")
            .fetch_all(&app.store.app_pool)
            .await
            .unwrap();
    let reason = |text: &str| Some(text.to_owned());
    assert_eq!(
        reasons,
        [
            ("asks".into(), reason("manager")),
            ("fixed".into(), None),
            ("tools".into(), reason("person")),
        ]
    );
}

#[tokio::test]
async fn only_the_person_sees_and_cancels_a_connection() {
    let (_root, app) = desk().await;
    let unknown = as_person(&app, "admin", "DELETE", "/no-such-connection").await;
    assert_eq!(unknown.0, StatusCode::NOT_FOUND);
    let member = app
        .store
        .create_user_account("member", "fixture-only-password-hash")
        .await
        .unwrap()["user_id"]
        .as_str()
        .unwrap()
        .to_owned();
    app.store
        .update_account_access(&member, 1, crate::access::AccountStatus::Active, "free")
        .await
        .unwrap();
    assert_eq!(as_person(&app, &member, "DELETE", "/tools").await, unknown);
    let (status, list) = as_person(&app, &member, "GET", "").await;
    assert_eq!((status, &list["connections"]), (StatusCode::OK, &json!([])));
    // An administrator has no way to another person's connection either.
    sqlx::query("UPDATE outside_connections SET user_id=? WHERE id='asks'")
        .bind(&member)
        .execute(&app.store.app_pool)
        .await
        .unwrap();
    assert_eq!(as_person(&app, "admin", "DELETE", "/asks").await, unknown);
    let open: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM outside_connections WHERE ended_at IS NULL")
            .fetch_one(&app.store.app_pool)
            .await
            .unwrap();
    assert_eq!(open, 2);
    // Their own they may let go on after a Stop, and cancel.
    let mut theirs = app.clone();
    theirs.store = app.store.for_user(&member).await.unwrap();
    let chat = json!({"id":"their-chat","agent_id":AGENT,"status":"active",
        "outside_agent":{"connection_id":"asks","line_id":"asks","way":"a2a"}});
    theirs
        .store
        .put(&key("session", "their-chat"), &chat)
        .await
        .unwrap();
    webagent_outside_agents_host::stopped(&theirs.store, "their-chat", &chat, Vec::new())
        .await
        .unwrap();
    let request = hold_of(&theirs, "their-chat").await.expect("held");
    let sent = Request::builder()
        .method("POST")
        .uri("/api/v3/outside-agents/chats/their-chat/continue")
        .header("cookie", signed_in(&app, &member).await)
        .header("x-csrf-token", "fixture")
        .header("content-type", "application/json")
        .body(Body::from(json!({"request_id":request}).to_string()))
        .unwrap();
    let response = router(app.clone()).oneshot(sent).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(hold_of(&theirs, "their-chat").await, None);
    let ended = (StatusCode::OK, json!({"ended":true,"stopping":false}));
    assert_eq!(as_person(&app, &member, "DELETE", "/asks").await, ended);

    app.store.set_registration_policy("open").unwrap();
    let guest = app.store.create_guest_account().await.unwrap();
    let guest = guest["user_id"].as_str().unwrap();
    for (method, path) in [("GET", ""), ("DELETE", "/tools")] {
        let refused = as_person(&app, guest, method, path).await;
        assert_eq!(refused.0, StatusCode::FORBIDDEN, "{method}");
    }
}

#[tokio::test]
async fn the_minute_pass_finishes_a_cancel_that_was_cut_off() {
    let (_root, app) = desk().await;
    let direct = chat_of(&app, "tools", "mcp_tools").await;
    let its = run(&app, &direct, Some("tools"), "call", "waiting_approval").await;
    let at = i64::try_from(now()).unwrap();
    let person = webagent_outside_agents::EndReason::Person;
    let ended = webagent_outside_agents_host::end(&app.store, "tools", person, at).await;
    assert!(ended.unwrap());
    assert_eq!(status_of(&app, &its).await, "waiting_approval");
    webagent_outside_agents_host::stop_ended(&app)
        .await
        .unwrap();
    assert_eq!(status_of(&app, &its).await, "cancelled");
    assert!(stopped_at(&app, "tools").await.is_some());
    assert_eq!(stopped_at(&app, "asks").await, None);
}

/// Nobody but the account can use its connection, so an unreadable one is listed by its ID, its
/// ended work is stopped, and the connections after it are too.
#[tokio::test]
async fn an_unreadable_account_holds_up_no_other_connection() {
    let (_root, app) = desk().await;
    let broken = super::unreadable_sweeps_tests::operator(&app, "broken").await;
    connection(&app, "zz-last", "claude.ai", "a2a").await;
    for id in ["asks", "tools"] {
        sqlx::query("UPDATE outside_connections SET user_id=? WHERE id=?")
            .bind(&broken)
            .bind(id)
            .execute(&app.store.app_pool)
            .await
            .unwrap();
    }
    let mut caller = app.clone();
    caller.store = app.store.for_user(&broken).await.unwrap();
    let sid = chat_of(&caller, "asks", "a2a").await;
    let work = run(&caller, &sid, Some("asks"), "ask", "running").await;
    super::unreadable_account_tests::damage(&app.store, &broken).await;
    let path = format!("/outside-agents/agents/{AGENT}/connections");
    let (status, list) = routed(&app, "admin", "GET", &path).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    let rows = list["connections"].as_array().unwrap();
    let theirs = rows.iter().find(|row| row["id"] == "asks").unwrap();
    assert_eq!(theirs["paused"], "no_access");
    let name = theirs["person"]["username"].as_str().unwrap();
    assert!(name.contains(&broken), "{name}");
    assert!(rows.iter().any(|row| row["id"] == "zz-last"));

    let at = i64::try_from(now()).unwrap();
    for id in ["asks", "zz-last"] {
        let person = webagent_outside_agents::EndReason::Person;
        let ended = webagent_outside_agents_host::end(&app.store, id, person, at).await;
        assert!(ended.unwrap());
    }
    webagent_outside_agents_host::stop_ended(&app)
        .await
        .unwrap();
    for id in ["asks", "zz-last"] {
        assert!(stopped_at(&app, id).await.is_some(), "{id}");
    }
    assert_ne!(status_of(&caller, &work).await, "running");
    assert_eq!(stopped_at(&app, "tools").await, None);
}
