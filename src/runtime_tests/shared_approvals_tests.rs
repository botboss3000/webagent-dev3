//! Who decides a waiting call in a shared chat, what each reader sees of it, and that nothing is
//! remembered from it (docs/shared-conversations.md, "Approvals").
use super::shared_choices_tests::{join, person, request, sign_in, waiting_run};
use super::*;
use webagent_access_host_storage::{AccessPolicyStore, AccessRepositoryStore};

async fn decide(app: &App, cookie: &str, approval: &str, mut body: Value) -> StatusCode {
    body["client_request_id"] = json!(uuid());
    let url = format!("approvals/{approval}/decision");
    let (status, _) = request(app, cookie, "POST", &url, body).await;
    status
}

async fn approval_of(app: &App, run: &str) -> String {
    let run = app.run(run).await.unwrap();
    run["pending"]["id"].as_str().unwrap().to_owned()
}

/// Bob's waiting call is the owner's to decide: not Bob's, not another person's in the chat, not
/// an outsider's. The run stays Bob's, and an approval of it is never remembered.
#[tokio::test]
async fn the_owner_decides_for_everyone_and_nothing_is_remembered() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let rid = queued(&app, &sid).await;
    share_chats(&app, true).await;
    let bob = person(&app, "approvals-bob", true).await;
    let eve = person(&app, "approvals-eve", true).await;
    let outsider = person(&app, "approvals-outsider", true).await;
    join(&app, &sid, &bob).await;
    join(&app, &sid, &eve).await;
    let owner_cookie = sign_in(&app, "admin").await;
    let bobs = waiting_run(&app, &rid, &bob).await;
    let owners = waiting_run(&app, &rid, "admin").await;
    let approval = approval_of(&app, &bobs).await;
    for (who, expected) in [
        (&bob, StatusCode::FORBIDDEN),
        (&eve, StatusCode::FORBIDDEN),
        (&outsider, StatusCode::NOT_FOUND),
    ] {
        let cookie = sign_in(&app, who).await;
        let status = decide(&app, &cookie, &approval, json!({"decision":"approve"})).await;
        assert_eq!(status, expected);
    }
    let remember = json!({"decision":"approve","remember":{"match":"values","reach":"chat"}});
    for run in [&bobs, &owners] {
        let approval = approval_of(&app, run).await;
        let status = decide(&app, &owner_cookie, &approval, remember.clone()).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(app.run(run).await.unwrap()["status"], "waiting_approval");
    }
    let status = decide(
        &app,
        &owner_cookie,
        &approval,
        json!({"decision":"approve"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let run = app.run(&bobs).await.unwrap();
    assert_eq!(run["status"], "queued");
    assert_eq!(run["pending"]["decision"], "approve");
    assert_eq!(run["requester_user_id"], json!(bob));
    assert!(app
        .store
        .get(&access::saved_approvals::key("shared_default"))
        .await
        .unwrap()
        .is_none());
}

/// The call runs with the rights of the person who asked: once they lost theirs, the owner's yes
/// starts nothing.
#[tokio::test]
async fn an_approval_is_refused_once_the_person_who_asked_lost_access() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let rid = queued(&app, &sid).await;
    share_chats(&app, true).await;
    let bob = person(&app, "approvals-lost", true).await;
    join(&app, &sid, &bob).await;
    let owner_cookie = sign_in(&app, "admin").await;
    let run = waiting_run(&app, &rid, &bob).await;
    let approval = approval_of(&app, &run).await;
    let account = app.store.account_by_id(&bob).await.unwrap().unwrap();
    app.store
        .update_account_access(
            &bob,
            account["access_revision"].as_u64().unwrap(),
            access::AccountStatus::Suspended,
            "free",
        )
        .await
        .unwrap();
    let status = decide(
        &app,
        &owner_cookie,
        &approval,
        json!({"decision":"approve"}),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_ne!(app.run(&run).await.unwrap()["status"], "queued");
}

/// The input of a waiting call is for the owner and the person who asked; one that would use a
/// person's saved credential shows its input to that person only.
#[tokio::test]
async fn a_waiting_call_shows_its_input_only_to_who_may_read_it() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let rid = queued(&app, &sid).await;
    share_chats(&app, true).await;
    let bob = person(&app, "approvals-reader", true).await;
    let eve = person(&app, "approvals-third", true).await;
    join(&app, &sid, &bob).await;
    join(&app, &sid, &eve).await;
    for credential in [false, true] {
        let waiting = waiting_run(&app, &rid, &bob).await;
        let mut run = app.run(&waiting).await.unwrap();
        run["pending"]["arguments"] = json!({"note":"private-input"});
        if credential {
            run["pending"]["authorization"] = json!({"owner_user_id":bob});
        }
        app.store
            .put(&format!("run:{waiting}"), &run)
            .await
            .unwrap();
        for (who, reads, decides) in [
            ("admin", !credential, true),
            (bob.as_str(), true, false),
            (eve.as_str(), false, false),
        ] {
            let cookie = sign_in(&app, who).await;
            let url = format!("sessions/{sid}");
            let (status, shown) = request(&app, &cookie, "GET", &url, Value::Null).await;
            assert_eq!(status, StatusCode::OK, "{who}");
            let row = shown["runs"]
                .as_array()
                .unwrap()
                .iter()
                .find(|row| row["id"] == waiting.as_str())
                .unwrap();
            assert_eq!(row["can_decide"], decides, "{who}");
            assert_eq!(row["pending"]["name"], "get_time", "{who}");
            assert_eq!(
                row.to_string().contains("private-input"),
                reads,
                "{who}, credential {credential}: {row}"
            );
            assert_eq!(
                row["pending"]["waiting_message"].is_null(),
                decides,
                "{who}"
            );
        }
        let mut done = app.run(&waiting).await.unwrap();
        done["status"] = json!("completed");
        app.store
            .put(&format!("run:{waiting}"), &done)
            .await
            .unwrap();
    }
}

/// An approval the owner saved while alone answers their next matching call, but none while
/// someone else is in the chat, and never a call of that person.
#[tokio::test]
async fn a_saved_approval_answers_nothing_in_a_shared_chat() {
    let (_root, app) = fixture().await;
    enable_ability(&app, "utilities").await;
    set_tool_permission(&app, "get_time", access::Permission::Ask).await;
    let sid = conversation(&app).await;
    let rid = queued(&app, &sid).await;
    let bob = person(&app, "approvals-saved", true).await;
    let engine = app.engine();
    let run = app.run(&rid).await.unwrap();
    let owner = app
        .store
        .live_access("admin", "shared_default")
        .await
        .unwrap();
    let offered = |run: Value, person: String| {
        let (engine, owner, sid) = (&engine, &owner, &sid);
        async move {
            let mode = engine.session_mode_for(sid, &person).await.unwrap();
            let (_, visibility, state) = engine.ability_controls(sid).await.unwrap();
            let mut pending =
                json!({"id":"next","call_id":"next","name":"get_time","arguments":{}});
            let answered = engine
                .saved_approval(owner, &run, &mut pending, &mode, &visibility, &state)
                .await
                .unwrap();
            (answered.is_some(), pending["remember"].clone())
        }
    };
    // The card alone names what a saved approval has to match.
    let (answered, card) = offered(run.clone(), "admin".into()).await;
    assert!(!answered);
    let entry = access::saved_approvals::NewEntry {
        id: "saved",
        choice: access::saved_approvals::Choice::parse(&json!({"match":"values","reach":"agent"}))
            .unwrap(),
        tool: "get_time",
        args: &json!({}),
        session_id: &sid,
        agent_id: "shared_default",
        owner: "admin",
        fingerprint: card["fingerprint"].as_str().unwrap(),
        browser: None,
        created_ms: 1,
        always_free: &[],
    }
    .to_value();
    app.store
        .put(
            &access::saved_approvals::key("shared_default"),
            &access::saved_approvals::add(&Value::Null, entry),
        )
        .await
        .unwrap();
    assert!(offered(run.clone(), "admin".into()).await.0);
    join(&app, &sid, &bob).await;
    let mut bobs = run.clone();
    bobs["requester_user_id"] = json!(bob);
    for (run, person) in [(run, "admin".to_owned()), (bobs, bob)] {
        let (answered, remember) = offered(run, person).await;
        assert!(!answered);
        assert!(remember.is_null(), "{remember}");
    }
}

/// Approve on a notification works only once the person switched it on; Deny always does.
#[tokio::test]
async fn a_notification_approves_only_by_the_persons_own_choice() {
    use webagent_notifications::choices::{self, Choices};
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let rid = queued(&app, &sid).await;
    let cookie = sign_in(&app, "admin").await;
    let phone = |decision: &str| json!({"decision": decision, "from": "phone"});
    let run = waiting_run(&app, &rid, "admin").await;
    let approval = approval_of(&app, &run).await;
    let status = decide(&app, &cookie, &approval, phone("approve")).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let on = json!({"types": {}, "agents": {}, "lock_approve": true});
    let on = Choices::parse(&on).unwrap();
    choices::write(&app.store.app_pool, "admin", &on, 0)
        .await
        .unwrap();
    let mut stored = app.run(&run).await.unwrap();
    stored["pending"]["guard"] = json!({"passed": false});
    let key = format!("run:{run}");
    app.store.put(&key, &stored).await.unwrap();
    let status = decide(&app, &cookie, &approval, phone("approve")).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "the app shows the doubt");
    assert_eq!(app.run(&run).await.unwrap()["status"], "waiting_approval");
    let status = decide(&app, &cookie, &approval, phone("deny")).await;
    assert_eq!(status, StatusCode::OK);
    let run = waiting_run(&app, &rid, "admin").await;
    let approval = approval_of(&app, &run).await;
    let status = decide(&app, &cookie, &approval, phone("approve")).await;
    assert_eq!(status, StatusCode::OK);
}
