//! What the agent does for staff in somebody else's chat: a call that changes anything waits for
//! the chat's owner on every path that decides one (docs/shared-conversations.md, "Approvals").
use super::shared_choices_tests::{call, join, person, request, sign_in, waiting_run};
use super::shared_staff_tests::{operator, reviewable_chat, AGENT};
use super::*;
use crate::shared_chat::live_access;
use crate::store::participation::ParticipationStoreExt;
use webagent_access::authority::{LiveAccess, AGENT_CHANGE_TOOLS};
use webagent_access::Reason;

/// A tool that changes something and one that only reads, both set to run without asking.
const CHANGES: &str = "sandbox_present";
const READS: &str = "get_time";

fn loaded() -> Value {
    json!(["sandbox", "utilities"])
}

/// The administrator's chat with an Operator in it as staff: chat, staff member, their cookie.
async fn staffed(app: &App) -> (String, String, String) {
    let _ = settings(State(app.clone()), Json(json!({"model":"pinned-model"})))
        .await
        .unwrap();
    fixture_model(app, "pinned-model").await;
    for ability in ["sandbox", "utilities"] {
        grant_everywhere(app, ability).await;
    }
    for tool in [CHANGES, READS] {
        set_tool_permission(app, tool, access::Permission::Auto).await;
    }
    let sid = reviewable_chat(app, "admin").await;
    let sam = operator(app, "staff-calls-sam").await;
    let cookie = sign_in(app, &sam).await;
    let (status, answer) = call(app, &cookie, "POST", &format!("{sid}/join"), json!({})).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    (sid, sam, cookie)
}

/// What `person` gets for `tool` in the chat, before the execution mode.
async fn decision(app: &App, sid: &str, person: &str, tool: &str) -> access::ToolDecision {
    let access = live_access(&app.store, person, sid, AGENT).await.unwrap();
    let engine = app.engine();
    let (_, visibility, state) = engine.ability_controls_for(sid, person).await.unwrap();
    engine.live_tool_decision(&access, tool, &visibility, &state, &loaded())
}

/// A run of the staff member whose model just asked for `tools`, taken by the loop.
async fn asking(app: &App, sid: &str, sam: &str, cookie: &str, tools: &[&str]) -> String {
    let body = json!({"client_message_id":uuid(),"text":"please"});
    let (status, sent) = call(app, cookie, "POST", &format!("{sid}/messages"), body).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{sent}");
    let id = sent["run_id"].as_str().unwrap().to_owned();
    let mut run = app.run(&id).await.unwrap();
    assert_eq!(run["requester_user_id"], sam);
    let mut input = app.store.shared_model_context(sid, sam).await.unwrap();
    let calls: Vec<Value> = tools
        .iter()
        .map(|tool| {
            let args = if *tool == CHANGES {
                json!({"element":"card","title":"Card","description":"A card"})
            } else {
                json!({})
            };
            json!({"type":"function_call","call_id":format!("call-{tool}"),"name":tool,
                "arguments":args.to_string()})
        })
        .collect();
    input.extend(calls.iter().cloned());
    run["input"] = json!(input);
    run["context_hydration_pending"] = json!(false);
    run["loaded_abilities"] = loaded();
    run["phase"] = json!("tools");
    run["call_index"] = json!(0);
    run["calls"] = json!(calls);
    app.store.put(&key("run", &id), &run).await.unwrap();
    id
}

/// Short enough for a failed check's log: the run's error and what the model got last.
fn why(run: &Value) -> String {
    let last = run["input"].as_array().and_then(|input| input.last());
    let last = last.map(Value::to_string).unwrap_or_default();
    format!(
        "{} {}",
        run["error"],
        last.chars().take(300).collect::<String>()
    )
}

async fn go_on(app: &App, id: &str, generation: &str) -> Value {
    running(app, id, generation).await;
    execute_run(
        app.clone(),
        id.into(),
        generation.into(),
        CancellationToken::new(),
    )
    .await
    .unwrap();
    app.run(id).await.unwrap()
}

/// Only staff are asked for: the chat's owner and a person who joined keep what they had, and
/// so does the staff member in a chat of their own.
#[tokio::test]
async fn only_staff_in_somebody_elses_chat_get_the_question() {
    let (_root, app) = fixture().await;
    let (sid, sam, _) = staffed(&app).await;
    share_chats(&app, true).await;
    let bob = person(&app, "staff-calls-bob", true).await;
    join(&app, &sid, &bob).await;
    for (who, staff) in [
        (sam.as_str(), true),
        (bob.as_str(), false),
        ("admin", false),
    ] {
        let asks = if staff {
            access::Permission::Ask
        } else {
            access::Permission::Auto
        };
        let changes = decision(&app, &sid, who, CHANGES).await;
        assert_eq!(changes.permission, asks, "{who}");
        let mode = app.engine().session_mode_for(&sid, who).await.unwrap();
        assert_eq!(mode["shared"], true, "{who}");
        assert_eq!(changes.for_execution_mode(&mode).permission, asks, "{who}");
        let reads = decision(&app, &sid, who, READS).await;
        assert_eq!(reads.permission, access::Permission::Auto, "{who}");
        // The agent's own task list in the chat is no change to ask about.
        let list = decision(&app, &sid, who, "task_list_write").await;
        assert_eq!(list.permission, access::Permission::Auto, "{who}");
        let held = live_access(&app.store, who, &sid, AGENT).await.unwrap();
        for tool in AGENT_CHANGE_TOOLS {
            let reason = held.tool_decision(tool, true, true).reason;
            assert_eq!(reason == Reason::NotInThisChat, staff, "{who} {tool}");
        }
    }
    set_tool_permission(&app, CHANGES, access::Permission::Off).await;
    let off = decision(&app, &sid, &sam, CHANGES).await;
    assert_eq!(off.permission, access::Permission::Off);

    let staff = |access: LiveAccess| access.staff_in_chat;
    let hers = app.store.for_user(&sam).await.unwrap();
    let own = reviewable_chat(&app, &sam).await;
    assert!(!staff(live_access(&hers, &sam, &own, AGENT).await.unwrap()));
    // A path that cannot tell whose chat it is asks: no such chat, or read in the wrong store.
    for (store, chat) in [(&app.store, "no-such-chat"), (&hers, sid.as_str())] {
        let access = live_access(store, &sam, chat, AGENT).await.unwrap();
        assert!(staff(access), "{chat}");
    }
}

/// A single call, one of several at once and one decided again after a restart all wait, while a
/// read beside them does not; the last check before a call starts lets it through only approved.
#[tokio::test]
async fn staff_writes_always_ask_the_chat_owner() {
    for tools in [vec![CHANGES], vec![READS, CHANGES]] {
        let (_root, app) = fixture().await;
        let (sid, sam, cookie) = staffed(&app).await;
        let id = asking(&app, &sid, &sam, &cookie, &tools).await;
        for generation in ["first", "restarted"] {
            let run = go_on(&app, &id, generation).await;
            assert_eq!(
                run["status"],
                "waiting_approval",
                "{generation}: {}",
                why(&run)
            );
            assert_eq!(run["pending"]["name"], CHANGES, "{generation}");
            // No approval of it can be kept for a later call.
            assert!(run["pending"]["remember"].is_null(), "{generation}");
            if tools.len() > 1 {
                assert_ne!(run["batch"][0]["state"], "waiting", "{generation}");
            }
            // The loop ended before the card: the call is decided from the start again.
            let mut again = run.clone();
            again["status"] = json!("queued");
            again["pending"] = Value::Null;
            again["batch"] = Value::Null;
            app.store.put(&key("run", &id), &again).await.unwrap();
        }
        let mut run = go_on(&app, &id, "last").await;
        let pending = run["pending"].clone();
        let args = pending["arguments"].clone();
        let approval = pending["id"].as_str().unwrap();
        run["generation"] = json!("last");
        run["batch"] = Value::Null;
        run["status"] = json!("running");
        run["pending"]["state"] = json!("executing");
        run["pending"]["decision"] = json!("consumed");
        for approved in [false, true] {
            run["pending"]["human_approved"] = json!(approved);
            app.store.put(&key("run", &id), &run).await.unwrap();
            let starts = app
                .engine()
                .foreground_authorized(&sid, &id, "last", CHANGES, &args, approval)
                .await
                .unwrap();
            assert_eq!(starts, approved, "{tools:?}");
        }
    }
}

/// The staff member's call is the chat owner's to decide, once, and the card says who asks. A
/// joined person's card does not change.
#[tokio::test]
async fn staff_cannot_approve_their_own_request() {
    let (_root, app) = fixture().await;
    let (sid, sam, cookie) = staffed(&app).await;
    let owner = sign_in(&app, "admin").await;
    let id = asking(&app, &sid, &sam, &cookie, &[CHANGES]).await;
    let run = go_on(&app, &id, "asks").await;
    assert_eq!(run["status"], "waiting_approval", "{}", why(&run));
    let bob = person(&app, "staff-calls-joined", true).await;
    let bobs = waiting_run(&app, &id, &bob).await;
    let (status, shown) = call(&app, &owner, "GET", &sid, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{shown}");
    let card = |id: &str| {
        let rows = shown["runs"].as_array().unwrap();
        rows.iter().find(|row| row["id"] == id).unwrap()["pending"].clone()
    };
    let asked = card(&id)["asked_by"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert!(
        asked.ends_with(&format!(" (staff) asks to use {CHANGES}")),
        "{asked}"
    );
    assert!(card(&bobs)["asked_by"].is_null());
    // Either is somebody else's request, which a website's script may not decide for the owner.
    assert_eq!(card(&id)["by_other"], true);
    assert_eq!(card(&bobs)["by_other"], true);

    let url = format!(
        "approvals/{}/decision",
        run["pending"]["id"].as_str().unwrap()
    );
    let remember = json!({"match":"values","reach":"chat"});
    for (who, keep, expected) in [
        (&cookie, None, StatusCode::FORBIDDEN),
        (&owner, Some(remember), StatusCode::BAD_REQUEST),
        (&owner, None, StatusCode::OK),
    ] {
        let mut body = json!({"client_request_id":uuid(),"decision":"approve"});
        if let Some(keep) = keep {
            body["remember"] = keep;
        }
        let (status, answer) = request(&app, who, "POST", &url, body).await;
        assert_eq!(status, expected, "{answer}");
    }
}

/// An automation that staff make from somebody else's chat runs with their own rights, so the
/// chat owner's approval of the call does not also approve what it may do later.
#[tokio::test]
async fn the_chat_owners_approval_does_not_speak_for_a_staff_automation() {
    let (_root, app) = fixture().await;
    let (sid, sam, _) = staffed(&app).await;
    share_chats(&app, true).await;
    let bob = person(&app, "staff-calls-automation", true).await;
    join(&app, &sid, &bob).await;
    for (who, speaks) in [(sam.as_str(), false), (bob.as_str(), true), ("admin", true)] {
        let mut theirs = app.clone();
        theirs.chat_actor = Some(who.to_owned());
        let answer = crate::modules::approval_speaks_for_actor(&theirs, &sid, AGENT).await;
        assert_eq!(answer.unwrap(), speaks, "{who}");
    }
}
