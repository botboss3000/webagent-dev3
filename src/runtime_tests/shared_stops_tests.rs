//! Who stops work, takes a waiting message back and answers a panel in a shared chat
//! (docs/shared-conversations.md, "Stopping work" and "Panels").
use super::shared_choices_tests::{call, join, person, request, sign_in, waiting_run};
use super::*;
use crate::store::session::FollowupQueueStoreExt;
use webagent_chat_host_storage::SharedChatStore;

/// A shared chat with two people who joined it: `(chat, one of its runs, Bob, Eve)`.
async fn shared(app: &App, name: &str) -> (String, String, String, String) {
    let sid = conversation(app).await;
    let rid = queued(app, &sid).await;
    share_chats(app, true).await;
    let bob = person(app, &format!("{name}-bob"), true).await;
    let eve = person(app, &format!("{name}-eve"), true).await;
    join(app, &sid, &bob).await;
    join(app, &sid, &eve).await;
    (sid, rid, bob, eve)
}

async fn stop(app: &App, cookie: &str, run: &str) -> (StatusCode, Value) {
    let body = json!({"client_request_id":uuid()});
    request(app, cookie, "POST", &format!("runs/{run}/cancel"), body).await
}

#[tokio::test]
async fn people_stop_their_own_work_and_the_owner_any() {
    let (_root, app) = fixture().await;
    let (_, rid, bob, eve) = shared(&app, "stops").await;
    let bobs = waiting_run(&app, &rid, &bob).await;
    let again = waiting_run(&app, &rid, &bob).await;
    let (bob, eve, owner) = (
        sign_in(&app, &bob).await,
        sign_in(&app, &eve).await,
        sign_in(&app, "admin").await,
    );
    assert_eq!(stop(&app, &eve, &bobs).await.0, StatusCode::FORBIDDEN);
    assert_eq!(stop(&app, &bob, &rid).await.0, StatusCode::FORBIDDEN);
    assert_eq!(app.run(&bobs).await.unwrap()["status"], "waiting_approval");
    for (cookie, run) in [(&bob, &bobs), (&owner, &again), (&owner, &rid)] {
        assert_eq!(stop(&app, cookie, run).await.0, StatusCode::OK);
        assert_eq!(app.run(run).await.unwrap()["status"], "cancelled");
    }
}

/// The owner ending someone's run in the middle of a write ends it for good, with the unknown
/// outcome kept; the person's own stop leaves it to them to review.
#[tokio::test]
async fn a_run_the_owner_ends_mid_write_does_not_wait_for_a_review() {
    let (_root, app) = fixture().await;
    let (_, rid, bob, _) = shared(&app, "midwrite").await;
    for (who, status) in [(bob.as_str(), "recovery"), ("admin", "cancelled")] {
        let id = waiting_run(&app, &rid, &bob).await;
        let mut run = app.run(&id).await.unwrap();
        run["status"] = json!("running");
        run["pending"] = json!({"id":uuid(),"call_id":"write","name":"file_write",
            "arguments":{},"state":"executing"});
        app.store.put(&format!("run:{id}"), &run).await.unwrap();
        let cookie = sign_in(&app, who).await;
        let (code, shown) = stop(&app, &cookie, &id).await;
        assert_eq!(code, StatusCode::OK, "{shown}");
        let run = app.run(&id).await.unwrap();
        assert_eq!(run["status"], status, "{who}");
        assert_eq!(run["recovery_abandoned"] == true, who == "admin", "{who}");
    }
}

/// "stop" typed by someone who joined ends their own run only; with none of theirs going it is an
/// ordinary message.
#[tokio::test]
async fn a_typed_stop_ends_only_the_writers_own_run() {
    let (_root, app) = fixture().await;
    let (sid, rid, bob, _) = shared(&app, "typed").await;
    let cookie = sign_in(&app, &bob).await;
    let bobs = waiting_run(&app, &rid, &bob).await;
    let say = || async {
        let body = json!({"client_message_id":uuid(),"text":"stop"});
        let url = format!("{sid}/messages");
        let (status, sent) = call(&app, &cookie, "POST", &url, body).await;
        assert_eq!(status, StatusCode::ACCEPTED, "{sent}");
        sent
    };
    assert_eq!(say().await["stopped_run"]["id"], bobs.as_str());
    assert_eq!(app.run(&bobs).await.unwrap()["status"], "cancelled");
    assert!(say().await["stopped_run"].is_null());
    assert_eq!(app.run(&rid).await.unwrap()["status"], "queued");
}

#[tokio::test]
async fn a_waiting_message_is_taken_back_by_its_writer_or_the_owner() {
    let (_root, app) = fixture().await;
    let (sid, _, bob, eve) = shared(&app, "withdraw").await;
    let key = format!("session:{sid}");
    let mut session = app.store.get(&key).await.unwrap().unwrap();
    let item = |rid: &str, author: &str| json!({"message":{"role":"user","content":"later","run_id":rid,"author_id":author},"docs":[]});
    session["message_queue"] = json!([
        item("queued-bob", &bob),
        item("queued-eve", &eve),
        item("queued-last", &eve)
    ]);
    app.store.put(&key, &session).await.unwrap();
    let (bob, eve, owner) = (
        sign_in(&app, &bob).await,
        sign_in(&app, &eve).await,
        sign_in(&app, "admin").await,
    );
    for (cookie, message, expected) in [
        (&bob, "queued-eve", StatusCode::FORBIDDEN),
        (&bob, "queued-bob", StatusCode::OK),
        (&bob, "queued-bob", StatusCode::NOT_FOUND),
        (&eve, "queued-eve", StatusCode::OK),
        (&owner, "queued-last", StatusCode::OK),
    ] {
        let url = format!("{sid}/queued/{message}");
        let (status, answer) = call(&app, cookie, "DELETE", &url, Value::Null).await;
        assert_eq!(status, expected, "{message}: {answer}");
    }
    let session = app.store.get(&key).await.unwrap().unwrap();
    assert_eq!(session["message_queue"], json!([]));
    let meta = app.store.get("message_meta:queued-bob").await.unwrap();
    assert_eq!(meta.unwrap()["context_eligible"], false);
}

/// A panel is for the person whose run drew it and for the owner; an audit card and what runs in
/// the background are the owner's.
#[tokio::test]
async fn a_panel_is_answered_by_who_it_was_shown_to_or_the_owner() {
    let (_root, app) = fixture().await;
    let (sid, rid, bob, eve) = shared(&app, "panels").await;
    let drawn = waiting_run(&app, &rid, &bob).await;
    for (id, kind) in [("form", "choice"), ("audit", "audit_card")] {
        let panel = json!({"schema_version":1,"revision":1,"kind":"component","id":id,
            "session_id":sid,"updated_by_run":drawn,"created_at":1,"after_seq":0,
            "origin":{"run_id":drawn,"call_id":"call"},
            "artifact":{"id":id,"type":kind,"title":"Colour","placement":"inline",
                "data":{"prompt":"Which?","options":[{"id":"option-1","label":"Blue"},
                    {"id":"option-2","label":"Red"}]},"lifecycle":{},"authority":"user_reply"}});
        app.store
            .put(&format!("base_component:{sid}:{id}"), &panel)
            .await
            .unwrap();
    }
    let (bob, eve, owner) = (
        sign_in(&app, &bob).await,
        sign_in(&app, &eve).await,
        sign_in(&app, "admin").await,
    );
    let answer =
        || json!({"answer":{"option_id":"option-1"},"revision":1,"client_message_id":uuid()});
    for (cookie, panel) in [(&eve, "form"), (&eve, "audit"), (&bob, "audit")] {
        for (action, body) in [("answer", answer()), ("dismiss", json!({}))] {
            let url = format!("{sid}/components/{panel}/{action}");
            let (status, _) = call(&app, cookie, "POST", &url, body).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{panel} {action}");
        }
    }
    let url = format!("{sid}/components/form/answer");
    let (status, sent) = call(&app, &bob, "POST", &url, answer()).await;
    assert!(status.is_success(), "{status} {sent}");
    let (status, running) =
        call(&app, &bob, "GET", &format!("{sid}/background"), Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(running, json!({"count":0,"processes":[]}));
    let (status, sent) = call(
        &app,
        &owner,
        "POST",
        &format!("{sid}/components/audit/dismiss"),
        json!({}),
    )
    .await;
    // The owner gets past the check; an audit card is answered, never dismissed.
    assert_eq!(status, StatusCode::BAD_REQUEST, "{sent}");
}

/// Someone joining changes what the owner's own rows say, so the cursor from before is refused.
#[tokio::test]
async fn a_run_cursor_from_before_a_join_reads_every_run_again() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    queued(&app, &sid).await;
    share_chats(&app, true).await;
    let bob = person(&app, "cursor-bob", true).await;
    let owner = sign_in(&app, "admin").await;
    let (_, first) = call(&app, &owner, "GET", &sid, Value::Null).await;
    let cursor = first["run_cursor"].as_str().unwrap();
    assert!(cursor.ends_with(".p"), "{cursor}");
    join(&app, &sid, &bob).await;
    let url = format!(
        "{sid}?since={}&history_revision={}&runs_after={cursor}",
        first["last_seq"].as_i64().unwrap_or(0),
        first["session"]["history_revision"].as_u64().unwrap_or(0)
    );
    let (_, second) = call(&app, &owner, "GET", &url, Value::Null).await;
    assert_eq!(second["runs_delta"], false);
    assert_eq!(second["runs"].as_array().unwrap().len(), 1);
    assert!(second["run_cursor"].as_str().unwrap().ends_with(".s"));
}

/// Stages the result of a background call that `run` left going.
async fn stage(app: &App, sid: &str, event: &str, run: &str) -> String {
    let key = format!("background_notice:{sid}:{event}");
    let notice = json!({"source":"tool","title":"python","status":"success","task_id":event,
        "reply":"done","run_id":run,"key":key,"event_key":event,"session_id":sid,"created_at":1});
    app.store.put(&key, &notice).await.unwrap();
    key
}

/// A result of someone's own background call starts a run of theirs, never the owner's; once they
/// are gone, or when the run it came from is unknown, it is kept in the chat and starts nothing.
#[tokio::test]
async fn a_background_result_goes_on_for_whoever_asked_for_it() {
    let (_root, app) = fixture().await;
    let (sid, rid, bob, _) = shared(&app, "notices").await;
    let bobs = waiting_run(&app, &rid, &bob).await;
    let keys = [
        stage(&app, &sid, "of-bob", &bobs).await,
        stage(&app, &sid, "of-owner", &rid).await,
    ];
    crate::session_messaging::deliver_notices(&app)
        .await
        .unwrap();
    for key in keys {
        assert!(app.store.get(&key).await.unwrap().is_none(), "{key}");
    }
    let session_key = format!("session:{sid}");
    let session = app.store.get(&session_key).await.unwrap().unwrap();
    let queue = session["message_queue"].as_array().unwrap();
    assert_eq!(queue.len(), 1);
    assert_eq!(queue[0]["message"]["author_id"], bob.as_str());
    let started = queue[0]["docs"].as_array().unwrap();
    assert_eq!(started.len(), 1);
    assert_eq!(started[0][1]["requester_user_id"], bob.as_str());
    let id = queue[0]["message"]["run_id"].as_str().unwrap();
    let meta = app.store.get(&format!("message_meta:{id}")).await.unwrap();
    let meta = meta.unwrap();
    assert_eq!(meta["author_name"], "Background update");
    assert_eq!(meta["platform_notice"]["notices"][0]["title"], "python");
    let entries = app.store.followup_queue(&sid).await.unwrap()["entries"].clone();
    assert_eq!(entries.as_array().unwrap().len(), 1);
    assert_eq!(entries[0]["status"], "pending");
    assert_eq!(entries[0]["template"]["requester_user_id"], "admin");

    let owner = sign_in(&app, "admin").await;
    let url = format!("{sid}/people/{bob}");
    let (status, answer) = call(&app, &owner, "DELETE", &url, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    for (event, run) in [("late", bobs.as_str()), ("unknown", "no-such-run")] {
        let key = stage(&app, &sid, event, run).await;
        crate::session_messaging::deliver_notices(&app)
            .await
            .unwrap();
        assert!(app.store.get(&key).await.unwrap().is_none(), "{event}");
        let entries = app.store.followup_queue(&sid).await.unwrap()["entries"].clone();
        let last = entries.as_array().unwrap().last().unwrap().clone();
        assert_eq!(last["status"], "delivered", "{event}");
        assert!(last["consuming_run_id"].is_null(), "{event}");
    }
    let session = app.store.get(&session_key).await.unwrap().unwrap();
    assert_eq!(session["message_queue"], json!([]));
}

/// A message of someone taken out meanwhile is refused where it is admitted, a member of the agent
/// too; the text a run's status is judged against names its writer.
#[tokio::test]
async fn an_admission_checks_that_the_writer_is_still_in_the_chat() {
    let (_root, app) = fixture().await;
    let (sid, _, bob, _) = shared(&app, "admission").await;
    let mut view = app.clone();
    view.chat_actor = Some(bob.clone());
    let prepare = || async {
        let body = json!({"text":"hello","client_message_id":uuid()});
        crate::api::chat::prepare_message(&view, &sid, &body, None).await
    };
    let prepared = prepare()
        .await
        .unwrap_or_else(|error| panic!("{}", error.1));
    let mut docs = prepared.docs.iter();
    let (_, run) = docs.find(|(key, _)| key.starts_with("run:")).unwrap();
    let text = run["request_text"].as_str().unwrap();
    assert!(text.starts_with("[Message from ") && text.ends_with("who joined this chat]\nhello"));
    assert!(app.store.shared_leave(&sid, &bob, false).await.unwrap());
    assert_eq!(prepare().await.err().unwrap().0, StatusCode::FORBIDDEN);
}

/// The chat's builds are the owner's to stop, cancel and clear.
#[tokio::test]
async fn only_the_owner_changes_the_chats_builds() {
    let (_root, app) = fixture().await;
    let (sid, _, bob, _) = shared(&app, "builds").await;
    let (bob, owner) = (sign_in(&app, &bob).await, sign_in(&app, "admin").await);
    let url = format!("{sid}/build-tasks/clear");
    let (status, _) = call(&app, &bob, "POST", &url, json!({})).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, answer) = call(&app, &owner, "POST", &url, json!({})).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
}
