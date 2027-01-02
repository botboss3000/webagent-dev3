//! A conversation with more than one person in it (docs/shared-conversations.md): each keeps their
//! own mode, model and abilities, Auto is off, and turning sharing off closes it to those who joined.
use super::*;
use crate::store::shared_chat::{PersonChange, SharedSessionStoreExt};
use webagent_access::chat_people;
#[allow(unused_imports)]
use webagent_access_host_storage::{AccessPolicyStore, AccessRepositoryStore};
use webagent_chat_host_storage::SharedChatStore;

/// An active account with the Member level on the default agent when `member`, else none.
pub(super) async fn person(app: &App, name: &str, member: bool) -> String {
    let id = app
        .store
        .create_user_account(name, "fixture-only-password-hash")
        .await
        .unwrap()["user_id"]
        .as_str()
        .unwrap()
        .to_owned();
    app.store
        .update_account_access(&id, 1, access::AccountStatus::Active, "free")
        .await
        .unwrap();
    if member {
        app.store
            .assign_agent_membership(
                "admin",
                &id,
                "shared_default",
                access::Relationship::Member,
                false,
                0,
            )
            .await
            .unwrap();
    }
    id
}

/// `user` comes into the owner's chat, as an accepted invitation lets them in.
pub(super) async fn join(app: &App, sid: &str, user: &str) {
    app.store
        .register_shared_session("admin", sid, "shared_default")
        .await
        .unwrap();
    change(app, sid, user, PersonChange::JOINED_WHOLE).await;
    app.store.shared_join(sid, user).await.unwrap();
}

pub(super) async fn change(app: &App, sid: &str, user: &str, what: PersonChange) {
    app.store
        .publish_shared_change(sid, user, user, chat_people::PARTICIPANT, "Admin", what)
        .await
        .unwrap();
}

pub(super) async fn sign_in(app: &App, user: &str) -> String {
    let account = app.store.account_by_id(user).await.unwrap().unwrap();
    let token = crate::runtime_tests::new_cookie();
    app.store
        .put_account_doc(
            &format!("auth:{}", crate::digest(&json!(token))),
            &json!({"user_id":user,"csrf":"fixture","expires":crate::now()+3600,
                "generation":account["generation"]}),
        )
        .await
        .unwrap();
    format!("v3_session={token}")
}

/// One request of the person signed in with `cookie` to a page of the chat.
pub(super) async fn call(
    app: &App,
    cookie: &str,
    method: &str,
    url: &str,
    body: Value,
) -> (StatusCode, Value) {
    request(app, cookie, method, &format!("sessions/{url}"), body).await
}

/// One request of the person signed in with `cookie`.
pub(super) async fn request(
    app: &App,
    cookie: &str,
    method: &str,
    url: &str,
    body: Value,
) -> (StatusCode, Value) {
    let request = axum::http::Request::builder()
        .method(method)
        .uri(format!("/api/v3/{url}"))
        .header("cookie", cookie)
        .header("content-type", "application/json")
        .header("x-csrf-token", "fixture")
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = crate::router(app.clone()).oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 4 * 1024 * 1024)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

/// A copy of run `rid`, asked for by `requester` and waiting for an approval.
pub(super) async fn waiting_run(app: &App, rid: &str, requester: &str) -> String {
    let mut run = app.run(rid).await.unwrap();
    let id = uuid();
    run["id"] = json!(id);
    run["requester_user_id"] = json!(requester);
    run["status"] = json!("waiting_approval");
    run["pending"] = json!({"id":uuid(),"name":"get_time","arguments":{},"state":"waiting"});
    app.store.put(&format!("run:{id}"), &run).await.unwrap();
    id
}

/// One person's mode, model and abilities leave the owner's and the owner's waiting call alone,
/// the loop (which has no signed-in person) reads the same, and nobody is shown the others'.
#[tokio::test]
async fn each_person_keeps_their_own_mode_model_and_abilities() {
    let (_root, app) = fixture().await;
    selection_fixture(&app).await;
    let sid = conversation(&app).await;
    let rid = queued(&app, &sid).await;
    share_chats(&app, true).await;
    let bob = person(&app, "choices-bob", true).await;
    join(&app, &sid, &bob).await;
    let (owner_cookie, bob_cookie) = (sign_in(&app, "admin").await, sign_in(&app, &bob).await);
    let engine = app.engine();
    let set_mode = |cookie: String, mode: &'static str, revision: u64| {
        let (app, url) = (app.clone(), format!("{sid}/mode"));
        async move {
            let body = json!({"mode":mode,"expected_revision":revision,"confirm_write":true});
            call(&app, &cookie, "PUT", &url, body).await
        }
    };
    let (status, saved) = set_mode(owner_cookie.clone(), "ask", 0).await;
    assert_eq!(status, StatusCode::OK, "{saved}");

    let owners_run = waiting_run(&app, &rid, "admin").await;
    let bobs_run = waiting_run(&app, &rid, &bob).await;
    // Bob chose nothing yet; his first change starts his own count.
    assert_eq!(
        engine.session_mode_for(&sid, &bob).await.unwrap()["revision"],
        0
    );
    let (status, saved) = set_mode(bob_cookie.clone(), "plan", 0).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["revision"], 1);
    assert_eq!(app.run(&bobs_run).await.unwrap()["status"], "queued");
    assert_eq!(
        app.run(&owners_run).await.unwrap()["status"],
        "waiting_approval"
    );
    let bobs = engine.session_mode_for(&sid, &bob).await.unwrap();
    let owners = engine.session_mode(&sid).await.unwrap();
    assert_eq!(
        (&bobs["execution_mode"], &bobs["shared"]),
        (&json!("plan"), &json!(true))
    );
    assert_eq!(
        (&owners["execution_mode"], &owners["revision"]),
        (&json!("ask"), &json!(1))
    );

    // Auto is nobody's while they share the chat.
    assert_eq!(
        set_mode(bob_cookie.clone(), "auto", 1).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        set_mode(owner_cookie.clone(), "auto", 1).await.0,
        StatusCode::CONFLICT
    );

    let (status, saved) = call(
        &app,
        &bob_cookie,
        "PUT",
        &format!("{sid}/abilities/codebase_admin"),
        json!({"state":"suppressed","expected_revision":0}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let state = engine.session_ability_state(&sid).await.unwrap();
    assert_eq!(
        (&state["revision"], &state["suppressed"]),
        (&json!(0), &json!([]))
    );
    let state = engine.session_ability_state_for(&sid, &bob).await.unwrap();
    assert_eq!(state["suppressed"], json!(["codebase_admin"]));

    let (status, saved) = call(
        &app,
        &bob_cookie,
        "PUT",
        &format!("{sid}/model"),
        json!({"entry_id":"two","expected_revision":0,"client_request_id":"bobs-model"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let owners = engine.session_chat_controls(&sid).await.unwrap();
    assert_eq!(
        (&owners["entry_id"], &owners["revision"]),
        (&Value::Null, &json!(0))
    );
    let bobs = engine.session_chat_controls_for(&sid, &bob).await.unwrap();
    assert_eq!(
        (&bobs["entry_id"], &bobs["revision"]),
        (&json!("two"), &json!(1))
    );

    for cookie in [&owner_cookie, &bob_cookie] {
        for page in ["", "/mode", "/controls", "/abilities"] {
            let (status, shown) =
                call(&app, cookie, "GET", &format!("{sid}{page}"), Value::Null).await;
            assert_eq!(status, StatusCode::OK, "{page}");
            assert!(!shown.to_string().contains("\"people\""), "{page}: {shown}");
        }
        let (_, controls) =
            call(&app, cookie, "GET", &format!("{sid}/controls"), Value::Null).await;
        let modes = controls["execution_modes"].as_array().unwrap();
        assert!(modes.iter().all(|mode| mode["id"] != "auto"));
    }
}

/// Another person's request for the agent's default mode is checked against their own level; the
/// owner's is not, as before.
#[tokio::test]
async fn the_default_mode_is_checked_for_anyone_but_the_owner() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    share_chats(&app, true).await;
    let guest = person(&app, "choices-visitor", false).await;
    // The default agent takes signed-in people as members, so this one is made a visitor.
    app.store
        .set_agent_membership(&guest, "shared_default", access::Relationship::Caller, 0)
        .await
        .unwrap();
    join(&app, &sid, &guest).await;
    let cookie = sign_in(&app, &guest).await;
    let default = crate::api::chat_sessions::default_mode(&app, "shared_default")
        .await
        .unwrap()["id"]
        .clone();
    let (status, _) = call(
        &app,
        &cookie,
        "PUT",
        &format!("{sid}/mode"),
        json!({"mode":default,"expected_revision":0,"confirm_write":true}),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let record = app.store.get(&format!("session_mode:{sid}")).await.unwrap();
    assert!(record.is_none_or(|record| record["people"].is_null()));
}

/// The first message of another person keeps the mode they started in as their own, and counts
/// them as having written; the owner's part of the record stays as it was.
#[tokio::test]
async fn a_first_message_stores_the_senders_own_mode() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    share_chats(&app, true).await;
    let bob = person(&app, "choices-writer", true).await;
    join(&app, &sid, &bob).await;
    let before = app.engine().session_mode(&sid).await.unwrap();
    let cookie = sign_in(&app, &bob).await;
    let (status, sent) = call(
        &app,
        &cookie,
        "POST",
        &format!("{sid}/messages"),
        json!({"client_message_id":uuid(),"text":"hello from Bob"}),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{sent}");
    let record = app
        .store
        .get(&format!("session_mode:{sid}"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(record["people"][&bob]["revision"], 1);
    assert!(record["people"][&bob]["execution_mode"].is_string());
    assert_eq!(app.engine().session_mode(&sid).await.unwrap(), before);
    let session = app
        .store
        .get(&format!("session:{sid}"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(session["people"]["members"][&bob]["wrote"], true);
}

/// The owner's Auto works as Ask while someone else is in the chat, comes back when they leave
/// without writing, and stays off once they wrote. Choosing Ask meanwhile is a real change.
#[tokio::test]
async fn auto_is_off_while_the_chat_is_shared() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let bob = person(&app, "choices-auto", true).await;
    app.store
        .register_shared_session("admin", &sid, "shared_default")
        .await
        .unwrap();
    app.store
        .put(
            &format!("session_mode:{sid}"),
            &json!({"execution_mode":"auto","revision":1}),
        )
        .await
        .unwrap();
    let engine = app.engine();
    let alone = engine.session_mode(&sid).await.unwrap();
    assert_eq!(alone["execution_mode"], "auto");
    assert!(alone.get("shared").is_none());

    change(&app, &sid, &bob, PersonChange::JOINED_WHOLE).await;
    let shared = engine.session_mode(&sid).await.unwrap();
    assert_eq!(shared["execution_mode"], "ask");
    assert_eq!(shared["chosen_mode"], "auto");
    assert_eq!(shared["shared"], true);
    assert_eq!(shared["revision"], 1);

    change(&app, &sid, &bob, PersonChange::Left).await;
    assert_eq!(engine.session_mode(&sid).await.unwrap(), alone);

    let mut session = app
        .store
        .get(&format!("session:{sid}"))
        .await
        .unwrap()
        .unwrap();
    assert!(chat_people::set_wrote(&mut session, "admin", &bob));
    app.store
        .put(&format!("session:{sid}"), &session)
        .await
        .unwrap();
    assert_eq!(
        engine.session_mode(&sid).await.unwrap()["execution_mode"],
        "ask"
    );
    let _ = session_mode_set(
        State(app.clone()),
        Path(sid.clone()),
        Json(SessionModeBody {
            mode: "ask".into(),
            expected_revision: Some(1),
            confirm_write: true,
        }),
    )
    .await
    .unwrap();
    let mode = engine.session_mode(&sid).await.unwrap();
    assert!(mode.get("chosen_mode").is_none());
    assert_eq!(mode["revision"], 2);
}

/// Sharing off closes the chat to a joined person at the next check, their running work
/// included; on again lets them back in without a new invitation. Sharing alone does not make the
/// owner's chat a shared one.
#[tokio::test]
async fn sharing_off_closes_the_chat_to_who_joined_and_on_opens_it_again() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let bob = person(&app, "choices-closed", true).await;
    let engine = app.engine();
    share_chats(&app, true).await;
    assert!(!crate::shared_chat::uses_shared_queue(&app, &sid)
        .await
        .unwrap());
    join(&app, &sid, &bob).await;
    let cookie = sign_in(&app, &bob).await;
    for on in [true, false, true] {
        share_chats(&app, on).await;
        let access = engine
            .live_access_in(&bob, &sid, "shared_default", None)
            .await
            .unwrap();
        assert_eq!(access.admitted(), on);
        assert_eq!(
            access.refusal,
            (!on).then_some(access::authority::Refusal::AccessLost)
        );
        let (status, _) = call(&app, &cookie, "GET", &sid, Value::Null).await;
        assert_eq!(status == StatusCode::OK, on, "{status}");
        assert_eq!(
            crate::shared_chat::uses_shared_queue(&app, &sid)
                .await
                .unwrap(),
            on
        );
        // The owner is in either way.
        let owner = engine
            .live_access_in("admin", &sid, "shared_default", None)
            .await
            .unwrap();
        assert!(owner.admitted());
    }
}

/// Browser Control's Browser setting on the default agent, as its owner saves it.
async fn browser_setting(app: &App, browser: &str) {
    use crate::api::ability_admin::{read, settings_set};
    enable_ability(app, "browser_control").await;
    let admin = || axum::Extension(json!({"_user_id":"admin"}));
    let Json(current) = read(State(app.clone()), admin(), Path("shared_default".into()))
        .await
        .unwrap();
    let mut settings = current["settings"]["browser_control"].clone();
    settings["browser"] = json!(browser);
    settings_set(
        State(app.clone()),
        admin(),
        Path(("shared_default".into(), "browser_control".into())),
        Json(
            serde_json::from_value(
                json!({"expected_revision":current["revision"],"settings":settings}),
            )
            .unwrap(),
        ),
    )
    .await
    .unwrap();
}

/// The chat's Browser switch is a control like Mode: a member holds it, the owner can limit it
/// to operators (403, and the controls carry no browser), a visitor never holds it, and a person
/// who sees only a part of the chat gets neither the browser nor the agent's reason.
#[tokio::test]
async fn the_browser_switch_follows_the_browser_control() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    share_chats(&app, true).await;
    browser_setting(&app, "both").await;
    let pick = json!({"browser":"own"});
    let browser = |cookie: String| {
        let (app, sid) = (app.clone(), sid.clone());
        async move {
            let (_, controls) = call(
                &app,
                &cookie,
                "GET",
                &format!("{sid}/controls"),
                Value::Null,
            )
            .await;
            controls["browser"].clone()
        }
    };

    let member = person(&app, "browser-member", true).await;
    join(&app, &sid, &member).await;
    let member_cookie = sign_in(&app, &member).await;
    assert_eq!(browser(member_cookie.clone()).await["browser"], "unknown");
    let (status, _) = call(
        &app,
        &member_cookie,
        "PUT",
        &format!("{sid}/browser"),
        pick.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let body = json!({"patch": {"who": {"chat.browser": "operator"}}, "expected_revision": 0});
    crate::chat_config::patch(
        axum::Extension(app.clone()),
        Path(("shared_default".into(), "controls".into())),
        Json(serde_json::from_value(body).unwrap()),
    )
    .await
    .map_err(|error| error.1)
    .unwrap();
    assert_eq!(browser(member_cookie.clone()).await, Value::Null);
    let (status, _) = call(
        &app,
        &member_cookie,
        "PUT",
        &format!("{sid}/browser"),
        pick.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "limited to operators");

    let visitor = person(&app, "browser-visitor", false).await;
    app.store
        .set_agent_membership(&visitor, "shared_default", access::Relationship::Caller, 0)
        .await
        .unwrap();
    join(&app, &sid, &visitor).await;
    let visitor_cookie = sign_in(&app, &visitor).await;
    assert_eq!(browser(visitor_cookie.clone()).await, Value::Null);
    let (status, _) = call(
        &app,
        &visitor_cookie,
        "PUT",
        &format!("{sid}/browser"),
        pick.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "a visitor");

    // The owner's level holds it again, so only seeing a part refuses the next person.
    let body = json!({"patch": {"who": {"chat.browser": "member"}}, "expected_revision": 1});
    crate::chat_config::patch(
        axum::Extension(app.clone()),
        Path(("shared_default".into(), "controls".into())),
        Json(serde_json::from_value(body).unwrap()),
    )
    .await
    .map_err(|error| error.1)
    .unwrap();
    let late = person(&app, "browser-late", true).await;
    let what = PersonChange::Joined {
        whole_history: false,
        guest: false,
    };
    change(&app, &sid, &late, what).await;
    app.store.shared_join(&sid, &late).await.unwrap();
    let late_cookie = sign_in(&app, &late).await;
    assert_eq!(browser(late_cookie.clone()).await, Value::Null);
    let (status, _) = call(&app, &late_cookie, "PUT", &format!("{sid}/browser"), pick).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "a part of the chat");
}

/// "Browser page, then server": the chat says when its run went on in the server browser, a person
/// brings only that run back, and nobody picks another browser. Under Both the old move counts no more.
#[tokio::test]
async fn a_person_brings_a_moved_run_back() {
    use access::browser_choice as choice;
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    share_chats(&app, true).await;
    browser_setting(&app, choice::PAGE_SERVER).await;
    let member = person(&app, "browser-member", true).await;
    join(&app, &sid, &member).await;
    let cookie = sign_in(&app, &member).await;
    let (url, controls) = (format!("{sid}/browser"), format!("{sid}/controls"));
    let place = format!("{}{sid}", choice::CHAT_RECORD);
    let run = queued(&app, &sid).await;
    for other in ["server", "own", "agent"] {
        let (status, _) = call(&app, &cookie, "PUT", &url, json!({"browser":other})).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{other}");
    }
    let page = json!({"browser":"page"});
    let (status, _) = call(&app, &cookie, "PUT", &url, page.clone()).await;
    assert_eq!(status, StatusCode::OK);
    assert!(app.store.get(&place).await.unwrap().is_none(), "none moved");

    let went = choice::away_record(&run, 1);
    app.store.put(&place, &went).await.unwrap();
    let (_, shown) = call(&app, &cookie, "GET", &controls, Value::Null).await;
    assert_eq!(shown["browser"]["chosen_by"], "away");
    let (status, _) = call(&app, &cookie, "PUT", &url, page).await;
    assert_eq!(status, StatusCode::OK);
    let back = app.store.get(&place).await.unwrap().unwrap();
    assert!(choice::came_back(&back, &run));
    let (_, shown) = call(&app, &cookie, "GET", &controls, Value::Null).await;
    assert_ne!(shown["browser"]["chosen_by"], "away");

    // "My browser, then server" brings it back to the person's own browser instead.
    browser_setting(&app, choice::OWN_SERVER).await;
    app.store.delete(&place).await.unwrap();
    let (_, shown) = call(&app, &cookie, "GET", &controls, Value::Null).await;
    assert_eq!(shown["browser"], Value::Null, "nothing moved");
    assert_eq!(shown["browser_home"], "own");
    app.store.put(&place, &went).await.unwrap();
    let (_, shown) = call(&app, &cookie, "GET", &controls, Value::Null).await;
    assert_eq!(shown["browser"]["chosen_by"], "away");
    for other in ["server", "page", "agent"] {
        let (status, _) = call(&app, &cookie, "PUT", &url, json!({"browser":other})).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{other}");
    }
    let (status, _) = call(&app, &cookie, "PUT", &url, json!({"browser":"own"})).await;
    assert_eq!(status, StatusCode::OK);
    let back = app.store.get(&place).await.unwrap().unwrap();
    assert!(choice::came_back(&back, &run) && back["browser"] == "own");

    app.store.put(&place, &went).await.unwrap();
    browser_setting(&app, "both").await;
    let (_, shown) = call(&app, &cookie, "GET", &controls, Value::Null).await;
    assert_eq!(shown["browser"]["browser"], "unknown");
    assert!(shown["browser"]["chosen_by"].is_null());
    assert!(shown["browser_home"].is_null());
}
