//! Runtime acceptance tests: how an outside agent hears over MCP that its person has to act,
//! which goes by what the one request declared (docs/outside-agents/protocols.md, section 6).
use super::outside_tools_tests::{permit, permit_down_to, Desk};
use super::*;
use crate::api::outside_calls_port::Tools;
use crate::api::outside_port::Chats;
use webagent_access_host_storage::AccessRepositoryStore;
use webagent_outside_agents::Way;
use webagent_person_requests::requests;

const CURRENT: &str = "2026-07-28";
const META: &str = "io.modelcontextprotocol";
const TASKS: &str = "io.modelcontextprotocol/tasks";
const NEED: &str = "Fill in the form in the chat.";
const LINK: &str = "https://app.example/handover#";
const FILLED: &str = "What the person filled in in the form you showed them:";

/// What a client can do: go on with a task, and open an address.
type Can = (bool, bool);
const TEXT: Can = (false, false);
const TASK: Can = (true, false);
const URL: Can = (false, true);
const BOTH: Can = (true, true);

fn abilities((tasks, url): Can) -> Value {
    let mut abilities = json!({"elicitation":{"form":{}}});
    if tasks {
        abilities["extensions"] = json!({TASKS:{}});
    }
    if url {
        abilities["elicitation"]["url"] = json!({});
    }
    abilities
}

/// A request of an outside agent whose work has not run yet.
struct Case {
    _root: TempDir,
    app: App,
    token: String,
    /// The tool and the arguments that made the request.
    call: Value,
    id: String,
    run: String,
}

impl Case {
    /// A direct call of a person at `level`.
    async fn tool(level: &str) -> Self {
        let desk = Desk::at(level).await;
        permit_down_to(&desk.app, level, "get_time").await;
        let id = desk.begin("get_time", json!({})).await;
        Self {
            _root: desk._root,
            app: desk.app,
            token: desk.token,
            call: json!({"name":"get_time","arguments":{}}),
            run: id.clone(),
            id,
        }
    }

    /// An ask in a chat that exists: there, the same message again is the same ask.
    async fn ask() -> Self {
        let (root, app) = fixture().await;
        webagent_outside_protocols::schema(&app.store.app_pool)
            .await
            .unwrap();
        let (_, token) = connected_with_token(&app, Way::McpAgent).await;
        let mut policy = app.store.read_access_policy().unwrap();
        policy["outside_agents"]["answer_wait_seconds"] = json!(1);
        app.store.write_access_policy(&policy).unwrap();
        let mut case = Self {
            _root: root,
            app,
            token,
            call: json!({"name":"ask_agent","arguments":{"message":"Hello"}}),
            id: String::new(),
            run: String::new(),
        };
        case.again(TEXT).await;
        case.newest().await;
        let chat = case.app.run(&case.run).await.unwrap()["session_id"].clone();
        let cancel = json!({"name":"cancel_request","arguments":{"request_id":case.id}});
        case.result(TEXT, "tools/call", cancel).await;
        case.call["arguments"] = json!({"message":"Go on","chat_id":chat});
        case.again(TEXT).await;
        case.newest().await;
        case
    }

    /// Follow the newest ask.
    async fn newest(&mut self) {
        (self.id, self.run) =
            sqlx::query_as("SELECT id,run_id FROM outside_ask ORDER BY rowid DESC LIMIT 1")
                .fetch_one(&self.app.store.app_pool)
                .await
                .unwrap();
    }

    /// How many runs there are: none may start by an answer.
    async fn runs(&self) -> i64 {
        sqlx::query_scalar("SELECT COUNT(*) FROM run_index")
            .fetch_one(&self.app.store.pool)
            .await
            .unwrap()
    }

    /// The work now waits for the person, as request `row`.
    async fn wait_for_person(&self, row: &str) {
        let run = self.app.run(&self.run).await.unwrap();
        let request = requests::NewRequest {
            id: row,
            session_id: run["session_id"].as_str().unwrap(),
            run_id: &self.run,
            call_id: "call",
            kind: "form",
            outside: &run["outside"],
            expires_at: None,
            tool: "write_component",
            need: NEED,
        };
        let mut tx = self.app.store.pool.begin().await.unwrap();
        requests::open_in(&mut tx, &self.app.store, &request)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }

    /// Nothing was decided and nothing ran.
    async fn still_waits(&self) {
        let state: String = sqlx::query_scalar(
            "SELECT state FROM person_requests WHERE run_id=? ORDER BY rowid DESC",
        )
        .bind(&self.run)
        .fetch_one(&self.app.store.pool)
        .await
        .unwrap();
        assert_eq!(state, "waiting");
        let run = self.app.run(&self.run).await.unwrap();
        assert_eq!(run["status"], "queued");
    }

    async fn send(&self, can: Can, method: &str, params: Value) -> (StatusCode, Value) {
        let mut params = params;
        params["_meta"] = json!({format!("{META}/protocolVersion"):CURRENT,
            format!("{META}/clientCapabilities"):abilities(can)});
        let name = params["name"].as_str().or(params["taskId"].as_str());
        let request = Request::builder()
            .method("POST")
            .uri("/agent/helper/mcp")
            .header("authorization", format!("Bearer {}", self.token))
            .header("content-type", "application/json")
            .header("mcp-protocol-version", CURRENT)
            .header("mcp-method", method)
            .header("mcp-name", name.unwrap_or_default());
        self.respond(request, method, &params).await
    }

    async fn respond(
        &self,
        request: axum::http::request::Builder,
        method: &str,
        params: &Value,
    ) -> (StatusCode, Value) {
        let body = json!({"jsonrpc":"2.0","id":1,"method":method,"params":params});
        let request = request.body(Body::from(body.to_string())).unwrap();
        let address = webagent_outside_protocols::router(&Chats, &Tools, || {
            Some("https://app.example".into())
        });
        let response = address
            .with_state(self.app.clone())
            .oneshot(request)
            .await
            .unwrap();
        let status = response.status();
        let body = axum::body::to_bytes(response.into_body(), 1024 * 1024)
            .await
            .unwrap();
        (status, serde_json::from_slice(&body).unwrap())
    }

    async fn result(&self, can: Can, method: &str, params: Value) -> Value {
        let (status, body) = self.send(can, method, params).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(body["result"].is_object(), "{body}");
        body["result"].clone()
    }

    /// The same call once more.
    async fn again(&self, can: Can) -> Value {
        self.result(can, "tools/call", self.call.clone()).await
    }

    /// The same call with the client's answer `action` to its first question.
    async fn answered(&self, action: &str) -> (String, bool) {
        let mut call = self.call.clone();
        call["requestState"] = json!(self.id);
        call["inputResponses"] = json!({"open-1":{"action":action}});
        text(&self.result(URL, "tools/call", call).await)
    }

    /// The same call of a client with tasks, whose person agreed to open the link.
    async fn accepted(&self) -> Value {
        let mut call = self.call.clone();
        call["requestState"] = json!(self.id);
        call["inputResponses"] = json!({"open-1":{"action":"accept"}});
        self.result(BOTH, "tools/call", call).await
    }

    async fn task(&self, can: Can) -> Value {
        let task = self
            .result(can, "tasks/get", json!({"taskId":self.id}))
            .await;
        assert_eq!(task["resultType"], "complete");
        assert_eq!(task["taskId"], self.id.as_str());
        task
    }

    async fn update(&self, responses: Value) {
        let params = json!({"taskId":self.id,"inputResponses":responses});
        let done = self.result(BOTH, "tasks/update", params).await;
        assert_eq!(done["resultType"], "complete");
    }

    async fn check(&self) -> (String, bool) {
        let check = json!({"name":"check_request","arguments":{"request_id":self.id}});
        text(&self.result(BOTH, "tools/call", check).await)
    }
}

/// The text of a tool's result, and whether it is an error.
fn text(result: &Value) -> (String, bool) {
    let text = result["content"][0]["text"].as_str();
    let text = text.unwrap_or_else(|| panic!("{result}")).to_owned();
    (text, result["isError"].as_bool().unwrap())
}

#[tokio::test]
async fn a_person_with_an_account_is_asked_in_the_form_the_client_declared() {
    for (case, can) in [
        (Case::ask().await, URL),
        (Case::tool("operator").await, URL),
        (Case::ask().await, BOTH),
        (Case::tool("operator").await, BOTH),
    ] {
        case.wait_for_person("row").await;
        for less in [TEXT, TASK] {
            let result = case.again(less).await;
            assert_eq!(result["resultType"], "complete");
            let (text, error) = text(&result);
            assert!(!error && text.contains(LINK), "{less:?} {text}");
        }
        // The call asks, also where it could go on as a task.
        let asked = case.again(can).await;
        assert_eq!(asked["resultType"], "input_required");
        assert_eq!(asked["requestState"], case.id.as_str());
        let question = &asked["inputRequests"]["open-1"];
        assert_eq!(question["method"], "elicitation/create");
        assert_eq!(question["params"]["mode"], "url");
        assert_eq!(question["params"]["message"], NEED);
        let url = question["params"]["url"].as_str().unwrap();
        let token = url.strip_prefix(LINK).unwrap();
        let (kept, link): (String, String) = sqlx::query_as("SELECT asked,link FROM outside_task")
            .fetch_one(&case.app.store.app_pool)
            .await
            .unwrap();
        assert!(kept == "row" && !link.contains(token), "no link is stored");
        // Asked once; the next call says it in words.
        let (words, error) = text(&case.again(can).await);
        assert!(error && words.contains(NEED) && words.contains(&case.id));
        case.still_waits().await;
        // With the page open, a task brings the result without another call.
        if can == BOTH {
            let task = case.accepted().await;
            assert_eq!(task["resultType"], "task");
            assert_eq!(task["taskId"], case.id.as_str());
            assert!(!task.to_string().contains(LINK), "{task}");
            assert_eq!(case.task(BOTH).await["status"], "working");
            case.still_waits().await;
        }
    }
}

#[tokio::test]
async fn a_visitor_gets_the_link_as_text_whatever_the_client_declares() {
    let case = Case::tool("visitor").await;
    case.wait_for_person("row").await;
    for can in [TEXT, URL, TASK, BOTH] {
        let result = case.again(can).await;
        assert_eq!(result["resultType"], "complete", "{can:?}");
        let (text, error) = text(&result);
        assert!(!error && text.contains(LINK), "{can:?} {text}");
        assert!(result["inputRequests"].is_null());
    }
    let task = case.task(BOTH).await;
    assert_eq!(task["status"], "completed");
    assert!(task["inputRequests"].is_null());
    assert!(text(&task["result"]).0.contains(LINK));
}

/// What the older form says of itself is not remembered, so it counts for nothing.
#[tokio::test]
async fn the_older_form_always_gets_text() {
    let case = Case::tool("operator").await;
    case.wait_for_person("row").await;
    let mut params = case.call.clone();
    params["_meta"] = json!({format!("{META}/clientCapabilities"):abilities(BOTH)});
    params["requestState"] = json!("ignored");
    let request = Request::builder()
        .method("POST")
        .uri("/agent/helper/mcp")
        .header("authorization", format!("Bearer {}", case.token))
        .header("content-type", "application/json");
    let (_, body) = case.respond(request, "tools/call", &params).await;
    let (text, error) = text(&body["result"]);
    assert!(!error && text.contains(LINK), "{text}");
    assert!(body["result"]["resultType"].is_null());
}

/// Whatever the client says, only the person decides, in the app.
#[tokio::test]
async fn no_answer_of_the_client_decides_or_ends_a_request() {
    for case in [Case::ask().await, Case::tool("operator").await] {
        case.wait_for_person("row").await;
        assert_eq!(case.again(URL).await["resultType"], "input_required");
        let runs = case.runs().await;
        for action in ["decline", "cancel", "accept"] {
            let (text, error) = case.answered(action).await;
            assert!(error && text.contains(&case.id), "{text}");
            if action == "accept" {
                assert!(text.starts_with("The person has not finished yet."));
            } else {
                assert!(text.starts_with("Nobody answered yet"), "{text}");
                assert!(text.contains("Call cancel_request"));
            }
            case.still_waits().await;
        }
        // They closed the question, so the task ends with the link, and stays so.
        for action in ["accept", "decline", "cancel"] {
            case.update(json!({"open-1":{"action":action}})).await;
            let task = case.task(BOTH).await;
            assert_eq!(task["status"], "completed");
            assert!(text(&task["result"]).0.contains(LINK), "{task}");
            case.still_waits().await;
        }
        assert_eq!(case.runs().await, runs, "nothing was started");
        let (text, error) = case.check().await;
        assert!(
            !error && text.contains(&case.id),
            "the id stays good: {text}"
        );
    }
}

#[tokio::test]
async fn a_state_that_belongs_to_another_call_is_refused_and_starts_nothing() {
    for case in [Case::ask().await, Case::tool("operator").await] {
        case.wait_for_person("row").await;
        let runs = case.runs().await;
        let with = |state: Value, responses: Value| {
            let mut call = case.call.clone();
            call["requestState"] = state;
            call["inputResponses"] = responses;
            call
        };
        let accept = json!({"open-1":{"action":"accept"}});
        let mut other = with(json!(case.id), accept.clone());
        other["arguments"]["message"] = json!("Something else");
        for call in [
            other,
            with(json!("never-made"), accept.clone()),
            with(Value::Null, accept),
            with(json!(case.id), json!("yes")),
        ] {
            let (_, body) = case.send(URL, "tools/call", call).await;
            assert_eq!(body["error"]["code"], -32602, "{body}");
        }
        assert_eq!(case.runs().await, runs);
        case.still_waits().await;
    }
}

#[tokio::test]
async fn a_task_asks_once_for_each_link_and_ends_when_it_is_cancelled() {
    for case in [Case::ask().await, Case::tool("operator").await] {
        assert_eq!(case.again(BOTH).await["resultType"], "task");
        let task = case.task(BOTH).await;
        assert_eq!(task["status"], "working");
        assert!(task["result"].is_null() && task["ttlMs"].is_null());

        case.wait_for_person("first").await;
        for _ in 0..2 {
            let task = case.task(BOTH).await;
            assert_eq!(task["status"], "input_required");
            let url = &task["inputRequests"]["open-1"]["params"]["url"];
            assert!(url.as_str().unwrap().starts_with(LINK));
            // A question never made is ignored.
            case.update(json!({"open-7":{"action":"cancel"}})).await;
            // A look that declares less does not take it away.
            assert_eq!(case.task(TASK).await["status"], "working");
        }
        case.update(json!({"open-1":{"action":"accept"}})).await;
        assert_eq!(case.task(BOTH).await["status"], "working");

        // The next thing the person has to do is a question of its own.
        requests::cancel_waiting(&case.app.store, &case.run)
            .await
            .unwrap();
        case.wait_for_person("second").await;
        let task = case.task(BOTH).await;
        assert_eq!(task["status"], "input_required");
        let open = task["inputRequests"].as_object().unwrap();
        assert_eq!(open.keys().collect::<Vec<_>>(), ["open-2"]);
        case.still_waits().await;

        let id = json!({"taskId":case.id});
        case.result(BOTH, "tasks/cancel", id).await;
        assert_eq!(case.task(BOTH).await["status"], "cancelled");
        assert_eq!(
            case.app.run(&case.run).await.unwrap()["status"],
            "cancelled"
        );
    }
}

/// A client that cannot show the link gets it as the result, and the request goes on.
#[tokio::test]
async fn a_task_without_a_question_ends_with_the_link_and_stays_ended() {
    for case in [Case::ask().await, Case::tool("operator").await] {
        case.again(TASK).await;
        case.wait_for_person("row").await;
        let task = case.task(TASK).await;
        assert_eq!(task["status"], "completed");
        let (words, error) = text(&task["result"]);
        assert!(!error && words.contains(LINK), "{words}");
        case.still_waits().await;
        // Read again, it still has the link: the first answer may have been lost.
        let later = case.task(BOTH).await;
        assert_eq!(later["status"], "completed");
        assert_eq!(text(&later["result"]).0, words);
        assert!(case.check().await.0.contains(&case.id));
    }
}

#[tokio::test]
async fn a_task_of_somebody_else_reads_like_one_never_made() {
    for case in [Case::ask().await, Case::tool("operator").await] {
        // It now belongs to another line of the same person.
        sqlx::query("UPDATE outside_ask SET line_id='another-line'")
            .execute(&case.app.store.app_pool)
            .await
            .unwrap();
        let mut run = case.app.run(&case.run).await.unwrap();
        run["outside"]["line_id"] = json!("another-line");
        case.app.save(&mut run).await.unwrap();
        for method in ["tasks/get", "tasks/update", "tasks/cancel"] {
            let ask = |id: &str| json!({"taskId":id,"inputResponses":{}});
            let (status, theirs) = case.send(BOTH, method, ask(&case.id)).await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(theirs["error"]["code"], -32602);
            assert_eq!(
                theirs,
                case.send(BOTH, method, ask("never-made")).await.1,
                "{method}"
            );
            // Without the extension there are no tasks.
            let (status, body) = case.send(URL, method, ask(&case.id)).await;
            assert_eq!(status, StatusCode::BAD_REQUEST);
            assert_eq!(body["error"]["code"], -32021);
        }
        let run = case.app.run(&case.run).await.unwrap();
        assert_eq!(run["status"], "queued", "nothing was cancelled");
    }
}

/// The whole way: the call becomes a task, the person allows it in the app, the tool runs, and
/// the task holds its result.
#[tokio::test]
async fn a_call_the_person_allows_ends_its_task_with_the_result() {
    let desk = Desk::at("operator").await;
    permit(&desk.app, "operator", "get_time", access::Permission::Ask).await;
    let id = desk.begin("get_time", json!({})).await;
    desk.execute(&id).await;
    let case = Case {
        _root: tempfile::tempdir().unwrap(),
        app: desk.app.clone(),
        token: desk.token.clone(),
        call: json!({"name":"get_time","arguments":{}}),
        run: id.clone(),
        id: id.clone(),
    };
    assert_eq!(case.again(BOTH).await["resultType"], "input_required");
    assert_eq!(case.accepted().await["resultType"], "task");
    assert_eq!(case.task(BOTH).await["status"], "working");
    let run = desk.app.run(&id).await.unwrap();
    assert_eq!(run["status"], "waiting_approval", "accept allows nothing");

    let pending = run["pending"]["id"].as_str().unwrap().to_owned();
    let approved = approval(
        State(desk.app.clone()),
        Path(pending),
        Json(json!({"client_request_id":uuid(),"decision":"approve"})),
    )
    .await;
    assert!(approved.is_ok());
    desk.execute(&id).await;
    let task = case.task(BOTH).await;
    assert_eq!(task["status"], "completed");
    let (time, error) = text(&task["result"]);
    assert!(!error && !time.contains("handover"), "{time}");
    // It stays readable, as a task and by its request id.
    assert_eq!(case.task(BOTH).await["result"], task["result"]);
    assert_eq!(case.check().await, (time.clone(), false));
    assert_eq!(case.answered("accept").await, (time, false));
}

/// A direct call that asks the person a question with two choices, and has asked it.
async fn question(level: &str) -> (Desk, Case) {
    let desk = Desk::at(level).await;
    let arguments = json!({"component_id":"colour","type":"choice","title":"Colour",
        "expected_revision":0,"data":{"prompt":"Which one?",
            "options":[{"id":"a","label":"Blue"},{"id":"b","label":"Red"}]}});
    let id = desk.begin("ask_user_form", arguments.clone()).await;
    let case = Case {
        _root: tempfile::tempdir().unwrap(),
        app: desk.app.clone(),
        token: desk.token.clone(),
        call: json!({"name":"ask_user_form","arguments":arguments}),
        run: id.clone(),
        id,
    };
    (desk, case)
}

impl Case {
    /// The question's card as the chat keeps it.
    async fn card(&self) -> Value {
        let run = self.app.run(&self.run).await.unwrap();
        let chat = run["session_id"].as_str().unwrap();
        let card = self.app.store.base_component(chat, "colour").await.unwrap();
        card.unwrap()["artifact"].clone()
    }

    /// What the page behind a link would say beside this work's question.
    async fn beside(&self) -> Value {
        let run = self.app.run(&self.run).await.unwrap();
        let sid = run["session_id"].as_str().unwrap();
        let chat = self.app.store.session_record(sid).await.unwrap().unwrap();
        webagent_outside_agents_host::beside_panels(&self.app.store, sid, &chat)
            .await
            .unwrap()
    }

    /// The same call with the client's `response` to the form it was shown.
    async fn filled_in(&self, response: Value) -> (String, bool) {
        let mut call = self.call.clone();
        call["requestState"] = json!(self.id);
        call["inputResponses"] = json!({"open-1":response});
        all_text(&self.result(TEXT, "tools/call", call).await)
    }
}

/// Every block of a tool's result: what the person answered stands after the tool's own text.
fn all_text(result: &Value) -> (String, bool) {
    let blocks = result["content"].as_array().unwrap();
    let words: Vec<_> = blocks
        .iter()
        .map(|block| block["text"].as_str().unwrap())
        .collect();
    (words.join("\n"), result["isError"].as_bool().unwrap())
}

/// The form of a waiting question, which carries no link.
fn shown_form(asked: &Value) {
    let form = &asked["inputRequests"]["open-1"];
    assert_eq!(form["method"], "elicitation/create", "{asked}");
    assert_eq!(form["params"]["mode"], "form");
    assert_eq!(form["params"]["message"], "Colour: Which one?");
    let choice = &form["params"]["requestedSchema"]["properties"]["choice"];
    assert_eq!(choice["enum"], json!(["Blue", "Red"]));
    assert!(!asked.to_string().contains("handover"), "{asked}");
}

/// A visitor too: the form holds nothing that opens anything.
#[tokio::test]
async fn a_question_is_answered_inside_the_outside_agent() {
    for level in ["operator", "visitor"] {
        let (desk, case) = question(level).await;
        desk.execute(&case.id).await;
        let asked = case.again(TEXT).await;
        assert_eq!(asked["resultType"], "input_required", "{level} {asked}");
        shown_form(&asked);
        // Which app asks for which agent, and that no Stop holds it.
        let beside = case.beside().await;
        assert!(beside["name"].is_string(), "{beside}");
        assert!(beside["agent"]["name"].is_string(), "{beside}");
        assert!(beside["checked"].is_boolean() && beside["held"].is_null());
        let answer = json!({"action":"accept","content":{"choice":"Red"}});
        let (words, error) = case.filled_in(answer.clone()).await;
        assert!(!error && words.contains(FILLED), "{level} {words}");
        assert!(words.contains("Red"), "{level} {words}");
        assert!(!words.contains("handover"), "{words}");
        // The chat says through whom, and the same answer sent again changes nothing.
        let card = case.card().await;
        assert_eq!(card["lifecycle"]["user_state"], "answered");
        assert!(card["lifecycle"]["answered_through"].is_string(), "{card}");
        assert_eq!(case.filled_in(answer).await, (words.clone(), false));
        assert_eq!(case.card().await, card);
        assert_eq!(case.check().await, ("The person answered.".into(), false));
    }
}

/// Whoever closes the form, or sends what the app does not take, is offered the link instead.
#[tokio::test]
async fn a_form_not_filled_in_gives_way_to_the_link() {
    for response in [
        json!({"action":"cancel"}),
        json!({"action":"decline"}),
        json!({"action":"accept","content":{"choice":"Green"}}),
        json!({"action":"accept"}),
    ] {
        let (desk, case) = question("visitor").await;
        desk.execute(&case.id).await;
        shown_form(&case.again(TEXT).await);
        let (words, _) = case.filled_in(response.clone()).await;
        assert!(words.contains(LINK), "{response} {words}");
        assert_ne!(case.card().await["lifecycle"]["user_state"], "answered");
        // It is not asked again by itself.
        let later = case.again(TEXT).await;
        assert_eq!(later["resultType"], "complete", "{later}");
    }
}

/// Clients drop a question nobody answers. Asked again, the form comes back once, then the link.
#[tokio::test]
async fn a_form_nobody_answered_is_shown_once_more_and_then_gives_way_to_the_link() {
    let (desk, case) = question("operator").await;
    desk.execute(&case.id).await;
    let time_passes = || async {
        sqlx::query("UPDATE outside_task SET updated_at=updated_at-60001")
            .execute(&case.app.store.app_pool)
            .await
            .unwrap();
    };
    shown_form(&case.again(TEXT).await);
    // The same call sent again at once does not show it a second time.
    let (words, _) = text(&case.again(TEXT).await);
    assert!(words.contains(LINK), "{words}");
    time_passes().await;
    let asked = case.again(TEXT).await;
    let form = &asked["inputRequests"]["open-2"]["params"];
    assert_eq!(form["message"], "Colour: Which one?", "{asked}");
    time_passes().await;
    let (words, _) = text(&case.again(TEXT).await);
    assert!(words.contains(LINK), "{words}");
    // An answer to the first showing still counts.
    let answer = json!({"action":"accept","content":{"choice":"Red"}});
    let (words, error) = case.filled_in(answer).await;
    assert!(!error && words.contains("Red"), "{words}");
    assert_eq!(case.card().await["lifecycle"]["user_state"], "answered");
}

/// Where the call goes on as a task, the task asks and then brings the answer by itself.
#[tokio::test]
async fn a_task_asks_with_the_form_and_brings_the_answer() {
    for level in ["operator", "visitor"] {
        let (desk, case) = question(level).await;
        assert_eq!(case.again(TASK).await["resultType"], "task");
        assert_eq!(case.task(TASK).await["status"], "working");
        desk.execute(&case.id).await;
        // It is repeated on every look until it is answered.
        for _ in 0..2 {
            let task = case.task(TASK).await;
            assert_eq!(task["status"], "input_required", "{level} {task}");
            shown_form(&task);
        }
        let answer = json!({"action":"accept","content":{"choice":"Blue"}});
        case.update(json!({"open-1":answer})).await;
        let task = case.task(TASK).await;
        assert_eq!(task["status"], "completed", "{level} {task}");
        let (words, error) = all_text(&task["result"]);
        assert!(!error && words.contains(FILLED), "{words}");
        assert!(words.contains("Blue"), "{words}");
    }
}
