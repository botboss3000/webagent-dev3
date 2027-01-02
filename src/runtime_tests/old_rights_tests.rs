//! What was given before an agent got accounts of its own lets nobody in afterwards
//! (docs/account-databases.md, "Groups for clients"): chats, open pages, invitation links, the
//! website chat, outside agents and running work.
use super::own_accounts_tests::{give, joined, look, person, switch};
use super::*;
use crate::plus_tier_moved_tests::{call, sign_in_as};
use webagent_access_host_storage::{
    AccessPolicyStore, AccessRepositoryStore, AccountsInit, CapabilityStore,
};
use webagent_accounts_host::AccountsStore;
use webagent_chat::shared::NewLink;
use webagent_chat_host_storage::SharedChatStore;
use webagent_outside_agents::{Basis, Way};
use webagent_outside_agents_host_storage::standing::{rights, Rights};

const AGENT: &str = "shop-agent";
const SITE: &str = "https://shop.example.test";

/// An agent of the administrator that shares chats and takes visitors, and the owner's sign-in.
async fn shop() -> (TempDir, App, String) {
    let (root, app) = fixture().await;
    app.store.set_registration_policy("open").unwrap();
    switch(&app, true);
    admin_agent(&app, AGENT).await;
    set_member_access(
        &app,
        AGENT,
        json!({"visitor_access":true,"share_link":true}),
    )
    .await;
    share_chats_of(&app, AGENT, true).await;
    let owner = sign_in_as(&app, "admin").await;
    (root, app, owner)
}
async fn chat(app: &App, owner: &str, sid: &str) {
    let value = json!({"id":sid,"agent_id":AGENT,"title":"Chat","status":"active",
        "metadata_revision":1,"created_at":1});
    let store = app.store.for_user(owner).await.unwrap();
    store.put(&format!("session:{sid}"), &value).await.unwrap();
    app.store
        .register_shared_session(owner, sid, AGENT)
        .await
        .unwrap();
}
async fn change(app: &App, owner: &str) {
    let (status, body) = give(app, AGENT, owner, "own").await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

#[tokio::test]
async fn own_and_shared_chats_invitation_links_and_an_open_page_end() {
    let (_root, app, owner) = shop().await;
    let (paul, pia) = (person(&app, "paul").await, person(&app, "pia").await);
    joined(&app, AGENT, &paul, "app_login").await;
    chat(&app, &paul, "pauls-own").await;
    chat(&app, "admin", "shared").await;
    let link = |name: &'static str| {
        let app = app.clone();
        async move {
            let link = NewLink::one_person(name, 3600);
            let made = app
                .store
                .shared_invite_issue("shared", "admin", &link)
                .await;
            made.unwrap()["token"].as_str().unwrap().to_owned()
        }
    };
    let (first, later) = (link("first").await, link("later").await);
    let redeem = |token: String, cookie: String| {
        let app = app.clone();
        async move {
            let body = json!({"token":token,"client_request_id":"redeem"});
            call(
                &app,
                "POST",
                "/api/v3/chat-invitations/redeem",
                &cookie,
                body,
            )
            .await
            .0
        }
    };
    let (paul_in, pia_in) = (sign_in_as(&app, &paul).await, sign_in_as(&app, &pia).await);
    assert_eq!(redeem(first, paul_in.clone()).await, StatusCode::OK);
    let reads = |sid: &'static str| {
        let (app, cookie) = (app.clone(), paul_in.clone());
        async move {
            let path = format!("/api/v3/sessions/{sid}/sharing");
            call(&app, "GET", &path, &cookie, Value::Null)
                .await
                .0
                .is_success()
        }
    };
    assert!(reads("pauls-own").await && reads("shared").await);

    // Two pages are open and streaming.
    let mut pages = Vec::new();
    for sid in ["pauls-own", "shared"] {
        let request = Request::builder()
            .uri(format!("/api/v3/sessions/{sid}/events"))
            .header("cookie", format!("v3_session={paul_in}"))
            .body(Body::empty())
            .unwrap();
        let response = router(app.clone()).oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{sid}");
        let mut page = response.into_body().into_data_stream();
        let first = tokio::time::timeout(Duration::from_secs(30), page.next()).await;
        assert!(first.unwrap().is_some(), "{sid} is live");
        pages.push(page);
    }

    change(&app, &owner).await;
    for mut page in pages {
        let ends = async { while page.next().await.is_some() {} };
        tokio::time::timeout(Duration::from_secs(30), ends)
            .await
            .expect("an open page ends");
    }
    assert!(!reads("pauls-own").await && !reads("shared").await);
    assert!(!redeem(later, pia_in).await.is_success());
    // The sign-in itself is the app's and goes on.
    let (status, me) = call(&app, "GET", "/api/v3/auth/me", &paul_in, Value::Null).await;
    assert_eq!((status, &me["user"]), (StatusCode::OK, &json!("paul")));
}

#[tokio::test]
async fn the_website_chat_starts_anew() {
    let (_root, app, owner) = shop().await;
    let view = app.store.for_agent(AGENT).await.unwrap();
    let widget = json!({"revision":1,"config":{"enabled":true,"allowed_origins":[SITE]}});
    view.put(&format!("agent:{AGENT}:embed"), &widget)
        .await
        .unwrap();
    let visit = |path: &'static str, body: Value| {
        let app = app.clone();
        async move {
            let request = Request::builder()
                .method("POST")
                .uri(format!("/api/v3/embed/{AGENT}/{path}"))
                .header("content-type", "application/json")
                .header("host", "dev.test")
                .header("origin", "https://dev.test")
                .body(Body::from(body.to_string()))
                .unwrap();
            let response = router(app).oneshot(request).await.unwrap();
            let status = response.status();
            let bytes = axum::body::to_bytes(response.into_body(), 1 << 20).await;
            let body: Value = serde_json::from_slice(&bytes.unwrap()).unwrap_or(Value::Null);
            (status, body)
        }
    };
    let (status, guest) = visit("guest", json!({"origin":SITE})).await;
    assert_eq!(status, StatusCode::OK, "{guest}");
    let chats = |token: Value| {
        let app = app.clone();
        async move {
            let request = Request::builder()
                .uri("/api/v3/sessions")
                .header(
                    "authorization",
                    format!("Bearer {}", token.as_str().unwrap()),
                )
                .body(Body::empty())
                .unwrap();
            router(app).oneshot(request).await.unwrap().status()
        }
    };
    assert_eq!(chats(guest["token"].clone()).await, StatusCode::OK);
    change(&app, &owner).await;
    assert_eq!(
        chats(guest["token"].clone()).await,
        StatusCode::UNAUTHORIZED
    );
    let back = json!({"origin":SITE,"resume_token":guest["resume_token"]});
    let (status, body) = visit("resume", back).await;
    assert!(matches!(status.as_u16(), 401 | 403), "{status} {body}");
    let (status, anew) = visit("guest", json!({"origin":SITE})).await;
    assert_eq!(status, StatusCode::OK, "{anew}");
    assert_ne!(anew["user"]["user_id"], guest["user"]["user_id"]);
    // That guest is somebody of the group: the agent cannot go back any more.
    assert_eq!(look(&app, AGENT, &owner).await["can_change"], false);
    let (status, body) = give(&app, AGENT, &owner, "app_accounts").await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(chats(anew["token"].clone()).await, StatusCode::OK);
}

#[tokio::test]
async fn an_outside_agent_loses_the_agent_with_its_person() {
    let (_root, app, owner) = shop().await;
    let paul = person(&app, "paul").await;
    joined(&app, AGENT, &paul, "app_login").await;
    let mut policy = app.store.read_access_policy().unwrap();
    policy["outside_agents"] = json!({"enabled":true});
    app.store.write_access_policy(&policy).unwrap();
    let live = app.store.live_access(&paul, AGENT).await.unwrap();
    let levels = app.store.capability_levels(AGENT).await.unwrap();
    let mut level = levels.levels[&live.capability_level.id].clone();
    level.outside_access.mcp_agent = true;
    app.store
        .save_capability_level(AGENT, level, levels.revision)
        .await
        .unwrap();
    let account = app.store.account_by_id(&paul).await.unwrap().unwrap();
    let basis = Basis {
        generation: account["generation"].as_str().unwrap().into(),
        level: live.capability_level.id.clone(),
        administrator: false,
    };
    let now_open = || async {
        let found = rights(&app.store, &paul, AGENT, Way::McpAgent, &basis).await;
        matches!(found.unwrap(), Rights::Open)
    };
    assert!(now_open().await);
    change(&app, &owner).await;
    assert!(!now_open().await);
}

#[tokio::test]
async fn work_in_progress_is_stopped() {
    let (_root, app, owner) = shop().await;
    // The agent has no model, so its run is queued on the default agent and moved.
    let carrier = conversation(&app).await;
    let run = queued(&app, &carrier).await;
    running(&app, &run, "a-loop").await;
    chat(&app, "admin", "working").await;
    let mut moved = app.run(&run).await.unwrap();
    moved["agent_id"] = json!(AGENT);
    moved["session_id"] = json!("working");
    app.save(&mut moved).await.unwrap();
    change(&app, &owner).await;
    assert_eq!(app.run(&run).await.unwrap()["status"], "stopped");
}
