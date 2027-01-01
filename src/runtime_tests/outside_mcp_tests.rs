//! Runtime acceptance tests: "ask the agent" over MCP, from the HTTP request to its answer
//! (docs/outside-agents/protocols.md, sections 2 to 6).
use super::*;
use crate::api::outside_calls_port::Tools;
use crate::api::outside_port::Chats;
use std::time::Duration;
use webagent_access_host_storage::AccessRepositoryStore;
use webagent_outside_agents::{Connection, Way};
use webagent_outside_protocols::schema;

const CURRENT: &str = "2026-07-28";

/// The address as the app mounts it, with a public address of its own.
fn address(app: &App) -> Router {
    webagent_outside_protocols::router(&Chats, &Tools, || Some("https://app.example".into()))
        .with_state(app.clone())
}

/// The fixture's app with one connection and its token; a call waits `wait` seconds.
async fn desk(wait: u32) -> (TempDir, App, Connection, String) {
    let (root, app) = fixture().await;
    schema(&app.store.app_pool).await.unwrap();
    let (connection, token) = connected_with_token(&app, Way::McpAgent).await;
    set(&app, "answer_wait_seconds", wait);
    (root, app, connection, token)
}

fn set(app: &App, name: &str, value: u32) {
    let mut policy = app.store.read_access_policy().unwrap();
    policy["outside_agents"][name] = json!(value);
    app.store.write_access_policy(&policy).unwrap();
}

/// One request; `current` is written in the form of 2026-07-28, else in the older one.
fn message(token: &str, current: bool, method: &str, params: Value) -> Request<Body> {
    let mut params = params;
    let mut request = Request::builder()
        .method("POST")
        .uri("/agent/helper/mcp")
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json");
    if current {
        params["_meta"] = json!({"io.modelcontextprotocol/protocolVersion":CURRENT,
            "io.modelcontextprotocol/clientCapabilities":{}});
        request = request
            .header("mcp-protocol-version", CURRENT)
            .header("mcp-method", method);
        if let Some(name) = params["name"].as_str() {
            request = request.header("mcp-name", name);
        }
    }
    let body = json!({"jsonrpc":"2.0","id":1,"method":method,"params":params});
    request.body(Body::from(body.to_string())).unwrap()
}

fn tool(token: &str, current: bool, name: &str, arguments: Value) -> Request<Body> {
    message(
        token,
        current,
        "tools/call",
        json!({"name":name,"arguments":arguments}),
    )
}

async fn respond(app: &App, request: Request<Body>) -> (StatusCode, HeaderMap, Value) {
    let response = address(app).oneshot(request).await.unwrap();
    let (status, headers) = (response.status(), response.headers().clone());
    let body = axum::body::to_bytes(response.into_body(), 1024 * 1024)
        .await
        .unwrap();
    let body = serde_json::from_slice(&body).unwrap_or(Value::Null);
    (status, headers, body)
}

/// The text a tool answered with, and whether it is an error.
async fn said(app: &App, token: &str, name: &str, arguments: Value) -> (String, bool) {
    let (status, _, body) = respond(app, tool(token, true, name, arguments)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let result = &body["result"];
    assert_eq!(result["resultType"], "complete");
    let text = result["content"][0]["text"].as_str().unwrap().to_owned();
    (text, result["isError"].as_bool().unwrap())
}

/// The newest ask and its run.
async fn newest(app: &App) -> Option<(String, String)> {
    sqlx::query_as(
        "SELECT id,run_id FROM outside_ask WHERE run_id IS NOT NULL ORDER BY rowid DESC LIMIT 1",
    )
    .fetch_optional(&app.store.app_pool)
    .await
    .unwrap()
}

/// Wait until an ask is admitted, or its run has `status`.
async fn until(app: &App, status: &str) -> (String, String) {
    for _ in 0..100 {
        if let Some((ask, run)) = newest(app).await {
            if app.run(&run).await.unwrap()["status"] == status {
                return (ask, run);
            }
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("no ask came to {status}");
}

/// A model that always gives `answer`.
async fn model(app: &mut App, answer: String) {
    let event = json!({"type":"response.completed","response":{"status":"completed",
        "output":[{"type":"message","role":"assistant",
            "content":[{"type":"output_text","text":answer}]}]}});
    let body = format!("data: {event}\n\n");
    let reply = axum::routing::post(move || {
        let body = body.clone();
        async move { ([("content-type", "text/event-stream")], body) }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/responses", listener.local_addr().unwrap());
    let mock = Router::new().route("/responses", reply);
    tokio::spawn(async move { axum::serve(listener, mock).await.unwrap() });
    app.provider = provider::Provider::for_test(url);
}

async fn execute(app: &App, run: &str) {
    running(app, run, "asked").await;
    execute_run(
        app.clone(),
        run.to_owned(),
        "asked".into(),
        CancellationToken::new(),
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn both_generations_learn_the_same_three_tools() {
    let (_root, app, _, token) = desk(1).await;
    let (status, _, found) =
        respond(&app, message(&token, true, "server/discover", json!({}))).await;
    assert_eq!(status, StatusCode::OK);
    let found = &found["result"];
    assert_eq!(found["supportedVersions"], json!([CURRENT]));
    assert_eq!(
        found["capabilities"],
        json!({"tools":{},"extensions":{"io.modelcontextprotocol/tasks":{}}})
    );
    assert_eq!(found["cacheScope"], "private");
    assert_eq!(
        found["_meta"]["io.modelcontextprotocol/serverInfo"]["name"],
        webagent_configuration::brand::name()
    );
    let icons = json!([{"src":format!("{}/web/shared-assets/brand/icon-192.png",
        webagent_configuration::brand::public_origin()),"mimeType":"image/png","sizes":["192x192"]}]);
    assert_eq!(
        found["_meta"]["io.modelcontextprotocol/serverInfo"]["icons"],
        icons
    );

    for (asked, served) in [("2025-06-18", "2025-06-18"), ("2024-11-05", "2025-11-25")] {
        let hello = json!({"protocolVersion":asked,"capabilities":{},
            "clientInfo":{"name":"test","version":"1"}});
        let (_, headers, answer) = respond(&app, message(&token, false, "initialize", hello)).await;
        assert_eq!(answer["result"]["protocolVersion"], served);
        assert_eq!(answer["result"]["serverInfo"]["icons"], icons);
        assert!(!headers.contains_key("mcp-session-id"));
        assert_eq!(answer["result"]["instructions"], found["instructions"]);
    }
    let (_, _, pong) = respond(&app, message(&token, false, "ping", json!({}))).await;
    assert_eq!(pong["result"], json!({}));

    let (_, _, new) = respond(&app, message(&token, true, "tools/list", json!({}))).await;
    let (_, _, old) = respond(&app, message(&token, false, "tools/list", json!({}))).await;
    assert_eq!(new["result"]["tools"], old["result"]["tools"]);
    assert_eq!(new["result"]["resultType"], "complete");
    assert_eq!(old["result"].as_object().unwrap().len(), 1);
    let names: Vec<_> = new["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["ask_agent", "cancel_request", "check_request"]);

    // What is not served: another status in each form, the same code.
    for (current, method, status) in [
        (true, "ping", StatusCode::NOT_FOUND),
        (true, "initialize", StatusCode::NOT_FOUND),
        (true, "tasks/list", StatusCode::NOT_FOUND),
        (false, "tasks/get", StatusCode::OK),
        (false, "server/discover", StatusCode::OK),
        (false, "prompts/list", StatusCode::OK),
    ] {
        let (got, _, body) = respond(&app, message(&token, current, method, json!({}))).await;
        assert_eq!(got, status, "{method}");
        assert_eq!(body["error"]["code"], -32601);
        assert_eq!(body["id"], 1);
    }
    let unknown = tool(&token, true, "run_command", json!({}));
    assert_eq!(respond(&app, unknown).await.2["error"]["code"], -32602);
}

#[tokio::test]
async fn a_request_that_is_not_let_in_starts_nothing() {
    let (_root, app, _, token) = desk(1).await;
    let ask = |token: &str| tool(token, true, "ask_agent", json!({"message":"Hello"}));
    let (_, other_way) = connected_with_token(&app, Way::A2a).await;
    // No token of this address, whatever it is, and the answer says where to sign in.
    for wrong in ["", "made-up", other_way.as_str()] {
        let (status, headers, _) = respond(&app, ask(wrong)).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        let challenge = headers["www-authenticate"].to_str().unwrap();
        assert!(challenge
            .contains("https://app.example/.well-known/oauth-protected-resource/agent/helper/mcp"));
    }
    let mut page = ask(&token);
    page.headers_mut()
        .insert("origin", "http://page.example".parse().unwrap());
    assert_eq!(respond(&app, page).await.0, StatusCode::FORBIDDEN);
    let mut get = ask(&token);
    *get.method_mut() = axum::http::Method::GET;
    assert_eq!(respond(&app, get).await.0, StatusCode::METHOD_NOT_ALLOWED);
    let mut batch = message(&token, false, "ping", json!({}));
    *batch.body_mut() = Body::from("[]");
    assert_eq!(respond(&app, batch).await.0, StatusCode::BAD_REQUEST);

    switches(&app, Way::McpAgent, true, false).await;
    assert_eq!(respond(&app, ask(&token)).await.0, StatusCode::FORBIDDEN);
    switches(&app, Way::McpAgent, false, true).await;
    assert_eq!(respond(&app, ask(&token)).await.0, StatusCode::NOT_FOUND);
    switches(&app, Way::McpAgent, true, true).await;
    let nowhere =
        webagent_outside_protocols::router(&Chats, &Tools, || None).with_state(app.clone());
    let answer = nowhere.oneshot(ask(&token)).await.unwrap();
    assert_eq!(answer.status(), StatusCode::NOT_FOUND);
    assert!(newest(&app).await.is_none());
}

#[tokio::test]
async fn an_answer_is_asked_for_and_read_in_parts() {
    let (_root, mut app, _, token) = desk(1).await;
    set(&app, "result_max_chars", 10);
    model(&mut app, "Forty-two, always.".into()).await;
    let (text, error) = said(&app, &token, "ask_agent", json!({"message":"What is it?"})).await;
    let (ask, run) = newest(&app).await.unwrap();
    assert!(!error);
    assert!(text.starts_with(&format!(
        "Still working. Call check_request with request_id \"{ask}\""
    )));
    let (_, chat) = text.split_once(" chat_id: ").unwrap();

    execute(&app, &run).await;
    let (first, error) = said(&app, &token, "check_request", json!({"request_id":ask})).await;
    assert!(!error);
    assert!(first.starts_with("Part 1 of 2."), "{first}");
    assert!(first.ends_with(&format!("\n\nForty-two,\n\nchat_id: {chat}")));
    let next = json!({"request_id":ask,"offset":10});
    let (second, _) = said(&app, &token, "check_request", next).await;
    assert_eq!(
        second,
        format!("Part 2 of 2.\n\n always.\n\nchat_id: {chat}")
    );
    let (kept, error) = said(&app, &token, "cancel_request", json!({"request_id":ask})).await;
    assert!(!error && kept.starts_with("Already finished.\n\nPart 1 of 2."));
}

#[tokio::test]
async fn a_busy_chat_is_refused_and_a_cancelled_one_is_free_again() {
    let (_root, app, _, token) = desk(1).await;
    said(&app, &token, "ask_agent", json!({"message":"One"})).await;
    let (ask, run) = newest(&app).await.unwrap();
    let chat = app.run(&run).await.unwrap()["session_id"].clone();
    let more = json!({"message":"Two","chat_id":chat});
    let (busy, error) = said(&app, &token, "ask_agent", more).await;
    assert!(error && busy.contains(&format!("(request_id \"{ask}\")")));

    // The same message again joins the ask it repeats.
    let again = json!({"message":"Three","chat_id":chat});
    let (stopped, error) = said(&app, &token, "cancel_request", json!({"request_id":ask})).await;
    assert_eq!(
        (stopped, error),
        (
            format!("Cancelled.\n\nchat_id: {}", chat.as_str().unwrap()),
            false
        )
    );
    said(&app, &token, "ask_agent", again.clone()).await;
    let joined = newest(&app).await.unwrap();
    said(&app, &token, "ask_agent", again).await;
    assert_eq!(newest(&app).await.unwrap(), joined);
}

#[tokio::test]
async fn an_id_of_somebody_else_reads_like_one_never_made() {
    let (_root, app, _, token) = desk(1).await;
    said(&app, &token, "ask_agent", json!({"message":"Mine"})).await;
    let (ask, run) = newest(&app).await.unwrap();
    // The ask now belongs to another line of the same person.
    sqlx::query("UPDATE outside_ask SET line_id='another-line'")
        .execute(&app.store.app_pool)
        .await
        .unwrap();
    for name in ["check_request", "cancel_request"] {
        let theirs = said(&app, &token, name, json!({"request_id":ask})).await;
        let unknown = said(&app, &token, name, json!({"request_id":"never-made"})).await;
        assert_eq!(theirs, unknown);
        assert_eq!(theirs, ("Unknown request_id".into(), true));
    }
    assert_eq!(app.run(&run).await.unwrap()["status"], "queued");
    // The person's own chat is none of the outside agent's.
    let own = conversation(&app).await;
    for chat in [json!(own), json!("never-made")] {
        let call = json!({"message":"Go on","chat_id":chat});
        let answer = said(&app, &token, "ask_agent", call).await;
        assert_eq!(answer, ("Unknown chat_id".into(), true));
    }
}

#[tokio::test]
async fn a_client_that_hangs_up_takes_back_only_what_it_just_asked_in_the_current_form() {
    let (_root, app, _, token) = desk(45).await;
    let give_up = |request| {
        let app = app.clone();
        async move {
            let waiting = tokio::spawn(async move { respond(&app, request).await });
            tokio::time::sleep(Duration::from_millis(1500)).await;
            waiting.abort();
        }
    };
    let ask = |current| tool(&token, current, "ask_agent", json!({"message":"Hello"}));
    give_up(ask(false)).await;
    let (first, run) = until(&app, "queued").await;
    // A look at it that is given up stops nothing either.
    give_up(tool(
        &token,
        true,
        "check_request",
        json!({"request_id":first}),
    ))
    .await;
    assert_eq!(app.run(&run).await.unwrap()["status"], "queued");

    give_up(ask(true)).await;
    let (second, _) = until(&app, "cancelled").await;
    assert_ne!(first, second);
    assert_eq!(app.run(&run).await.unwrap()["status"], "queued");
}

#[tokio::test]
async fn a_call_ends_without_an_answer_when_access_ends_meanwhile() {
    let (_root, app, _, token) = desk(45).await;
    let call = tool(&token, false, "ask_agent", json!({"message":"Hello"}));
    let waiting = tokio::spawn({
        let app = app.clone();
        async move { respond(&app, call).await }
    });
    until(&app, "queued").await;
    switches(&app, Way::McpAgent, true, false).await;
    let (status, _, body) = tokio::time::timeout(Duration::from_secs(15), waiting)
        .await
        .expect("the call saw the switch")
        .unwrap();
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(body["result"].is_null());
    assert_eq!(body["id"], 1);
}

#[tokio::test]
async fn a_waiting_request_gives_a_link_for_the_person_and_nothing_to_approve_with() {
    use webagent_person_requests::requests;
    let (root, app, _, token) = desk(1).await;
    said(&app, &token, "ask_agent", json!({"message":"Hello"})).await;
    let (ask, run) = newest(&app).await.unwrap();
    let run = app.run(&run).await.unwrap();
    let request = requests::NewRequest {
        id: "row",
        session_id: run["session_id"].as_str().unwrap(),
        run_id: run["id"].as_str().unwrap(),
        call_id: "call",
        kind: "form",
        outside: &run["outside"],
        expires_at: None,
        tool: "write_component",
        need: "Fill in the form in the chat.",
    };
    let mut tx = app.store.pool.begin().await.unwrap();
    requests::open_in(&mut tx, &app.store, &request)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    let check = json!({"request_id":ask});
    let (text, error) = said(&app, &token, "check_request", check.clone()).await;
    assert!(!error);
    assert!(text.starts_with(
        "This needs the person you are working for: Fill in the form in the chat.\n\
         Give them this link and ask them to open it: https://app.example/handover#"
    ));
    assert!(text.contains(&format!("call check_request with request_id \"{ask}\"")));
    assert!(!text.contains("\"row\""), "the request's own id stays here");
    // The same link again, and another one only when it is asked for.
    assert_eq!(said(&app, &token, "check_request", check).await.0, text);
    let renew = json!({"request_id":ask,"new_link":true});
    let (renewed, _) = said(&app, &token, "check_request", renew).await;
    assert_ne!(renewed, text);

    let secret = |text: &str| {
        let (_, rest) = text.split_once("/handover#").unwrap();
        rest.split_once(' ').unwrap().0.to_owned()
    };
    let mut read = 0;
    let mut folders = vec![root.path().to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else if path.to_string_lossy().contains("app.db") {
                read += 1;
                let bytes = std::fs::read(&path).unwrap();
                for link in [secret(&text), secret(&renewed)] {
                    let found = bytes
                        .windows(link.len())
                        .any(|part| part == link.as_bytes());
                    assert!(!found, "a link is stored as it is");
                }
            }
        }
    }
    assert!(read > 0);
}

#[tokio::test]
async fn an_outside_agent_its_person_stopped_gets_the_link_that_lets_it_go_on() {
    let (_root, app, _, token) = desk(1).await;
    said(&app, &token, "ask_agent", json!({"message":"Hello"})).await;
    let (ask, run) = newest(&app).await.unwrap();
    let chat = app.run(&run).await.unwrap()["session_id"].clone();
    let chat = chat.as_str().unwrap();
    let session = app.store.get(&key("session", chat)).await.unwrap();
    crate::api::session_stop::stop_client(&app, chat, &session.unwrap())
        .await
        .unwrap();
    let (held, error) = said(&app, &token, "ask_agent", json!({"message":"Go on"})).await;
    assert!(!error);
    assert!(held.starts_with("The person stopped this. Ask them."));
    assert!(held.contains("https://app.example/handover#"));
    assert_eq!(newest(&app).await.unwrap().0, ask, "nothing was asked");
    let (stopped, error) = said(&app, &token, "check_request", json!({"request_id":ask})).await;
    assert!(error && stopped.starts_with("This request was cancelled."));
}

#[tokio::test]
async fn too_many_calls_are_told_to_wait_and_too_many_requests_are_refused() {
    let (_root, app, _, token) = desk(1).await;
    set(&app, "calls_per_minute", 1);
    said(&app, &token, "ask_agent", json!({"message":"One"})).await;
    let (ask, _) = newest(&app).await.unwrap();
    let (text, error) = said(&app, &token, "ask_agent", json!({"message":"Two"})).await;
    assert!(error && text.starts_with("Too many calls. Wait "));
    assert_eq!(newest(&app).await.unwrap().0, ask);
    // Reading does not count as a call.
    let (text, _) = said(&app, &token, "check_request", json!({"request_id":ask})).await;
    assert!(text.starts_with("Still working."));

    set(&app, "requests_per_minute", 1);
    let list = message(&token, true, "tools/list", json!({}));
    let (status, headers, _) = respond(&app, list).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert!(headers.contains_key("retry-after"));
}
