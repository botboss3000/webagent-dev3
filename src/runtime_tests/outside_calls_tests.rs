//! Runtime acceptance tests: direct tool calls of outside agents, from their start to their
//! answer (docs/outside-agents/direct-tools.md).
use super::outside_stop_tests::{chat_of, desk, say};
use super::*;
use crate::api::outside_calls_port::Tools;
use webagent_access_host_storage::AccessRepositoryStore;
use webagent_engine::runtime::outside::{LEFT_OUT, RESERVED};
use webagent_engine::tools::retry_guard;
use webagent_outside_agents::{Connection, Standing, Way};
use webagent_outside_agents_host::{still_open, stopped};
use webagent_outside_run::{
    cancel, start_call, wait_call, Call, Reason, Started, State as Stand, ToolPort,
};

/// A write that every agent has, and that needs no other process.
const WRITE: &str = "task_list_write";

fn seconds() -> i64 {
    i64::try_from(now()).unwrap()
}

/// A person with an open connection for direct calls, and its chat.
async fn direct() -> (TempDir, App, Connection, String) {
    let (root, app) = fixture().await;
    enable_ability(&app, "utilities").await;
    let connection = connected(&app, Way::McpTools).await;
    let sid = conversation(&app).await;
    label_chat(&app, &sid, "outside_agent", &connection).await;
    (root, app, connection, sid)
}

async fn start(app: &App, from: &Connection, sid: &str, tool: &str, args: &Value) -> Call {
    match start_call(app, &Tools, from, sid, tool, args, TEST_TIMEOUT)
        .await
        .unwrap()
    {
        Started::Call(call) => call,
        Started::NotStarted(refusal) => panic!("not started: {refusal:?}"),
    }
}

async fn refusal(app: &App, from: &Connection, sid: &str, tool: &str) -> (Reason, String) {
    match start_call(app, &Tools, from, sid, tool, &json!({}), TEST_TIMEOUT)
        .await
        .unwrap()
    {
        Started::Call(call) => panic!("started: {call:?}"),
        Started::NotStarted(refusal) => (refusal.reason, refusal.text),
    }
}

/// Where call `id` stands, asked for by request `answer`.
async fn read(
    app: &App,
    from: &Connection,
    id: &str,
    answer: &str,
) -> webagent_outside_run::Answer {
    wait_call(app, from, id, 0, 0, answer)
        .await
        .unwrap()
        .unwrap()
}

/// Run call `id` as the loop does.
async fn execute(app: &App, id: &str) {
    let generation = format!("direct-{id}");
    running(app, id, &generation).await;
    let done = execute_run(
        app.clone(),
        id.to_owned(),
        generation,
        CancellationToken::new(),
    );
    tokio::time::timeout(TEST_TIMEOUT, done)
        .await
        .unwrap()
        .unwrap();
}

/// Give call `id` the result `result` without its tool, as the loop stores one.
async fn end(app: &App, id: &str, result: &Value) {
    let mut run = app.run(id).await.unwrap();
    let call = run["calls"][0].clone();
    let (name, call_id) = (
        call["name"].as_str().unwrap(),
        call["call_id"].as_str().unwrap(),
    );
    let args: Value = serde_json::from_str(call["arguments"].as_str().unwrap()).unwrap();
    let retry = webagent_native_catalog::retry(name);
    retry_guard::record(&mut run, name, &args, call_id, Some(result), &retry);
    let item = json!({"type":"function_call_output","call_id":call_id,
        "output":result.to_string()});
    sqlx::query(
        "INSERT INTO interactions(session_id,run_id,step,item,created_at) VALUES(?,?,?,?,1)",
    )
    .bind(run["session_id"].as_str().unwrap())
    .bind(id)
    .bind(format!("tool:{call_id}"))
    .bind(app.store.encode_user_record(&item).unwrap())
    .execute(&app.store.pool)
    .await
    .unwrap();
    run["status"] = json!("completed");
    app.save(&mut run).await.unwrap();
}

async fn count(app: &App, table: &str) -> i64 {
    sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {table}"))
        .fetch_one(&app.store.pool)
        .await
        .unwrap()
}

async fn setting(app: &App, name: &str, value: u32) {
    let mut policy = app.store.read_access_policy().unwrap();
    policy["outside_agents"][name] = json!(value);
    app.store.write_access_policy(&policy).unwrap();
}

/// Every stored call becomes `by` seconds older.
async fn age(app: &App, by: i64) {
    sqlx::query(
        "UPDATE outside_calls SET created_at=created_at-?1,handed_over_at=handed_over_at-?1",
    )
    .bind(by)
    .execute(&app.store.pool)
    .await
    .unwrap();
}

/// A call from its start to its result, without a model. A read asked for again runs again.
#[tokio::test]
async fn a_read_runs_and_its_result_comes_back() {
    let (_root, app, from, sid) = direct().await;
    let call = start(&app, &from, &sid, "get_time", &json!({})).await;
    assert!(!call.repeated && call.notice.is_none());
    assert_eq!(
        read(&app, &from, &call.run_id, "a").await.state,
        Stand::Running
    );
    execute(&app, &call.run_id).await;
    let run = app.run(&call.run_id).await.unwrap();
    assert_eq!(
        (&run["status"], &run["turns"]),
        (&json!("completed"), &json!(0))
    );
    // Its caller has not had the result, so the same call is still this one.
    let again = start(&app, &from, &sid, "get_time", &json!({})).await;
    assert_eq!((&again.run_id, again.repeated), (&call.run_id, true));
    let answer = read(&app, &from, &call.run_id, "a").await;
    assert_eq!(
        (answer.state, answer.tool.as_str()),
        (Stand::Finished, "get_time")
    );
    let result = answer.result.unwrap();
    assert!(!result.is_error && result.next_offset.is_none() && result.total > 0);
    assert_eq!(result.text.chars().count(), result.total);
    let next = start(&app, &from, &sid, "get_time", &json!({})).await;
    assert_ne!(next.run_id, call.run_id);
}

/// How long direct reads take from their start to their answer; printed, since a loaded build
/// server says nothing about the app.
#[tokio::test]
async fn the_time_of_a_direct_read_is_measured() {
    let (_root, app, from, sid) = direct().await;
    let mut times = Vec::new();
    for _ in 0..20 {
        let begun = std::time::Instant::now();
        let call = start(&app, &from, &sid, "get_time", &json!({})).await;
        execute(&app, &call.run_id).await;
        let answer = read(&app, &from, &call.run_id, "time").await;
        assert_eq!(answer.state, Stand::Finished);
        times.push(begun.elapsed().as_millis());
    }
    times.sort_unstable();
    println!("direct get_time: p50 {} ms, p95 {} ms", times[9], times[18]);
}

#[tokio::test]
async fn identical_calls_at_once_are_one_run() {
    let (_root, app, from, sid) = direct().await;
    let args = json!({"section":{"title":"Part a"}});
    let calls =
        futures_util::future::join_all((0..20).map(|_| start(&app, &from, &sid, WRITE, &args)))
            .await;
    assert_eq!(calls.iter().filter(|call| !call.repeated).count(), 1);
    assert!(calls.iter().all(|call| call.run_id == calls[0].run_id));
    assert_eq!(count(&app, "outside_calls").await, 1);
    assert_eq!(count(&app, "run_index").await, 1);
    // Other arguments are another call.
    let other = start(
        &app,
        &from,
        &sid,
        WRITE,
        &json!({"section":{"title":"Part b"}}),
    )
    .await;
    assert!(!other.repeated);
}

/// A finished write is answered from store for a minute; then the repeat guard holds it, and
/// lets it through when it is meant.
#[tokio::test]
async fn a_repeated_write_never_runs_twice_by_accident() {
    let (_root, app, from, sid) = direct().await;
    let args = json!({"section":{"title":"Part a"}});
    let first = start(&app, &from, &sid, WRITE, &args).await;
    end(
        &app,
        &first.run_id,
        &json!({"status":"success","output":"saved"}),
    )
    .await;
    let call_id = app.run(&first.run_id).await.unwrap()["calls"][0]["call_id"].clone();
    let call_id = call_id.as_str().unwrap().to_owned();
    let answer = read(&app, &from, &first.run_id, "1").await;
    assert_eq!(answer.state, Stand::Finished);

    let stored = start(&app, &from, &sid, WRITE, &args).await;
    assert_eq!((&stored.run_id, stored.repeated), (&first.run_id, true));
    assert!(stored.notice.unwrap().contains(&call_id));

    age(&app, 61).await;
    let held = start(&app, &from, &sid, WRITE, &args).await;
    assert!(!held.repeated);
    execute(&app, &held.run_id).await;
    let answer = read(&app, &from, &held.run_id, "2").await;
    let result = answer.result.unwrap();
    assert!(
        result.is_error && result.text.contains(&call_id),
        "{}",
        result.text
    );

    let meant =
        json!({"section":{"title":"Part a"},"_repeat_of":call_id,"_repeat_reason":"asked for"});
    let meant = start(&app, &from, &sid, WRITE, &meant).await;
    assert!(!meant.repeated);
    let run = app.run(&meant.run_id).await.unwrap();
    let key = retry_guard::key(WRITE, &args);
    assert_eq!(
        run["retry_guard"]["actions"][&key]["call_id"],
        call_id.as_str()
    );
    end(
        &app,
        &meant.run_id,
        &json!({"status":"success","output":"saved"}),
    )
    .await;
    read(&app, &from, &meant.run_id, "3").await;

    // In another burst it is an ordinary call again.
    age(&app, 3_601).await;
    let later = start(&app, &from, &sid, WRITE, &args).await;
    assert!(!later.repeated);
    assert!(app.run(&later.run_id).await.unwrap()["retry_guard"].is_null());
}

/// Another person's app, another app of this person, and an id that never was answer alike.
#[tokio::test]
async fn a_call_is_only_there_for_the_connection_that_made_it() {
    let (_root, app, from, sid) = direct().await;
    let call = start(&app, &from, &sid, WRITE, &json!({})).await;
    outside_stop_tests::connection(&app, "other", "other.example", "mcp_tools").await;
    let Standing::Open(other) = still_open(&app.store, "other", seconds()).await.unwrap() else {
        panic!("the other connection is not open");
    };
    let mut stranger = from.clone();
    stranger.user_id = "someone-else".into();
    for (asks, id) in [
        (&*other, call.run_id.as_str()),
        (&stranger, call.run_id.as_str()),
        (&from, "00000000-0000-4000-8000-000000000000"),
    ] {
        assert_eq!(wait_call(&app, asks, id, 0, 0, "x").await.unwrap(), None);
        assert_eq!(cancel(&app, &Tools, asks, id, "x").await.unwrap(), None);
    }
    assert_eq!(app.run(&call.run_id).await.unwrap()["status"], "queued");
    // Not even the same call in the same chat finds it.
    assert_eq!(
        refusal(&app, &other, &sid, WRITE).await.0,
        Reason::AccessEnded
    );
    let own = chat_of(&app, "other", "mcp_tools").await;
    let theirs = start(&app, &other, &own, WRITE, &json!({})).await;
    assert_ne!(theirs.run_id, call.run_id);
    let started = start_call(
        &app,
        &Tools,
        &stranger,
        &sid,
        WRITE,
        &json!({}),
        TEST_TIMEOUT,
    )
    .await;
    assert!(started.is_err());

    // A chat that is hidden takes its calls with it.
    let mut session = app.store.get(&key("session", &own)).await.unwrap().unwrap();
    session["designer_hidden"] = json!(true);
    sqlx::query("UPDATE docs SET value=? WHERE key=?")
        .bind(app.store.encode_user_record(&session).unwrap())
        .bind(key("session", &own))
        .execute(&app.store.pool)
        .await
        .unwrap();
    app.store.invalidate_document(&key("session", &own));
    let hidden = wait_call(&app, &other, &theirs.run_id, 0, 0, "x").await;
    assert_eq!(hidden.unwrap(), None);
    assert_eq!(
        refusal(&app, &other, &own, "get_time").await.0,
        Reason::AccessEnded
    );
}

/// Whatever forbids a call says so before anything is stored.
#[tokio::test]
async fn a_call_that_may_not_start_leaves_nothing_behind() {
    let (_root, app, from, sid) = direct().await;
    let unknown = refusal(&app, &from, &sid, "no_such_tool").await;
    assert_eq!(unknown.0, Reason::UnknownTool);
    // One left out for outside agents and one that is off say the same.
    assert_eq!(refusal(&app, &from, &sid, "context_assets").await, unknown);
    set_tool_permission(&app, "get_time", access::Permission::Off).await;
    assert_eq!(refusal(&app, &from, &sid, "get_time").await, unknown);

    switches(&app, Way::McpTools, false, true).await;
    assert_eq!(
        refusal(&app, &from, &sid, WRITE).await.0,
        Reason::AccessEnded
    );
    switches(&app, Way::McpTools, true, false).await;
    assert_eq!(
        refusal(&app, &from, &sid, WRITE).await.0,
        Reason::AccessEnded
    );
    switches(&app, Way::McpTools, true, true).await;

    app.store
        .put("control", &json!({"shutoff":true}))
        .await
        .unwrap();
    assert_eq!(
        refusal(&app, &from, &sid, WRITE).await.0,
        Reason::AppStopped
    );
    app.store
        .put("control", &json!({"shutoff":false}))
        .await
        .unwrap();

    let chat = app.store.get(&key("session", &sid)).await.unwrap().unwrap();
    stopped(&app.store, &sid, &chat, Vec::new()).await.unwrap();
    assert_eq!(
        refusal(&app, &from, &sid, WRITE).await.0,
        Reason::StoppedByPerson
    );

    for table in ["outside_calls", "run_index"] {
        assert_eq!(count(&app, table).await, 0, "{table}");
    }
}

/// Calls close together are one message of the person; a connection has so many unfinished ones.
#[tokio::test]
async fn calls_close_together_count_as_one_message() {
    let (_root, app, from, sid) = direct().await;
    let turns = || async {
        let turns: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM docs WHERE key GLOB 'turn:*'")
            .fetch_one(&app.store.pool)
            .await
            .unwrap();
        turns
    };
    for title in ["Part a", "Part b", "Part c"] {
        start(
            &app,
            &from,
            &sid,
            WRITE,
            &json!({"section":{"title":title}}),
        )
        .await;
    }
    assert_eq!(turns().await, 1);
    age(&app, 601).await;
    start(
        &app,
        &from,
        &sid,
        WRITE,
        &json!({"section":{"title":"Part d"}}),
    )
    .await;
    assert_eq!(turns().await, 2);
    setting(&app, "max_open_calls", 4).await;
    let (reason, text) = refusal(&app, &from, &sid, "get_time").await;
    assert_eq!(reason, Reason::TooManyOpen);
    assert!(text.starts_with("4 calls"), "{text}");
}

#[tokio::test]
async fn a_cancelled_call_did_not_run_and_a_finished_one_keeps_its_result() {
    let (_root, app, from, sid) = direct().await;
    let waiting = start(
        &app,
        &from,
        &sid,
        WRITE,
        &json!({"section":{"title":"Part a"}}),
    )
    .await;
    for request in ["1", "2"] {
        let answer = cancel(&app, &Tools, &from, &waiting.run_id, request).await;
        assert_eq!(answer.unwrap().unwrap().state, Stand::NotRun);
    }
    let done = start(
        &app,
        &from,
        &sid,
        WRITE,
        &json!({"section":{"title":"Part b"}}),
    )
    .await;
    end(
        &app,
        &done.run_id,
        &json!({"status":"success","output":"saved"}),
    )
    .await;
    let answer = cancel(&app, &Tools, &from, &done.run_id, "3").await;
    let answer = answer.unwrap().unwrap();
    assert_eq!(answer.state, Stand::Finished);
    assert!(answer.result.unwrap().text.contains("saved"));
}

/// The question that a call asked is taken back with the call: the caller reads that it was
/// cancelled, and the person no longer sees it open.
#[tokio::test]
async fn a_cancelled_question_is_closed_for_the_person_too() {
    let (_root, app, from, sid) = direct().await;
    let question = json!({"component_id":"colour","type":"choice","title":"Colour",
        "expected_revision":0,"data":{"prompt":"Which one?",
            "options":[{"id":"a","label":"Blue"},{"id":"b","label":"Red"}]}});
    let call = start(&app, &from, &sid, "ask_user_form", &question).await;
    execute(&app, &call.run_id).await;
    let asked = read(&app, &from, &call.run_id, "1").await;
    assert_eq!(asked.state, Stand::WaitingForPerson, "{asked:?}");
    let answer = cancel(&app, &Tools, &from, &call.run_id, "2").await;
    let answer = answer.unwrap().unwrap();
    assert_eq!((answer.state, answer.result), (Stand::NotRun, None));
    assert_eq!(
        answer.text.unwrap(),
        "It was cancelled before the person answered."
    );
    let card = app.store.base_component(&sid, "colour").await.unwrap();
    let state = &card.unwrap()["artifact"]["lifecycle"]["user_state"];
    assert_eq!(state, "dismissed");
}

/// The list holds what the agent has, less what makes no sense outside, and says of each tool
/// what a caller has to know.
#[tokio::test]
async fn the_tools_offered_are_the_agents_own_less_those_left_out() {
    let (_root, app, from, sid) = direct().await;
    let tools = Tools.offered(&app, &from, Some(&sid)).await.unwrap();
    let find = |name: &str| tools.iter().find(|tool| tool["name"] == name);
    assert!(tools.is_sorted_by_key(|tool| tool["name"].as_str().unwrap()));
    let definitions = webagent_abilities::tool_definitions::definitions();
    for name in LEFT_OUT {
        assert!(find(name).is_none(), "{name}");
        // A renamed tool must not slip back in. The audit tools are in the Administrator pack.
        if cfg!(administrator_pack) || !name.contains("audit") {
            assert!(definitions.contains_key(name), "{name} is no tool any more");
        }
    }
    for name in RESERVED {
        assert!(
            !definitions.contains_key(name),
            "{name} is the endpoint's own"
        );
    }
    let time = find("get_time").unwrap();
    assert_eq!(
        (&time["effect"], &time["critical"]),
        (&json!("read"), &json!(false))
    );
    assert_eq!(
        (&time["asks_person"], &time["has_guide"]),
        (&json!(false), &json!(true))
    );
    assert!(time["parameters"]["properties"]["_repeat_of"].is_null());
    let write = find(WRITE).unwrap();
    assert_eq!(write["effect"], "write");
    assert!(write["parameters"]["properties"]["_repeat_of"].is_object());
    set_tool_permission(&app, "get_time", access::Permission::Ask).await;
    let tools = Tools.offered(&app, &from, Some(&sid)).await.unwrap();
    let time = tools
        .iter()
        .find(|tool| tool["name"] == "get_time")
        .unwrap();
    assert_eq!(time["asks_person"], true);
}

/// An outside agent has no prompt of this app, so a guide always comes with its text.
#[tokio::test]
async fn a_guide_always_comes_with_its_text() {
    let (_root, app, from, sid) = direct().await;
    for (skill, there) in [(WRITE, true), ("task_progress", true), ("../base", false)] {
        let call = start(&app, &from, &sid, "load_skill", &json!({"skill":skill})).await;
        execute(&app, &call.run_id).await;
        let answer = read(&app, &from, &call.run_id, skill).await;
        let text = answer.result.unwrap().text;
        assert!(!text.contains("already_available"), "{skill}: {text}");
        assert_eq!(
            text.contains("The text of this guidance follows."),
            there,
            "{skill}: {text}"
        );
    }
}

/// What the person wrote comes with the next answer, and again when that answer is asked for
/// again. It is never mixed with the app's own notices.
#[tokio::test]
async fn the_persons_words_come_with_the_next_answer() {
    let (_root, app) = desk().await;
    enable_ability(&app, "utilities").await;
    switches(&app, Way::McpTools, true, true).await;
    let Standing::Open(from) = still_open(&app.store, "tools", seconds()).await.unwrap() else {
        panic!("the connection is not open");
    };
    let sid = chat_of(&app, "tools", "mcp_tools").await;
    say(&app, &sid, &uuid(), "Use the blue one.").await;
    let call = start(&app, &from, &sid, "get_time", &json!({})).await;
    for _ in 0..2 {
        let answer = read(&app, &from, &call.run_id, "first").await;
        assert_eq!(answer.messages.len(), 1);
        assert_eq!(answer.messages[0].text, "Use the blue one.");
        assert!(answer.notices.is_empty());
    }
    let next = read(&app, &from, &call.run_id, "second").await;
    assert!(next.messages.is_empty());
}
