//! Runtime acceptance tests: the A2A address of an agent from the request to the answer
//! (docs/outside-agents/protocols.md, section 7).
use super::*;
use crate::api::outside_port::Chats;
use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use webagent_files_host_storage::attachments::AttachmentStoreExt as _;
use webagent_outside_agents::{Connection, EndReason, Way};
use webagent_outside_protocols::{a2a_router, schema};

const ADDRESS: &str = "/a/shared_default/a2a";

/// The app as an outside agent that signed in sees it.
struct Outside {
    _root: TempDir,
    app: App,
    from: Connection,
    token: String,
}

fn addresses(app: &App) -> Router {
    a2a_router(&Chats, || Some("https://app.example".into())).with_state(app.clone())
}

async fn answer(app: &App, request: Request<Body>) -> (StatusCode, Vec<u8>) {
    let response = addresses(app).oneshot(request).await.unwrap();
    let status = response.status();
    let body = axum::body::to_bytes(response.into_body(), 4 << 20).await;
    (status, body.unwrap().to_vec())
}

async fn card(app: &App, agent: &str) -> (StatusCode, Value) {
    let address = format!("/a/{agent}/a2a/.well-known/agent-card.json");
    let request = Request::get(address).body(Body::empty()).unwrap();
    let (status, body) = answer(app, request).await;
    (status, serde_json::from_slice(&body).unwrap())
}

impl Outside {
    async fn new() -> Self {
        Self::by(Way::A2a).await
    }

    async fn by(way: Way) -> Self {
        let (root, app) = fixture().await;
        schema(&app.store.app_pool).await.unwrap();
        let (from, token) = connected_with_token(&app, way).await;
        Self {
            _root: root,
            app,
            from,
            token,
        }
    }

    fn request(&self, address: &str, method: &str, params: &Value) -> Request<Body> {
        let body = json!({"jsonrpc":"2.0","id":"r1","method":method,"params":params});
        Request::post(address)
            .header("authorization", format!("Bearer {}", self.token))
            .header("content-type", "application/json")
            .header("a2a-version", "1.0")
            .body(Body::from(body.to_string()))
            .unwrap()
    }

    async fn call(&self, method: &str, params: Value) -> Value {
        let (status, body) = answer(&self.app, self.request(ADDRESS, method, &params)).await;
        assert_eq!(status, StatusCode::OK);
        let answer: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(
            (&answer["jsonrpc"], &answer["id"]),
            (&json!("2.0"), &json!("r1"))
        );
        answer
    }

    async fn done(&self, method: &str, params: Value) -> Value {
        let answer = self.call(method, params).await;
        assert!(answer["error"].is_null(), "{answer}");
        answer["result"].clone()
    }

    /// The code and the reason of the refusal.
    async fn refused(&self, method: &str, params: Value) -> (i64, String) {
        let answer = self.call(method, params).await;
        let error = &answer["error"];
        let reason = error["data"][0]["reason"].as_str().unwrap_or_default();
        (error["code"].as_i64().expect("refused"), reason.to_owned())
    }

    /// The task of a message that is not waited for.
    async fn send(&self, id: &str, parts: Value) -> Value {
        self.done("SendMessage", message(id, parts)).await["task"].clone()
    }

    async fn run_of(&self, task: &Value) -> String {
        sqlx::query_scalar("SELECT run_id FROM outside_ask WHERE id=?")
            .bind(task["id"].as_str())
            .fetch_one(&self.app.store.app_pool)
            .await
            .unwrap()
    }

    /// Open the events of `task`; the body is read by the caller.
    async fn events(&self, task: &Value) -> Body {
        let params = json!({"id":task["id"]});
        let request = self.request(ADDRESS, "SubscribeToTask", &params);
        let response = addresses(&self.app).oneshot(request).await.unwrap();
        assert_eq!(response.headers()["content-type"], "text/event-stream");
        response.into_body()
    }
}

fn message(id: &str, parts: Value) -> Value {
    json!({"message":{"messageId":id,"role":"ROLE_USER","parts":parts},
        "configuration":{"returnImmediately":true}})
}

/// Every result of an event stream that has ended.
async fn told(body: Body) -> Vec<Value> {
    let body = axum::body::to_bytes(body, 1 << 20).await.unwrap();
    String::from_utf8(body.to_vec())
        .unwrap()
        .lines()
        .filter_map(|line| line.strip_prefix("data:"))
        .map(|data| serde_json::from_str::<Value>(data).unwrap()["result"].clone())
        .collect()
}

/// Let the engine finish `run` with the answer "Forty-two.".
async fn finish(app: &App, run: &str) {
    use axum::routing::post;
    let event = json!({"type":"response.completed","response":{
        "status":"completed","output":[{"type":"message","role":"assistant",
        "content":[{"type":"output_text","text":"Forty-two."}]}]}});
    let mock = Router::new().route(
        "/responses",
        post(move || async move {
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
    let mut app = app.clone();
    app.provider = provider::Provider::for_test(format!("http://{address}/responses"));
    running(&app, run, "asked").await;
    let stop = CancellationToken::new();
    execute_run(app.clone(), run.to_owned(), "asked".into(), stop)
        .await
        .unwrap();
    assert_eq!(app.run(run).await.unwrap()["status"], "completed");
    server.abort();
}

#[tokio::test]
async fn the_public_card_never_tells_which_agents_exist() {
    let outside = Outside::new().await;
    let app = &outside.app;
    let (status, known) = card(app, "shared_default").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(known["name"], "WebAgent agent");
    assert_eq!(known["capabilities"]["pushNotifications"], false);
    assert_eq!(
        known["supportedInterfaces"][0]["url"],
        format!("https://app.example{ADDRESS}")
    );
    let (status, unknown) = card(app, "never-made").await;
    assert_eq!(status, StatusCode::OK);
    let same = known.to_string().replace("shared_default", "never-made");
    assert_eq!(unknown.to_string(), same);
    assert_eq!(card(app, "Not%20an%20id").await.0, StatusCode::NOT_FOUND);

    let full = outside.done("GetExtendedAgentCard", json!({})).await;
    assert_ne!(full["name"], known["name"]);
    switches(app, Way::A2a, false, true).await;
    assert_eq!(card(app, "shared_default").await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_message_becomes_a_task_that_ends_with_the_answer() {
    let outside = Outside::new().await;
    let hello = json!([{"text":"What is the answer?"}]);
    let task = outside.send("m-1", hello.clone()).await;
    assert_eq!(task["status"]["state"], "TASK_STATE_SUBMITTED");
    assert_eq!(task["artifacts"], json!([]));
    assert!(task.get("history").is_none());
    let run = outside.run_of(&task).await;
    finish(&outside.app, &run).await;

    let read = json!({"id":task["id"],"historyLength":5});
    let ended = outside.done("GetTask", read).await;
    assert_eq!(ended["status"]["state"], "TASK_STATE_COMPLETED");
    assert_eq!(ended["contextId"], task["contextId"]);
    let artifacts = json!([{"artifactId":"answer","parts":[{"text":"Forty-two."}]}]);
    assert_eq!(ended["artifacts"], artifacts);
    let asked = &ended["history"][0];
    assert_eq!(asked["role"], "ROLE_USER");
    assert_eq!(asked["parts"][0]["text"], "What is the answer?");

    // The same message again, now waited for, is the same task and starts nothing.
    let mut again = message("m-1", hello);
    again["configuration"] = Value::Null;
    let again = outside.done("SendMessage", again).await["task"].clone();
    assert_eq!(
        (&again["id"], &again["artifacts"]),
        (&task["id"], &artifacts)
    );
    let other = message("m-1", json!([{"text":"Something else"}]));
    assert_eq!(outside.refused("SendMessage", other).await.0, -32602);
    assert_eq!(outside.app.store.list("run:").await.unwrap().len(), 1);

    let mut over = message("m-2", json!([{"text":"And?"}]));
    over["message"]["taskId"] = task["id"].clone();
    let (code, _) = outside.refused("SendMessage", over).await;
    assert_eq!(code, -32004);
    for (method, code) in [("CancelTask", -32002), ("SubscribeToTask", -32004)] {
        let (found, _) = outside.refused(method, json!({"id":task["id"]})).await;
        assert_eq!(found, code, "{method}");
    }

    // The next question in the same context is a task of its own.
    let mut next = message("m-3", json!([{"text":"Why?"}]));
    next["message"]["contextId"] = task["contextId"].clone();
    let next = outside.done("SendMessage", next).await["task"].clone();
    assert_ne!(next["id"], task["id"]);
    assert_eq!(next["contextId"], task["contextId"]);
    let mut busy = message("m-4", json!([{"text":"And now?"}]));
    busy["message"]["contextId"] = task["contextId"].clone();
    let busy = outside.call("SendMessage", busy).await["error"]["data"][0].clone();
    assert_eq!(busy["reason"], "CONTEXT_BUSY");
    assert_eq!(busy["metadata"]["taskId"], next["id"]);

    let first = outside.done("ListTasks", json!({"pageSize":1})).await;
    assert_eq!(
        (&first["totalSize"], &first["pageSize"]),
        (&json!(2), &json!(1))
    );
    assert!(first["tasks"][0].get("artifacts").is_none());
    let more = json!({"pageSize":1,"pageToken":first["nextPageToken"],"includeArtifacts":true});
    let second = outside.done("ListTasks", more).await;
    assert_eq!(second["nextPageToken"], "");
    assert_ne!(second["tasks"][0]["id"], first["tasks"][0]["id"]);
    let ended = json!({"status":"TASK_STATE_COMPLETED"});
    let ended = outside.done("ListTasks", ended).await;
    assert_eq!(ended["totalSize"], 1);
    assert_eq!(ended["tasks"][0]["id"], task["id"]);
}

#[tokio::test]
async fn a_stream_tells_the_task_its_changes_and_the_answer() {
    let outside = Outside::new().await;
    let task = outside.send("m-1", json!([{"text":"Hello"}])).await;
    let events = tokio::spawn(told(outside.events(&task).await));
    finish(&outside.app, &outside.run_of(&task).await).await;
    let events = events.await.unwrap();
    assert_eq!(events[0]["task"]["id"], task["id"]);
    let [.., answer, end] = events.as_slice() else {
        panic!("too few events: {events:?}");
    };
    let answer = &answer["artifactUpdate"];
    assert_eq!(answer["artifact"]["parts"][0]["text"], "Forty-two.");
    assert_eq!(
        (&answer["append"], &answer["lastChunk"]),
        (&json!(false), &json!(true))
    );
    let end = &end["statusUpdate"];
    assert_eq!(end["status"]["state"], "TASK_STATE_COMPLETED");
    assert_eq!(end["contextId"], task["contextId"]);
}

#[tokio::test]
async fn a_message_that_is_waited_for_answers_when_its_task_ends() {
    let outside = Arc::new(Outside::new().await);
    let waiting = tokio::spawn({
        let outside = outside.clone();
        async move {
            let mut hello = message("m-1", json!([{"text":"Hello"}]));
            hello["configuration"] = Value::Null;
            outside.done("SendMessage", hello).await
        }
    });
    // A task is listed a moment before its run exists, and only a run can be stopped.
    let admitted = "SELECT COUNT(*) FROM outside_ask WHERE run_id IS NOT NULL";
    while sqlx::query_scalar::<_, i64>(admitted)
        .fetch_one(&outside.app.store.app_pool)
        .await
        .unwrap()
        == 0
    {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let task = outside.done("ListTasks", json!({})).await["tasks"][0].clone();
    assert!(!waiting.is_finished());
    let ended = outside.done("CancelTask", json!({"id":task["id"]})).await;
    assert_eq!(ended["status"]["state"], "TASK_STATE_CANCELED");
    let answer = waiting.await.unwrap();
    assert_eq!(answer["task"]["id"], task["id"]);
    assert_eq!(answer["task"]["status"]["state"], "TASK_STATE_CANCELED");
}

#[tokio::test]
async fn open_answers_end_in_silence_when_the_connection_ends() {
    let outside = Outside::new().await;
    let task = outside.send("m-1", json!([{"text":"Hello"}])).await;
    let events = tokio::spawn(told(outside.events(&task).await));
    let (store, id) = (&outside.app.store, &outside.from.id);
    let at = i64::try_from(now()).unwrap();
    let ended = webagent_outside_agents_host::end(store, id, EndReason::Person, at);
    assert!(ended.await.unwrap());
    let events = tokio::time::timeout(std::time::Duration::from_secs(20), events);
    let events = events.await.unwrap().unwrap();
    assert_eq!(events.len(), 1, "only the first event: {events:?}");
    let request = outside.request(ADDRESS, "GetTask", &json!({"id":task["id"]}));
    assert_eq!(
        answer(&outside.app, request).await.0,
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn a_task_of_somebody_else_is_as_unknown_as_one_that_never_was() {
    let outside = Outside::new().await;
    let task = outside.send("m-1", json!([{"text":"Mine"}])).await;
    sqlx::query("UPDATE outside_ask SET line_id='another-line'")
        .execute(&outside.app.store.app_pool)
        .await
        .unwrap();
    for method in ["GetTask", "CancelTask", "SubscribeToTask"] {
        let theirs = outside.call(method, json!({"id":task["id"]})).await;
        let never = outside.call(method, json!({"id":"never-made"})).await;
        assert_eq!(theirs, never, "{method}");
        assert_eq!(theirs["error"]["code"], -32001);
    }
    let list = outside.done("ListTasks", json!({})).await;
    assert_eq!(
        (&list["tasks"], &list["totalSize"]),
        (&json!([]), &json!(0))
    );
    let own = conversation(&outside.app).await;
    let mut answers = Vec::new();
    for (id, context) in [("m-2", own.as_str()), ("m-3", "never-made")] {
        let mut sent = message(id, json!([{"text":"Go on"}]));
        sent["message"]["contextId"] = json!(context);
        answers.push(outside.call("SendMessage", sent).await);
    }
    assert_eq!(answers[0], answers[1]);
    let reason = &answers[0]["error"]["data"][0]["reason"];
    assert_eq!(reason, "CONTEXT_NOT_FOUND");
}

#[tokio::test]
async fn a_token_opens_its_own_address_alone_and_other_requests_start_nothing() {
    let outside = Outside::new().await;
    let app = &outside.app;
    let hello = message("m-1", json!([{"text":"Hello"}]));
    let elsewhere = outside.request("/a/never-made/a2a", "SendMessage", &hello);
    assert_eq!(answer(app, elsewhere).await.0, StatusCode::UNAUTHORIZED);
    let mut unsigned = outside.request(ADDRESS, "SendMessage", &hello);
    unsigned.headers_mut().remove("authorization");
    assert_eq!(answer(app, unsigned).await.0, StatusCode::UNAUTHORIZED);
    let mut old = outside.request(ADDRESS, "SendMessage", &hello);
    old.headers_mut().remove("a2a-version");
    let (_, old) = answer(app, old).await;
    let old: Value = serde_json::from_slice(&old).unwrap();
    assert_eq!(old["error"]["code"], -32009);
    for (method, code) in [
        ("message/send", -32601),
        ("CreateTaskPushNotificationConfig", -32003),
        ("GetTask", -32602),
    ] {
        let (found, _) = outside.refused(method, json!({})).await;
        assert_eq!(found, code, "{method}");
    }
    let wrong = [
        json!({"pageSize":0}),
        json!({"pageSize":101}),
        json!({"pageToken":"?"}),
        json!({"status":"done"}),
        json!({"statusTimestampAfter":"yesterday"}),
    ];
    for params in wrong {
        assert_eq!(outside.refused("ListTasks", params).await.0, -32602);
    }
    switches(app, Way::A2a, true, false).await;
    let paused = outside.request(ADDRESS, "SendMessage", &hello);
    assert_eq!(answer(app, paused).await.0, StatusCode::FORBIDDEN);
    assert!(app.store.list("run:").await.unwrap().is_empty());

    let mcp = Outside::by(Way::McpAgent).await;
    let request = mcp.request(ADDRESS, "SendMessage", &hello);
    assert_eq!(answer(&mcp.app, request).await.0, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn files_travel_both_ways_and_a_refused_message_leaves_none() {
    let outside = Outside::new().await;
    let store = &outside.app.store;
    let bytes = STANDARD.encode("Source fact 42");
    let file = json!({"raw":bytes,"mediaType":"text/plain","filename":"note.txt"});
    let task = outside.send("m-1", json!([file.clone()])).await;
    let run = outside.run_of(&task).await;
    let kept = store
        .get(&webagent_files::message_files_key(&run))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(kept[0]["name"], "note.txt");

    // The context is busy: the file stored for the message goes again.
    let mut busy = message("m-2", json!([file]));
    busy["message"]["contextId"] = task["contextId"].clone();
    let (_, reason) = outside.refused("SendMessage", busy).await;
    assert_eq!(reason, "CONTEXT_BUSY");
    assert_eq!(store.list("attachment:").await.unwrap().len(), 1);

    finish(&outside.app, &run).await;
    let mut large = kept[0].clone();
    large["name"] = json!("film.mp4");
    large["bytes"] = json!(2 << 20);
    let link = json!({"session_id":task["contextId"],"files":[kept[0],large]});
    store
        .put(&webagent_files::reply_files_key(&run), &link)
        .await
        .unwrap();
    let ended = outside.done("GetTask", json!({"id":task["id"]})).await;
    let parts = &ended["artifacts"][0]["parts"];
    let small = json!({"raw":bytes,"mediaType":"text/plain","filename":"note.txt"});
    assert_eq!(parts[1], small);
    let named = parts[2]["text"].as_str().unwrap();
    assert!(named.contains("film.mp4") && named.contains("app chat"));
    let record = store
        .get(&webagent_files::attachment_key(
            kept[0]["id"].as_str().unwrap(),
        ))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        store.attachment_bytes(&record).await.unwrap(),
        b"Source fact 42"
    );
}
