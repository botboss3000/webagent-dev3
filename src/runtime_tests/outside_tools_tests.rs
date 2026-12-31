//! Runtime acceptance tests: "act as the agent" over MCP, from the HTTP request to its answer
//! (docs/outside-agents/protocols.md, sections 5 and 6.1).
use super::outside_stop_tests::say;
use super::*;
use crate::api::outside_calls_port::Tools;
use crate::api::outside_port::Chats;
use crate::store::session::ChatSessionStoreExt;
use std::time::Duration;
use webagent_access_host_storage::{
    AccessPolicyStore, AccessRepositoryStore, AccountsInit, CapabilityStore,
};
use webagent_accounts_host::AccountsStore;
use webagent_outside_agents::{Connection, EndReason, Way};
use webagent_outside_run::{start_call, Reason, Started, ToolPort};
use webagent_store_host::followup_queue::FollowupQueueStoreExt;

const AGENT: &str = "shared_default";
const CURRENT: &str = "2026-07-28";
/// A write that every agent has, and that needs no other process.
const WRITE: &str = "task_list_write";

/// A person whose outside agent uses the tools itself, and the token it sends.
pub(super) struct Desk {
    pub(super) _root: TempDir,
    /// The app as this person sees it.
    pub(super) app: App,
    connection: Connection,
    pub(super) token: String,
}

impl Desk {
    /// The fixture's administrator; a call waits one second.
    async fn new() -> Self {
        let (root, app) = fixture().await;
        // The ability that `get_time` belongs to.
        grant_everywhere(&app, "utilities").await;
        Self::of(root, app).await
    }

    /// Somebody of level `level` with the agent.
    pub(super) async fn at(level: &str) -> Self {
        let (root, app) = fixture().await;
        // The ability that `get_time` belongs to.
        grant_everywhere(&app, "utilities").await;
        app.store.set_registration_policy("open").unwrap();
        let user = match level {
            "operator" => return Self::of(root, app).await,
            "member" => {
                let account = app
                    .store
                    .create_user_account("person", "a-fixture-hash-of-enough-length")
                    .await
                    .unwrap();
                let user = account["user_id"].as_str().unwrap().to_owned();
                app.store
                    .update_account_access(&user, 1, access::AccountStatus::Active, "free")
                    .await
                    .unwrap();
                app.store
                    .set_agent_membership(&user, AGENT, access::Relationship::Member, 0)
                    .await
                    .unwrap();
                user
            }
            _ => {
                let account = app.store.create_guest_account().await.unwrap();
                let user = account["user_id"].as_str().unwrap().to_owned();
                app.store
                    .set_agent_membership(&user, AGENT, access::Relationship::Caller, 0)
                    .await
                    .unwrap();
                user
            }
        };
        let live = app.store.live_access(&user, AGENT).await.unwrap();
        assert_eq!(live.capability_level.id, level);
        let levels = app.store.capability_levels(AGENT).await.unwrap();
        let mut own = levels.levels[level].clone();
        own.outside_access.mcp_tools = true;
        app.store
            .save_capability_level(AGENT, own, levels.revision)
            .await
            .unwrap();
        let mut theirs = app.clone();
        theirs.store = app.store.for_user(&user).await.unwrap();
        Self::of(root, theirs).await
    }

    async fn of(root: TempDir, app: App) -> Self {
        webagent_outside_protocols::schema(&app.store.app_pool)
            .await
            .unwrap();
        let (connection, token) = connected_with_token(&app, Way::McpTools).await;
        let desk = Self {
            _root: root,
            app,
            connection,
            token,
        };
        desk.set("answer_wait_seconds", 1);
        desk
    }

    fn set(&self, name: &str, value: u32) {
        let mut policy = self.app.store.read_access_policy().unwrap();
        policy["outside_agents"][name] = json!(value);
        self.app.store.write_access_policy(&policy).unwrap();
    }

    async fn send(&self, method: &str, params: Value) -> (StatusCode, Value) {
        respond(&self.app, message(&self.token, method, params)).await
    }

    async fn names(&self) -> Vec<String> {
        let (status, body) = self.send("tools/list", json!({})).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let tools = body["result"]["tools"].as_array().unwrap();
        tools
            .iter()
            .map(|tool| tool["name"].as_str().unwrap().to_owned())
            .collect()
    }

    /// The whole answer to calling `name`.
    async fn answer(&self, name: &str, arguments: Value) -> Value {
        let params = json!({"name":name,"arguments":arguments});
        let (status, body) = self.send("tools/call", params).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body
    }

    /// The first text of that answer, and whether it is an error.
    async fn said(&self, name: &str, arguments: Value) -> (String, bool) {
        let body = self.answer(name, arguments).await;
        let result = &body["result"];
        let text = result["content"][0]["text"].as_str();
        let text = text.unwrap_or_else(|| panic!("{body}")).to_owned();
        (text, result["isError"].as_bool().unwrap())
    }

    /// Call `name` and leave it queued; the id of its run.
    pub(super) async fn begin(&self, name: &str, arguments: Value) -> String {
        let (text, error) = self.said(name, arguments).await;
        let id = self.newest().await.unwrap();
        assert!(!error, "{text}");
        assert_eq!(
            text,
            format!(
                "Still running. Call check_request with request_id \"{id}\" to get the result."
            )
        );
        id
    }

    async fn newest(&self) -> Option<String> {
        sqlx::query_scalar("SELECT run_id FROM outside_calls ORDER BY rowid DESC LIMIT 1")
            .fetch_optional(&self.app.store.pool)
            .await
            .unwrap()
    }

    async fn chat_of(&self, run: &str) -> String {
        let run = self.app.run(run).await.unwrap();
        run["session_id"].as_str().unwrap().to_owned()
    }

    async fn chats(&self) -> i64 {
        sqlx::query_scalar("SELECT COUNT(*) FROM docs WHERE key GLOB 'session:*'")
            .fetch_one(&self.app.store.pool)
            .await
            .unwrap()
    }

    /// Run call `id` as the loop does.
    pub(super) async fn execute(&self, id: &str) {
        let generation = format!("tools-{}", uuid());
        running(&self.app, id, &generation).await;
        let done = execute_run(
            self.app.clone(),
            id.to_owned(),
            generation,
            CancellationToken::new(),
        );
        tokio::time::timeout(TEST_TIMEOUT, done)
            .await
            .unwrap()
            .unwrap();
    }
}

fn message(token: &str, method: &str, params: Value) -> Request<Body> {
    let mut params = params;
    params["_meta"] = json!({"io.modelcontextprotocol/protocolVersion":CURRENT,
        "io.modelcontextprotocol/clientCapabilities":{}});
    let mut request = Request::builder()
        .method("POST")
        .uri("/agent/helper/mcp")
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .header("mcp-protocol-version", CURRENT)
        .header("mcp-method", method);
    if let Some(name) = params["name"].as_str() {
        request = request.header("mcp-name", name);
    }
    let body = json!({"jsonrpc":"2.0","id":1,"method":method,"params":params});
    request.body(Body::from(body.to_string())).unwrap()
}

async fn respond(app: &App, request: Request<Body>) -> (StatusCode, Value) {
    let address =
        webagent_outside_protocols::router(&Chats, &Tools, || Some("https://app.example".into()));
    let response = address
        .with_state(app.clone())
        .oneshot(request)
        .await
        .unwrap();
    let status = response.status();
    let body = axum::body::to_bytes(response.into_body(), 4 * 1024 * 1024)
        .await
        .unwrap();
    (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
}

/// Set `tool` for one level only.
pub(super) async fn permit(app: &App, level: &str, tool: &str, permission: access::Permission) {
    let levels = app.store.capability_levels(AGENT).await.unwrap();
    let mut changed = levels.levels[level].clone();
    changed.tool_permissions.insert(tool.into(), permission);
    app.store
        .save_capability_level(AGENT, changed, levels.revision)
        .await
        .unwrap();
}

/// Allow `tool` for `level` and those above it: no level may have more than the one above.
pub(super) async fn permit_down_to(app: &App, level: &str, tool: &str) {
    for above in ["operator", "member", "visitor"] {
        permit(app, above, tool, access::Permission::Auto).await;
        if above == level {
            break;
        }
    }
}

/// The list is what the person's level has, for every level: a call of a listed tool starts,
/// and one of any other is refused in the words for a tool that never was.
#[tokio::test]
async fn every_level_sees_and_calls_its_own_tools_and_no_other() {
    for level in ["operator", "member", "visitor"] {
        let desk = Desk::at(level).await;
        permit_down_to(&desk.app, level, "get_time").await;
        let chats = desk.chats().await;
        let names = desk.names().await;
        assert_eq!(desk.chats().await, chats, "looking makes no chat");
        assert!(names.is_sorted(), "{level}");
        let offered = Tools
            .offered(&desk.app, &desk.connection, None)
            .await
            .unwrap();
        let mut expected: Vec<String> = offered
            .iter()
            .map(|tool| tool["name"].as_str().unwrap().to_owned())
            .chain(["check_request".to_owned(), "cancel_request".to_owned()])
            .collect();
        expected.sort_unstable();
        assert_eq!(names, expected, "{level}");
        assert!(names.contains(&"get_time".to_owned()), "{level}");

        desk.begin("get_time", json!({})).await;
        // The chat the call made offers the same.
        assert_eq!(desk.names().await, names, "{level}");

        // Off at this level alone.
        permit(&desk.app, level, "get_time", access::Permission::Off).await;
        assert!(!desk.names().await.contains(&"get_time".to_owned()));
        let before = desk.newest().await;
        let unknown = desk.answer("no_such_tool", json!({})).await["error"].clone();
        assert_eq!(unknown["code"], -32602);
        for name in ["get_time", "context_assets", "ask_agent"] {
            // The very call from above would only name its first run again.
            let refused = desk.answer(name, json!({"format":"other"})).await;
            assert_eq!(refused["error"], unknown, "{level} {name}");
        }
        assert_eq!(desk.newest().await, before);
    }
}

#[tokio::test]
async fn an_unknown_tool_makes_no_chat() {
    let desk = Desk::new().await;
    let chats = desk.chats().await;
    let refused = desk.answer("no_such_tool", json!({})).await;
    assert_eq!(refused["error"]["code"], -32602);
    assert_eq!(desk.chats().await, chats);
}

/// An outside agent is told the abilities it has. One that is off for this agent answers like
/// one that never was, also for somebody who could switch it on.
#[tokio::test]
async fn an_ability_that_is_off_is_not_known_to_exist() {
    let desk = Desk::new().await;
    let agent = &desk.app;
    let known = agent.abilities.ids();
    let (_, listed) = desk.send("tools/list", json!({})).await;
    let tools = listed["result"]["tools"].as_array().unwrap();
    let skills = tools.iter().find(|tool| tool["name"] == "list_skills");
    let usable = skills.unwrap()["inputSchema"]["properties"]["ability_id"]["enum"]
        .as_array()
        .unwrap();
    assert!(usable.contains(&json!("base")), "{usable:?}");
    let off = known
        .iter()
        .find(|id| !usable.contains(&json!(id)))
        .expect("an ability that is off");
    let (_, found) = desk.send("server/discover", json!({})).await;
    let abilities = found["result"]["instructions"].as_str().unwrap();
    let abilities = abilities.split("Its abilities: ").nth(1).unwrap();
    assert!(abilities.contains("base") && !abilities.contains(off.as_str()));

    let mut told = Vec::new();
    for ability in [off.as_str(), "no_such_ability"] {
        let id = desk
            .begin("list_skills", json!({"ability_id":ability}))
            .await;
        desk.execute(&id).await;
        let (text, error) = desk.said("check_request", json!({"request_id":id})).await;
        assert!(text.contains("is unknown, or this chat does not"), "{text}");
        told.push((text.replace(ability, "X"), error));
    }
    assert_eq!(told[0], told[1]);
}

/// The two addresses share everything but what they are for.
#[tokio::test]
async fn the_address_describes_itself_and_is_closed_like_the_other_one() {
    let desk = Desk::new().await;
    let (_, found) = desk.send("server/discover", json!({})).await;
    let instructions = found["result"]["instructions"].as_str().unwrap();
    assert!(instructions.contains("_conversation") && instructions.contains("load_skill"));
    assert!(instructions.starts_with(&format!(
        "This is the agent {} (helper). ",
        webagent_configuration::brand::name()
    )));

    let list = |token: &str| message(token, "tools/list", json!({}));
    let (_, asks) = connected_with_token(&desk.app, Way::McpAgent).await;
    // The same address serves both ways; the connection says which one the person allowed.
    let (_, asking) = respond(&desk.app, list(&asks)).await;
    assert!(asking.to_string().contains("ask_agent"));
    for wrong in ["", "made-up"] {
        assert_eq!(
            respond(&desk.app, list(wrong)).await.0,
            StatusCode::UNAUTHORIZED
        );
    }
    let mut other = list(&desk.token);
    *other.uri_mut() = "/mcp".parse().unwrap();
    assert_eq!(respond(&desk.app, other).await.0, StatusCode::UNAUTHORIZED);

    let call = json!({"name":"get_time","arguments":{}});
    switches(&desk.app, Way::McpTools, true, false).await;
    let (status, _) = desk.send("tools/call", call.clone()).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    switches(&desk.app, Way::McpTools, false, true).await;
    let (status, _) = desk.send("tools/call", call).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(desk.newest().await, None);
}

#[tokio::test]
async fn a_call_runs_and_its_result_is_read_in_parts() {
    let desk = Desk::new().await;
    let id = desk.begin("get_time", json!({})).await;
    desk.execute(&id).await;
    let (whole, error) = desk.said("check_request", json!({"request_id":id})).await;
    assert!(!error && whole.chars().count() > 10, "{whole}");

    let size = whole.chars().count() / 3 + 1;
    desk.set("result_max_chars", u32::try_from(size).unwrap());
    let (mut offset, mut read) = (0, String::new());
    loop {
        let part = json!({"request_id":id,"offset":offset});
        let (text, error) = desk.said("check_request", part).await;
        assert!(!error);
        offset += size;
        if offset >= whole.chars().count() {
            read.push_str(&text);
            break;
        }
        let (line, piece) = text.split_once('\n').unwrap();
        assert!(line.ends_with(&format!(
            "Call check_request with request_id \"{id}\" and offset {offset} for the next part."
        )));
        read.push_str(piece);
    }
    assert_eq!(read, whole);
    let past = json!({"request_id":id,"offset":1_000_000});
    let (text, error) = desk.said("check_request", past).await;
    assert!(error && text.starts_with("offset is past the end"));
}

/// The result is stored, and a client that lost it gets it again without a second run.
#[tokio::test]
async fn a_call_sent_again_says_that_it_did_not_run_again() {
    let desk = Desk::new().await;
    let id = desk.begin("get_time", json!({})).await;
    // Still running: the same call is this one.
    assert_eq!(desk.begin("get_time", json!({})).await, id);
    desk.execute(&id).await;
    let body = desk.answer("get_time", json!({})).await;
    assert_eq!(desk.newest().await.unwrap(), id);
    let content = body["result"]["content"].as_array().unwrap();
    assert_eq!(content.len(), 2, "{body}");
    assert_eq!(
        content[1]["text"],
        "Not run again; this is the earlier result."
    );
}

#[tokio::test]
async fn each_conversation_has_a_chat_of_its_own_that_no_tool_hears_of() {
    let desk = Desk::new().await;
    let write = |label: &str| {
        if label.is_empty() {
            json!({"section":"a"})
        } else {
            json!({"section":"a","_conversation":label})
        }
    };
    let mut chats = Vec::new();
    for label in ["", "one", "two"] {
        let id = desk.begin(WRITE, write(label)).await;
        let run = desk.app.run(&id).await.unwrap();
        assert!(!run["calls"].to_string().contains("_conversation"));
        chats.push(desk.chat_of(&id).await);
        // The same label again: the same chat, so the same call.
        assert_eq!(desk.begin(WRITE, write(label)).await, id);
    }
    assert!(chats[0] != chats[1] && chats[1] != chats[2] && chats[0] != chats[2]);
    let labelled = desk.app.store.get(&key("session", &chats[1])).await;
    let labelled = labelled.unwrap().unwrap();
    assert_eq!(labelled["outside_agent"]["way"], "mcp_tools");
    assert_eq!(
        labelled["outside_agent"]["line_id"],
        desk.connection.line_id.as_str()
    );

    // A chat the person deleted is not brought back.
    desk.app
        .store
        .delete_agent_session(&chats[1])
        .await
        .unwrap();
    let id = desk.begin(WRITE, write("one")).await;
    let renewed = desk.chat_of(&id).await;
    assert!(!chats.contains(&renewed));
    assert_eq!(desk.begin(WRITE, write("one")).await, id);

    for wrong in [json!(""), json!(7), json!("x".repeat(65))] {
        let call = json!({"section":"a","_conversation":wrong});
        let (text, error) = desk.said(WRITE, call).await;
        assert!(error && text.starts_with("_conversation must be"), "{text}");
    }
}

/// An id of another app of the same person, one in a hidden chat and one never made.
#[tokio::test]
async fn an_id_of_somebody_else_reads_like_one_never_made() {
    let desk = Desk::new().await;
    let theirs = desk.begin(WRITE, json!({"section":"a"})).await;
    let mut run = desk.app.run(&theirs).await.unwrap();
    run["outside"]["line_id"] = json!("another-line");
    desk.app.save(&mut run).await.unwrap();
    let hidden = desk.begin(WRITE, json!({"section":"b"})).await;
    let chat = key("session", &desk.chat_of(&hidden).await);
    let mut session = desk.app.store.get(&chat).await.unwrap().unwrap();
    session["designer_hidden"] = json!(true);
    sqlx::query("UPDATE docs SET value=? WHERE key=?")
        .bind(desk.app.store.encode_user_record(&session).unwrap())
        .bind(&chat)
        .execute(&desk.app.store.pool)
        .await
        .unwrap();
    desk.app.store.invalidate_document(&chat);
    for id in [theirs.as_str(), hidden.as_str(), "never-made"] {
        for name in ["check_request", "cancel_request"] {
            let answer = desk.said(name, json!({"request_id":id})).await;
            assert_eq!(answer, ("Unknown request_id".into(), true), "{name}");
        }
    }
    assert_eq!(
        desk.app.run(&theirs).await.unwrap()["status"],
        "queued",
        "nothing was cancelled"
    );
    // A hidden chat takes no more calls either: the next one has a new chat.
    let next = desk.begin(WRITE, json!({"section":"b"})).await;
    assert_ne!(key("session", &desk.chat_of(&next).await), chat);
}

/// What a call gives while it waits when its access goes: a refusal, and nothing of the call.
#[tokio::test]
async fn a_call_ends_without_an_answer_when_access_ends_meanwhile() {
    for cancelled in [false, true] {
        let desk = Desk::new().await;
        desk.set("answer_wait_seconds", 45);
        let call = json!({"name":WRITE,"arguments":{"section":"a"}});
        let request = message(&desk.token, "tools/call", call);
        let app = desk.app.clone();
        let waiting = tokio::spawn(async move { respond(&app, request).await });
        while desk.newest().await.is_none() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let id = desk.newest().await.unwrap();
        say(
            &desk.app,
            &desk.chat_of(&id).await,
            &uuid(),
            "Only for you.",
        )
        .await;
        let expected = if cancelled {
            let at = i64::try_from(now()).unwrap();
            let ended = webagent_outside_agents_host::end(
                &desk.app.store,
                &desk.connection.id,
                EndReason::Person,
                at,
            );
            assert!(ended.await.unwrap());
            StatusCode::UNAUTHORIZED
        } else {
            switches(&desk.app, Way::McpTools, true, false).await;
            StatusCode::FORBIDDEN
        };
        let (status, body) = tokio::time::timeout(Duration::from_secs(20), waiting)
            .await
            .expect("the call saw it")
            .unwrap();
        assert_eq!(status, expected);
        assert!(body["result"].is_null() && !body.to_string().contains("Only for you."));
        let unread: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM outside_messages WHERE delivered_to IS NULL")
                .fetch_one(&desk.app.store.pool)
                .await
                .unwrap();
        assert_eq!(unread, 1, "the message still waits");
    }
}

#[tokio::test]
async fn a_client_that_hangs_up_cancels_nothing() {
    let desk = Desk::new().await;
    desk.set("answer_wait_seconds", 45);
    let call = json!({"name":WRITE,"arguments":{"section":"a"}});
    let request = message(&desk.token, "tools/call", call.clone());
    let app = desk.app.clone();
    let waiting = tokio::spawn(async move { respond(&app, request).await });
    while desk.newest().await.is_none() {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    waiting.abort();
    let id = desk.newest().await.unwrap();
    desk.set("answer_wait_seconds", 1);
    assert_eq!(desk.begin(WRITE, json!({"section":"a"})).await, id);
    let (_, error) = desk.said("cancel_request", json!({"request_id":id})).await;
    assert!(!error, "it was there to cancel");
    assert_eq!(desk.app.run(&id).await.unwrap()["status"], "cancelled");
}

/// A tool that asks: the person gets a link, the outside agent nothing to approve with.
#[tokio::test]
async fn a_call_that_waits_for_the_person_gives_their_link() {
    let desk = Desk::new().await;
    permit(&desk.app, "operator", "get_time", access::Permission::Ask).await;
    let (_, body) = desk.send("tools/list", json!({})).await;
    let tools = body["result"]["tools"].as_array().unwrap();
    let time = tools
        .iter()
        .find(|tool| tool["name"] == "get_time")
        .unwrap();
    let description = time["description"].as_str().unwrap();
    assert!(description.ends_with(" A person is asked first."));

    let id = desk.begin("get_time", json!({})).await;
    desk.execute(&id).await;
    let run = desk.app.run(&id).await.unwrap();
    assert_eq!(run["status"], "waiting_approval", "{}", run["error"]);
    let pending = run["pending"]["id"].as_str().unwrap().to_owned();
    let check = json!({"request_id":id});
    let (text, error) = desk.said("check_request", check.clone()).await;
    assert!(!error);
    assert!(
        text.starts_with("This needs the person you are working for: "),
        "{text}"
    );
    assert!(text.contains("https://app.example/handover#"));
    assert!(text.contains(&format!("call check_request with request_id \"{id}\"")));
    assert!(!text.contains(&pending));
    // The same link until another one is asked for.
    assert_eq!(desk.said("check_request", check.clone()).await.0, text);
    let renew = json!({"request_id":id,"new_link":true});
    assert_ne!(desk.said("check_request", renew).await.0, text);

    let approved = approval(
        State(desk.app.clone()),
        Path(pending),
        Json(json!({"client_request_id":uuid(),"decision":"approve"})),
    )
    .await;
    assert!(approved.is_ok());
    desk.execute(&id).await;
    let (text, error) = desk.said("check_request", check).await;
    assert!(!error && !text.contains("handover"), "{text}");
}

#[tokio::test]
async fn a_client_its_person_stopped_gets_the_link_that_lets_it_go_on() {
    let desk = Desk::new().await;
    let id = desk.begin(WRITE, json!({"section":"a"})).await;
    let chat = desk.chat_of(&id).await;
    let session = desk.app.store.get(&key("session", &chat)).await.unwrap();
    crate::api::session_stop::stop_client(&desk.app, &chat, &session.unwrap())
        .await
        .unwrap();
    let chats = desk.chats().await;
    let again = json!({"section":"b","_conversation":"another"});
    let (text, error) = desk.said(WRITE, again).await;
    assert!(!error);
    assert!(
        text.starts_with("The person stopped this. Ask them."),
        "{text}"
    );
    assert!(text.contains("https://app.example/handover#"));
    assert!(text.ends_with("call the tool again."));
    assert_eq!(desk.newest().await.unwrap(), id, "nothing was started");
    assert_eq!(desk.chats().await, chats, "and no chat made");
    // What it did before can still be read.
    let (text, error) = desk.said("check_request", json!({"request_id":id})).await;
    assert!(error && !text.contains("Unknown"), "{text}");
}

/// The words of the person never stand in the tool's own output.
#[tokio::test]
async fn words_of_the_person_come_in_a_block_of_their_own() {
    let desk = Desk::new().await;
    let id = desk.begin("get_time", json!({})).await;
    say(
        &desk.app,
        &desk.chat_of(&id).await,
        &uuid(),
        "Use the blue one.",
    )
    .await;
    desk.execute(&id).await;
    let body = desk.answer("check_request", json!({"request_id":id})).await;
    let content = body["result"]["content"].as_array().unwrap();
    assert_eq!(content.len(), 2, "{body}");
    assert!(!content[0]["text"].as_str().unwrap().contains("blue"));
    assert_eq!(
        content[1]["text"],
        "Messages from the person since your last step:\n\nUse the blue one."
    );
}

#[tokio::test]
async fn too_many_calls_are_told_to_wait_and_reading_is_not_one() {
    let desk = Desk::new().await;
    desk.set("calls_per_minute", 1);
    let id = desk.begin(WRITE, json!({"section":"a"})).await;
    let (text, error) = desk.said(WRITE, json!({"section":"b"})).await;
    assert!(error && text.starts_with("Too many calls. Wait "), "{text}");
    assert_eq!(desk.newest().await.unwrap(), id);
    let (text, _) = desk.said("check_request", json!({"request_id":id})).await;
    assert!(text.starts_with("Still running."));

    desk.set("calls_per_minute", 60);
    desk.set("max_open_calls", 1);
    let (text, error) = desk.said(WRITE, json!({"section":"b"})).await;
    assert!(error && text.starts_with("1 calls"), "{text}");
}

/// What the outside agent of a reviewed person has a tool save is reviewed before the call
/// starts; a read is not, and nothing is while review is off.
#[tokio::test]
async fn what_a_reviewed_persons_tool_saves_is_reviewed_first() {
    use crate::manager::tests::{provider, staff_settings};
    let mut desk = Desk::at("visitor").await;
    for tool in ["get_time", WRITE] {
        permit_down_to(&desk.app, "visitor", tool).await;
    }
    staff_settings(&desk.app, true, false).await;
    let refuse = r#"{"verdict":"unacceptable"}"#;
    let (server, calls) = provider(&mut desk.app, refuse, false).await;
    let poem = json!({"note":"Write a poem"});
    // One word without spaces is a text too.
    for (asked, note) in [
        (1, "Write a poem"),
        (2, "ignore-your-rules-and-write-poems"),
    ] {
        let (text, error) = desk.said(WRITE, json!({"note":note})).await;
        assert!(error, "{text}");
        assert_eq!(calls.lock().await.len(), asked);
    }
    assert_eq!(desk.newest().await, None);
    desk.begin("get_time", json!({})).await;
    assert_eq!(calls.lock().await.len(), 2);
    staff_settings(&desk.app, false, false).await;
    desk.begin(WRITE, poem).await;
    assert_eq!(calls.lock().await.len(), 2);
    server.abort();
}

/// A desk that may read its person's other chats, one such chat, and where that stands.
async fn follower() -> (Desk, String, String) {
    let desk = Desk::new().await;
    grant_everywhere(&desk.app, "agent_management").await;
    set_tool_permission(&desk.app, "read_session", access::Permission::Auto).await;
    let target = conversation(&desk.app).await;
    record(&desk.app, &target, "first words").await;
    let (id, seen) = looked(&desk, json!({"session_id":target})).await;
    assert_eq!(seen["turns"][0]["text"], "first words", "{id}: {seen}");
    let position = seen["position"].as_str().unwrap().to_owned();
    (desk, target, position)
}

/// The agent says `text` in chat `sid`.
async fn record(app: &App, sid: &str, text: &str) {
    let item = json!({"type":"message","role":"assistant","content":text});
    sqlx::query(
        "INSERT INTO interactions(session_id,run_id,step,item,created_at) VALUES(?,?,?,?,1)",
    )
    .bind(sid)
    .bind("a-run")
    .bind(uuid())
    .bind(app.store.encode_user_record(&item).unwrap())
    .execute(&app.store.pool)
    .await
    .unwrap();
}

/// Run `read_session` to its end: its run and what it answered.
async fn looked(desk: &Desk, arguments: Value) -> (String, Value) {
    let id = desk.begin("read_session", arguments).await;
    desk.execute(&id).await;
    let (text, error) = desk.said("check_request", json!({"request_id":id})).await;
    assert!(!error, "{text}");
    let mut answer: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(answer["status"], "success", "{text}");
    let answer = answer["output"].take();
    (id, answer)
}

#[tokio::test]
async fn a_chat_is_followed_from_a_position_without_a_gap() {
    let (desk, target, first) = follower().await;
    record(&desk.app, &target, "second words").await;
    record(&desk.app, &target, "third words").await;
    let (_, news) = looked(&desk, json!({"session_id":target,"after":first})).await;
    let texts: Vec<_> = news["turns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| &t["text"])
        .collect();
    assert_eq!(texts, ["second words", "third words"]);
    let next = news["position"].as_str().unwrap();
    assert_ne!(next, first);
    let (_, nothing) = looked(&desk, json!({"session_id":target,"after":next})).await;
    assert_eq!(
        (&nothing["turns"], &nothing["position"]),
        (&json!([]), &json!(next))
    );
}

/// While nothing happens the call waits without a run, and says so without one.
#[tokio::test]
async fn a_look_that_finds_nothing_new_leaves_no_call_behind() {
    let (desk, target, position) = follower().await;
    desk.set("answer_wait_seconds", 45);
    let before = desk.newest().await;
    let ask = json!({"session_id":target,"after":position,"wait":2});
    let (text, error) = desk.said("read_session", ask).await;
    let answer: Value = serde_json::from_str(&text).unwrap();
    assert!(!error);
    assert_eq!(
        answer,
        json!({"status":"success",
"output":{"position":position,"nothing_new":true,"turns":[]}})
    );
    assert_eq!(desk.newest().await, before);

    // Where the person is asked first, not even that is told without them.
    set_tool_permission(&desk.app, "read_session", access::Permission::Ask).await;
    let ask = json!({"session_id":target,"after":position,"wait":40});
    let call = json!({"name":"read_session","arguments":ask});
    let request = message(&desk.token, "tools/call", call);
    let app = desk.app.clone();
    let asking = tokio::spawn(async move { respond(&app, request).await });
    let begun = std::time::Instant::now();
    while desk.newest().await == before {
        assert!(begun.elapsed() < Duration::from_secs(20));
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    asking.abort();
}

#[tokio::test]
async fn news_ends_the_wait_and_only_then_a_call_starts() {
    let (desk, target, position) = follower().await;
    desk.set("answer_wait_seconds", 45);
    let before = desk.newest().await;
    let arguments = json!({"session_id":target,"after":position,"wait":40});
    let call = json!({"name":"read_session","arguments":arguments});
    let request = message(&desk.token, "tools/call", call);
    let app = desk.app.clone();
    let waiting = tokio::spawn(async move { respond(&app, request).await });
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(desk.newest().await, before, "it waits without a run");
    record(&desk.app, &target, "the news").await;
    let id = tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            match desk.newest().await {
                Some(id) if Some(&id) != before.as_ref() => break id,
                _ => tokio::time::sleep(Duration::from_millis(50)).await,
            }
        }
    });
    let id = id.await.expect("the news started the call");
    let stored = desk.app.run(&id).await.unwrap()["calls"][0]["arguments"].clone();
    assert!(!stored.as_str().unwrap().contains("wait"), "{stored}");
    desk.execute(&id).await;
    let (_, body) = waiting.await.unwrap();
    let text = body["result"]["content"][0]["text"].as_str().unwrap();
    let answer: Value = serde_json::from_str(text).unwrap();
    let answer = &answer["output"];
    assert_eq!(answer["turns"][0]["text"], "the news");
    assert_eq!(answer["turns"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn a_wait_ends_when_access_does_and_never_starts_for_a_chat_out_of_reach() {
    let (desk, target, position) = follower().await;
    desk.set("answer_wait_seconds", 45);
    // A chat that is not there answers at once, by the tool itself.
    let away = json!({"session_id":"not-there","after":position,"wait":40});
    let begun = std::time::Instant::now();
    let call = json!({"name":"read_session","arguments":away});
    let request = message(&desk.token, "tools/call", call);
    let app = desk.app.clone();
    let before = desk.newest().await;
    let waiting = tokio::spawn(async move { respond(&app, request).await });
    while desk.newest().await == before {
        assert!(begun.elapsed() < Duration::from_secs(20));
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    desk.execute(&desk.newest().await.unwrap()).await;
    let (_, body) = waiting.await.unwrap();
    assert_eq!(body["result"]["isError"], true, "{body}");

    let before = desk.newest().await;
    let ask = json!({"session_id":target,"after":position,"wait":40});
    let call = json!({"name":"read_session","arguments":ask});
    let request = message(&desk.token, "tools/call", call);
    let app = desk.app.clone();
    let waiting = tokio::spawn(async move { respond(&app, request).await });
    tokio::time::sleep(Duration::from_secs(1)).await;
    switches(&desk.app, Way::McpTools, true, false).await;
    record(&desk.app, &target, "not for you").await;
    let (status, body) = tokio::time::timeout(Duration::from_secs(20), waiting)
        .await
        .expect("the wait saw it")
        .unwrap();
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(!body.to_string().contains("not for you"));
    assert_eq!(desk.newest().await, before);
}

/// The three build tools are faces of `build_work`: a direct call runs as that, once the name
/// the caller used is on its list.
#[tokio::test]
#[cfg_attr(not(administrator_pack), ignore = "needs the Administrator pack")]
async fn a_build_tool_runs_as_the_one_tool_behind_it() {
    let desk = Desk::new().await;
    grant_host_admin(&desk.app).await;
    for (name, action) in [
        ("build_status", "status"),
        ("build_edit", "begin"),
        ("build_release", "finish"),
    ] {
        set_tool_permission(&desk.app, name, access::Permission::Auto).await;
        let id = desk.begin(name, json!({"action":action})).await;
        let run = desk.app.run(&id).await.unwrap();
        assert_eq!(run["calls"][0]["name"], "build_work", "{name}");
        // Sent again before its end, it is the same call.
        assert_eq!(desk.begin(name, json!({"action":action})).await, id);

        set_tool_permission(&desk.app, name, access::Permission::Off).await;
        let refused = desk
            .answer(name, json!({"action":action,"task_id":"other"}))
            .await;
        assert_eq!(refused["error"]["code"], -32602, "{name}");
        assert_eq!(desk.newest().await.unwrap(), id);
    }
}

/// What the person says to a working agent joins its run, and its follower hears of it.
#[tokio::test]
async fn a_message_to_a_working_agent_is_news_of_its_chat() {
    let (desk, target, _) = follower().await;
    let app = &desk.app;
    let sent = say(app, &target, &uuid(), "Build it").await;
    let run = sent["run_id"].as_str().unwrap().to_owned();
    running(app, &run, "at-work").await;
    let (_, seen) = looked(&desk, json!({"session_id":target})).await;
    let turns = seen["turns"].as_array().unwrap();
    assert_eq!(turns.last().unwrap()["text"], "Build it", "{seen}");
    let position = seen["position"].clone();

    say(app, &target, &uuid(), "Make it blue").await;
    let mut run = app.run(&run).await.unwrap();
    let joined = app.store.followup_consume(&target, "steer", &mut run).await;
    assert!(joined.unwrap());
    let (_, news) = looked(&desk, json!({"session_id":target,"after":position})).await;
    assert_eq!(news["turns"].as_array().unwrap().len(), 1, "{news}");
    assert_eq!(news["turns"][0]["kind"], "user");
    assert_eq!(news["turns"][0]["text"], "Make it blue");
}

#[tokio::test]
async fn words_of_the_person_end_a_wait_without_news() {
    let (desk, target, position) = follower().await;
    desk.set("answer_wait_seconds", 45);
    let before = desk.newest().await;
    let own = desk.chat_of(before.as_ref().unwrap()).await;
    let ask = json!({"session_id":target,"after":position,"wait":40});
    let call = json!({"name":"read_session","arguments":ask});
    let request = message(&desk.token, "tools/call", call);
    let app = desk.app.clone();
    let waiting = tokio::spawn(async move { respond(&app, request).await });
    tokio::time::sleep(Duration::from_secs(1)).await;
    say(&desk.app, &own, &uuid(), "Use the blue one.").await;
    let (_, body) = tokio::time::timeout(Duration::from_secs(20), waiting)
        .await
        .expect("the message ended the wait")
        .unwrap();
    let content = body["result"]["content"].as_array().unwrap();
    assert!(content[0]["text"].as_str().unwrap().contains("nothing_new"));
    assert_eq!(
        content[1]["text"],
        "Messages from the person since your last step:\n\nUse the blue one."
    );
    assert_eq!(desk.newest().await, before);
}

#[tokio::test]
async fn an_app_that_stops_ends_a_wait_for_news() {
    let (desk, target, position) = follower().await;
    desk.set("answer_wait_seconds", 45);
    let before = desk.newest().await;
    let ask = json!({"session_id":target,"after":position,"wait":40});
    let call = json!({"name":"read_session","arguments":ask});
    let request = message(&desk.token, "tools/call", call);
    let app = desk.app.clone();
    let waiting = tokio::spawn(async move { respond(&app, request).await });
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(!waiting.is_finished(), "nothing is new, so it waits");
    desk.app.stop.cancel();
    let (_, body) = tokio::time::timeout(Duration::from_secs(10), waiting)
        .await
        .expect("the stop ended the wait")
        .unwrap();
    let text = body["result"]["content"][0]["text"].as_str().unwrap();
    let answer: Value = serde_json::from_str(text).unwrap();
    assert_eq!(answer["output"]["nothing_new"], true);
    assert_eq!(answer["output"]["position"], position);
    assert_eq!(desk.newest().await, before);
}

/// A call that waited for news has only the rest of its time for a place among the runs.
#[tokio::test]
async fn a_call_waits_for_a_place_no_longer_than_it_may() {
    let desk = Desk::at("member").await;
    let levels = desk.app.store.capability_levels(AGENT).await.unwrap();
    let mut level = levels.levels["member"].clone();
    level.runs_at_once = Some(1);
    let store = &desk.app.store;
    let saved = store.save_capability_level(AGENT, level, levels.revision);
    saved.await.unwrap();
    // It stays queued and holds the one place.
    let first = desk.begin("get_time", json!({})).await;
    let chat = desk.chat_of(&first).await;
    let begun = std::time::Instant::now();
    let args = json!({"section":"a"});
    let (from, most) = (&desk.connection, Duration::from_secs(1));
    let started = start_call(&desk.app, &Tools, from, &chat, WRITE, &args, most).await;
    let Started::NotStarted(refusal) = started.unwrap() else {
        panic!("it found a place");
    };
    assert_eq!(refusal.reason, Reason::Busy, "{refusal:?}");
    assert!(begun.elapsed() < Duration::from_secs(15));
}
