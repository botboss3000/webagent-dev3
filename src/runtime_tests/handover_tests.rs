//! The page behind an outside agent's link, over HTTP: one visitor, one chat, its few routes.
use super::*;
use crate::api::credential_routes::{page_may, tests::registered};
use crate::store::StoreRootExt;
use axum::http::Method;
use sha2::Digest as _;
use webagent_access_host_storage::{
    AccessPolicyStore, AccessRepositoryStore, AccountsInit, CapabilityStore,
};
use webagent_accounts_host::AccountsStore;
use webagent_outside_agents::{Approved, Basis, ClientFacts, EndReason, Way};
use webagent_outside_agents_host::{
    end, exchange, issue_code, link_for, schema, Exchange, Handed, Renew,
};
use webagent_person_requests::requests::{open_in, settle_in, NewRequest, State as Answered};

const AGENT: &str = "shared_default";
const VERIFIER: &str = "a-secret-only-the-outside-app-knows-0123456789";

/// A visitor's connection with two chats; a credential request waits in the first.
struct Desk {
    _root: TempDir,
    app: App,
    /// Built once: a router takes about 30 ms and one test makes hundreds of calls.
    routes: axum::Router,
    /// The app as the visitor's own requests see it.
    visitor: App,
    own: String,
    other: String,
}

impl Desk {
    async fn new() -> Self {
        let (root, app) = fixture().await;
        app.store.set_registration_policy("open").unwrap();
        let mut policy = app.store.read_access_policy().unwrap();
        policy["outside_agents"] = json!({"enabled":true});
        app.store.write_access_policy(&policy).unwrap();
        schema(&app.store.app_pool).await.unwrap();
        let account = app.store.create_guest_account().await.unwrap();
        let guest = account["user_id"].as_str().unwrap().to_owned();
        app.store
            .set_agent_membership(&guest, AGENT, crate::access::Relationship::Caller, 0)
            .await
            .unwrap();
        let live = app.store.live_access(&guest, AGENT).await.unwrap();
        let levels = app.store.capability_levels(AGENT).await.unwrap();
        let mut level = levels.levels[&live.capability_level.id].clone();
        level.outside_access.mcp_agent = true;
        app.store
            .save_capability_level(AGENT, level, levels.revision)
            .await
            .unwrap();
        let mut visitor = app.clone();
        visitor.store = app.store.for_user(&guest).await.unwrap();
        let own = conversation(&visitor).await;
        let other = conversation(&visitor).await;
        Self {
            _root: root,
            routes: router(app.clone()),
            app,
            visitor,
            own,
            other,
        }
    }

    /// The token of a link to the request that waits in the visitor's first chat.
    async fn link(&self) -> String {
        let account = self
            .app
            .store
            .account_by_id(self.visitor.store.current_user_id())
            .await
            .unwrap()
            .unwrap();
        let guest = account["user_id"].as_str().unwrap();
        let live = self.app.store.live_access(guest, AGENT).await.unwrap();
        let text = |value: &str| value.to_owned();
        let approved = Approved {
            user_id: text(guest),
            agent_id: text(AGENT),
            way: Way::McpAgent,
            client: ClientFacts {
                client_id: text("client"),
                name: text("Client"),
                host: text("client.example"),
                return_host: text("client.example"),
                checked: true,
            },
            basis: Basis {
                generation: text(account["generation"].as_str().unwrap()),
                level: live.capability_level.id,
                administrator: false,
            },
            redirect_uri: text("https://client.example/back"),
            code_challenge: base64::Engine::encode(
                &base64::engine::general_purpose::URL_SAFE_NO_PAD,
                sha2::Sha256::digest(VERIFIER.as_bytes()),
            ),
            resource: text("https://app.example/mcp"),
            visitor_proof: None,
        };
        let at = i64::try_from(now()).unwrap();
        let store = &self.app.store;
        let code = issue_code(store, &approved, at).await.unwrap();
        let sent = Exchange {
            code: &code,
            client_id: "client",
            redirect_uri: "https://client.example/back",
            verifier: VERIFIER,
            resource: "https://app.example/mcp",
        };
        assert!(exchange(store, &sent, at).await.unwrap().is_ok());
        let connection: String = sqlx::query_scalar("SELECT id FROM outside_connections")
            .fetch_one(&store.app_pool)
            .await
            .unwrap();
        let outside = json!({"connection_id":connection,"way":"mcp_agent"});
        let request = NewRequest {
            id: "request",
            session_id: &self.own,
            run_id: "run",
            call_id: "call",
            kind: "credential",
            outside: &outside,
            expires_at: None,
            tool: "request_credential",
            need: "Enter the credential KEY",
        };
        let owner = &self.visitor.store;
        let mut tx = owner.pool.begin().await.unwrap();
        open_in(&mut tx, owner, &request).await.unwrap();
        tx.commit().await.unwrap();
        match link_for(store, guest, "request", Renew::Lost, at)
            .await
            .unwrap()
        {
            Handed::Link { token, .. } => token,
            other => panic!("no link: {other:?}"),
        }
    }

    async fn handover(&self, step: &str, token: &str, origin: Option<&str>) -> (StatusCode, Value) {
        let mut request = Request::builder()
            .method("POST")
            .uri(format!("/api/v3/handover/{step}"))
            .header("host", "dev.test")
            .header("content-type", "application/json");
        if let Some(origin) = origin {
            request = request.header("origin", origin);
        }
        let body = Body::from(json!({"token":token}).to_string());
        self.answer(request.body(body).unwrap()).await
    }

    async fn call(
        &self,
        credential: &str,
        method: &str,
        path: &str,
        body: &Value,
    ) -> (StatusCode, Value) {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header("authorization", format!("Bearer {credential}"))
            .header("content-type", "application/json")
            .body(if body.is_null() {
                Body::empty()
            } else {
                Body::from(body.to_string())
            })
            .unwrap();
        self.answer(request).await
    }

    async fn answer(&self, request: Request) -> (StatusCode, Value) {
        let response = self.routes.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let body = axum::body::to_bytes(response.into_body(), 1024 * 1024)
            .await
            .unwrap();
        (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
    }

    /// What the page keeps after "Open".
    async fn opened(&self) -> Value {
        let link = self.link().await;
        let origin = Some("https://dev.test");
        let (status, body) = self.handover("visit", &link, origin).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["session_id"], self.own.as_str());
        body
    }

    async fn page(&self) -> String {
        let opened = self.opened().await;
        opened["credential"].as_str().unwrap().to_owned()
    }

    async fn waiting(&self, credential: &str) -> (StatusCode, Value) {
        let path = "/api/v3/handover/waiting";
        self.call(credential, "GET", path, &Value::Null).await
    }
}

#[tokio::test]
async fn a_link_opens_from_the_apps_own_page_once() {
    let desk = Desk::new().await;
    let link = desk.link().await;
    for origin in [None, Some("https://other.example")] {
        for step in ["inspect", "visit", "open"] {
            let (status, _) = desk.handover(step, &link, origin).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{step} {origin:?}");
        }
    }
    let origin = Some("https://dev.test");
    let (status, said) = desk.handover("inspect", &link, origin).await;
    assert_eq!(status, StatusCode::OK, "{said}");
    assert_eq!(said["need"], "Enter the credential KEY");
    assert!(said["agent"]["name"].is_string(), "{said}");
    let (status, _) = desk.handover("visit", &link, origin).await;
    assert_eq!(status, StatusCode::OK);
    let (status, said) = desk.handover("visit", &link, origin).await;
    assert_eq!(
        (status, &said["code"]),
        (StatusCode::GONE, &json!("link_used"))
    );
    let (status, said) = desk.handover("inspect", "nonsense", origin).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(said["code"], "link_unknown");
    // Ten tries a minute, whoever makes them.
    let mut last = StatusCode::OK;
    for _ in 0..10 {
        last = desk.handover("inspect", &link, origin).await.0;
    }
    assert_eq!(last, StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn a_page_reads_its_own_chat_and_no_other() {
    let desk = Desk::new().await;
    let credential = desk.page().await;
    let nothing = Value::Null;
    let (own, other) = (desk.own.as_str(), desk.other.as_str());
    let path = |sid: &str| format!("/api/v3/sessions/{sid}");
    let (status, chat) = desk.call(&credential, "GET", &path(own), &nothing).await;
    assert_eq!(status, StatusCode::OK, "{chat}");
    let (status, _) = desk.call(&credential, "GET", &path(other), &nothing).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // A run and an approval of the other chat, and one of nobody.
    let mut run = json!({"id":"theirs","session_id":other,"status":"waiting_approval",
        "agent_id":AGENT,"requester_user_id":desk.visitor.store.current_user_id(),
        "input":[],"pending":{"id":"approval","call_id":"c","name":"file_write"}});
    desk.visitor.save(&mut run).await.unwrap();
    for path in [
        "/api/v3/runs/theirs/cancel",
        "/api/v3/runs/nobody/cancel",
        "/api/v3/approvals/approval/decision",
        &format!("/api/v3/core/vault/{other}/KEY"),
        &format!("/api/v3/sessions/{other}/stop"),
        &format!("/api/v3/sessions/{other}/messages"),
    ] {
        let sent = json!({"client_request_id":"r","decision":"approve"});
        let (status, said) = desk.call(&credential, "POST", path, &sent).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}: {said}");
    }
    // The Git routes name the chat in the body, or none at all.
    let request = "a".repeat(64);
    let sent = json!({"session":other,"request_id":request});
    let dismiss = "/api/v3/git-hosts/grants/dismiss";
    let (status, _) = desk.call(&credential, "POST", dismiss, &sent).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let grant = format!("/api/v3/git-hosts/grants/{}", uuid());
    for sent in [Value::Null, sent] {
        let (status, _) = desk.call(&credential, "DELETE", &grant, &sent).await;
        assert!(status.is_client_error(), "{status}");
    }
}

#[tokio::test]
async fn a_page_is_refused_every_other_route() {
    let desk = Desk::new().await;
    let credential = desk.page().await;
    let mut refused = 0;
    for (pattern, (methods, signed)) in registered() {
        for method in methods.iter().filter(|_| signed) {
            let verb = Method::from_bytes(method.as_bytes()).unwrap();
            if page_may(&verb, Some(&pattern)) {
                continue;
            }
            let path: Vec<&str> = pattern
                .split('/')
                .map(|part| if part.starts_with('{') { "x" } else { part })
                .collect();
            let (status, said) = desk
                .call(&credential, method, &path.join("/"), &json!({}))
                .await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{method} {pattern}: {said}");
            assert_eq!(said["error"], "Not available on this page", "{pattern}");
            refused += 1;
        }
    }
    assert!(refused > 300, "only {refused} routes were tried");
}

#[tokio::test]
async fn a_visitors_approval_is_never_remembered() {
    let desk = Desk::new().await;
    let credential = desk.page().await;
    let mut run = json!({"id":"own","session_id":desk.own,"status":"waiting_approval",
        "agent_id":AGENT,"requester_user_id":desk.visitor.store.current_user_id(),
        "input":[],"pending":{"id":"approval","call_id":"c","name":"file_write",
        "remember":{"agent_wide":false}}});
    desk.visitor.save(&mut run).await.unwrap();
    // The light page sees it without a message of the chat, and nothing of another chat.
    let nothing = Value::Null;
    let panels = |sid: &str| format!("/api/v3/sessions/{sid}?view=panels");
    let (status, waits) = desk
        .call(&credential, "GET", &panels(&desk.own), &nothing)
        .await;
    assert_eq!(status, StatusCode::OK, "{waits}");
    assert_eq!(waits["runs"][0]["pending"]["name"], "file_write");
    assert!(waits["messages"].is_null());
    // No outside agent opened this chat; outside_waiting_tests.rs reads one that it did.
    assert!(waits["outside"].is_null());
    // The app's picture, for the page's own chat only.
    let icon = |sid: &str| format!("/api/v3/outside-agents/chats/{sid}/icon");
    let (status, own) = desk
        .call(&credential, "GET", &icon(&desk.own), &nothing)
        .await;
    assert_eq!((status, own), (StatusCode::OK, json!({"icon":null})));
    let (status, _) = desk
        .call(&credential, "GET", &icon(&desk.other), &nothing)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = desk
        .call(&credential, "GET", &panels(&desk.other), &nothing)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let sent = json!({"client_request_id":"r","decision":"approve",
        "remember":{"scope":"chat","hours":1}});
    let path = "/api/v3/approvals/approval/decision";
    let (status, said) = desk.call(&credential, "POST", path, &sent).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{said}");
    assert_eq!(said["error"], "This approval cannot be remembered");
}

#[tokio::test]
async fn the_page_is_never_stored_and_sends_no_address_on() {
    let desk = Desk::new().await;
    // A test has no released page files; the headers stand on every answer.
    let request = Request::builder()
        .uri("/handover")
        .body(Body::empty())
        .unwrap();
    let response = desk.routes.clone().oneshot(request).await.unwrap();
    let headers = response.headers();
    assert_eq!(headers["cache-control"], "no-store");
    assert_eq!(headers["referrer-policy"], "no-referrer");
}

#[tokio::test]
async fn an_opened_page_gets_the_chats_look_with_only_its_own_controls() {
    let desk = Desk::new().await;
    let opened = desk.opened().await;
    assert_eq!(opened["user_id"], desk.visitor.store.current_user_id());
    assert_eq!(opened["agent_id"], AGENT);
    assert!(opened["agent"]["name"].is_string(), "{}", opened["agent"]);
    for layout in ["mobile", "desktop"] {
        let files = &opened["web_chat"][layout];
        assert!(files["chat-footer.json"].is_object(), "{layout}");
        let held = files["chat-shell.json"]["held"].as_array().unwrap();
        assert!(held.contains(&json!("chat.send")), "{layout}: {held:?}");
        for refused in ["chat.mode", "chat.models", "mine.undo", "chat.main-notes"] {
            assert!(!held.contains(&json!(refused)), "{layout}: {refused}");
        }
    }
}

#[tokio::test]
async fn the_page_says_what_waits_until_it_is_answered_or_over() {
    let desk = Desk::new().await;
    for stranger in ["", "wahp_nonsense"] {
        let (status, _) = desk.waiting(stranger).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{stranger:?}");
    }
    let credential = desk.page().await;
    let (status, said) = desk.waiting(&credential).await;
    assert_eq!(status, StatusCode::OK, "{said}");
    let asked = json!({"kind":"credential","need":"Enter the credential KEY"});
    assert_eq!(said["waiting"], asked);
    let owner = &desk.visitor.store;
    let mut tx = owner.pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
    assert!(
        settle_in(&mut tx, owner, "request", Answered::Completed, &json!({}))
            .await
            .unwrap()
    );
    tx.commit().await.unwrap();
    let (status, said) = desk.waiting(&credential).await;
    assert_eq!((status, &said["waiting"]), (StatusCode::OK, &Value::Null));
    let connection: String = sqlx::query_scalar("SELECT id FROM outside_connections")
        .fetch_one(&desk.app.store.app_pool)
        .await
        .unwrap();
    let at = i64::try_from(now()).unwrap();
    assert!(end(&desk.app.store, &connection, EndReason::Person, at)
        .await
        .unwrap());
    let (status, _) = desk.waiting(&credential).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}
