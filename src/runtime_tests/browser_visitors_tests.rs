//! What the browser inside the app reaches for a visitor, asked through the app's own routes as a
//! changed browser could (docs/browser-visitors.md). No website is contacted: an address that may be
//! asked for ends in a name that does not exist, which is any answer but a refusal.
use super::shared_choices_tests::{call, request, sign_in};
use super::shared_people_tests::take_visitors;
use super::shared_staff_tests::{operator, reviewable_chat, set_operator, AGENT};
use super::*;
use crate::store::participation::ParticipationStoreExt;
use crate::store::shared_chat::{PersonChange, SharedSessionStoreExt};
use webagent_access::chat_people;
use webagent_access_host_storage::{AccessRepositoryStore, AccountsInit, CapabilityStore};
use webagent_browser::grants;
use webagent_chat_host_storage::SharedChatStore;

const SITES: &str = "shop.invalid, bad.invalid";

/// The default agent with the browser inside the app for everybody, visitors included.
async fn open_to_visitors(app: &App) {
    app.store.set_registration_policy("open").unwrap();
    take_visitors(app, true).await;
    grant_everywhere(app, "browser_control").await;
    save(
        app,
        json!({"browser":"page","allow_sites":SITES,"block_sites":"bad.invalid",
        "helper_sites":"cdn.invalid"}),
    )
    .await;
}

async fn save(app: &App, settings: Value) {
    let store = app.store.for_agent(AGENT).await.unwrap();
    let mut abilities = store.agent_abilities_for(AGENT).await.unwrap();
    let revision = abilities["revision"].as_u64().unwrap();
    abilities["settings"]["browser_control"] = settings;
    store
        .save_agent_abilities(&abilities, revision)
        .await
        .unwrap();
}

/// A new visitor of the agent and their sign-in.
async fn visitor(app: &App) -> (String, String) {
    let guest = app.store.create_guest_account().await.unwrap();
    let guest = guest["user_id"].as_str().unwrap().to_owned();
    app.store
        .set_agent_membership(&guest, AGENT, access::Relationship::Caller, 0)
        .await
        .unwrap();
    let cookie = sign_in(app, &guest).await;
    (guest, cookie)
}

/// Sends `about` through the relay: its status and what it says.
async fn hop(app: &App, cookie: &str, agent: &str, about: Value) -> (StatusCode, String) {
    let text = about.to_string();
    let mut packet = u32::try_from(text.len()).unwrap().to_be_bytes().to_vec();
    packet.extend_from_slice(text.as_bytes());
    let request = axum::http::Request::post("/api/v3/browser/page/hop")
        .header("cookie", cookie)
        .header("x-csrf-token", "fixture")
        .header("x-browser-agent", agent)
        .body(Body::from(packet))
        .unwrap();
    let response = crate::router(app.clone()).oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    let said = bytes
        .get(4..)
        .and_then(|said| serde_json::from_slice::<Value>(said).ok());
    let said = said.map_or(String::new(), |said| said["error"].to_string());
    (status, said.trim_matches('"').to_owned())
}

/// A JSON route of the relay.
async fn page(app: &App, cookie: &str, path: &str, body: Value) -> (StatusCode, Value) {
    let request = axum::http::Request::post(format!("/api/v3/browser/page/{path}"))
        .header("cookie", cookie)
        .header("x-csrf-token", "fixture")
        .header("x-browser-agent", AGENT)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = crate::router(app.clone()).oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    let said = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, said)
}

/// Whether the relay lets the visitor ask for `url`; with `mark` as the opening of a page.
async fn passes(app: &App, cookie: &str, url: &str, mark: bool, chats: &[&str]) -> bool {
    let headers = if mark {
        json!([["Upgrade-Insecure-Requests", "1"]])
    } else {
        json!([])
    };
    let about = json!({"method":"GET","url":url,"headers":headers,"chats":chats});
    let (status, said) = hop(app, cookie, AGENT, about).await;
    assert_eq!(status, StatusCode::OK, "{url}");
    !matches!(said.as_str(), "not_allowed" | "blocked")
}

#[tokio::test]
async fn a_visitors_every_request_is_held_to_the_owners_list() {
    let (_root, app) = fixture().await;
    open_to_visitors(&app).await;
    let (_, cookie) = visitor(&app).await;
    for (url, mark, open, why) in [
        ("https://shop.invalid/", true, true, "a listed page"),
        ("https://www.shop.invalid/a.js", false, true, "its file"),
        ("https://cdn.invalid/a.js", false, true, "a helper's file"),
        ("https://other.invalid/", true, false, "an unlisted page"),
        // Also what a redirect of a listed page leads to: each step comes here by itself.
        (
            "https://other.invalid/a.js",
            false,
            false,
            "an unlisted file",
        ),
        ("https://cdn.invalid/", true, false, "a helper as a page"),
        (
            "https://x.cdn.invalid/a.js",
            false,
            false,
            "not that helper",
        ),
        (
            "https://bad.invalid/",
            false,
            false,
            "blocked although listed",
        ),
        ("https://SHOP.invalid.:443/", true, true, "another spelling"),
        (
            "https://shop.invalid@other.invalid/",
            false,
            false,
            "a name in front",
        ),
        ("http://127.0.0.1/", false, false, "this computer"),
        (
            "http://2130706433/",
            false,
            false,
            "this computer as a number",
        ),
    ] {
        assert_eq!(passes(&app, &cookie, url, mark, &[]).await, open, "{why}");
    }
    // Other signs of a page visit, and the frame of a listed page.
    let as_page = |name: &str, value: &str, frame: bool| {
        let about = json!({"method":"GET","url":"https://cdn.invalid/","headers":[[name,value]],
            "frame":frame});
        hop(&app, &cookie, AGENT, about)
    };
    let accept = "text/html,application/xhtml+xml,*/*;q=0.8";
    assert_eq!(as_page("Accept", accept, false).await.1, "not_allowed");
    assert_eq!(
        as_page("sec-fetch-dest", "document", false).await.1,
        "not_allowed"
    );
    let mark = "upgrade-insecure-requests";
    assert_ne!(as_page(mark, "1", true).await.1, "not_allowed");
    let frame = json!({"method":"GET","url":"https://other.invalid/","frame":true,
        "headers":[[mark,"1"]]});
    assert_eq!(hop(&app, &cookie, AGENT, frame).await.1, "not_allowed");
    // Another agent, and no agent.
    for agent in ["agent-elsewhere", ""] {
        let about = json!({"method":"GET","url":"https://shop.invalid/"});
        let (status, _) = hop(&app, &cookie, agent, about).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{agent}");
    }
    // Somebody with an account still loads a page's files from anywhere.
    let admin = sign_in(&app, "admin").await;
    assert!(passes(&app, &admin, "https://other.invalid/a.js", false, &[]).await);
}

#[tokio::test]
async fn what_the_owner_takes_away_is_gone_at_the_next_request() {
    let (_root, app) = fixture().await;
    open_to_visitors(&app).await;
    let (guest, cookie) = visitor(&app).await;
    let listed = json!({"session":""});
    let (status, rules) = page(&app, &cookie, "rules", listed.clone()).await;
    assert_eq!(status, StatusCode::OK, "{rules}");
    assert_eq!(rules["visitor"], true);
    assert_eq!(rules["unrestricted"], false);
    assert!(!rules.to_string().contains("cdn.invalid"), "{rules}");

    // The site.
    save(&app, json!({"browser":"page","allow_sites":"new.invalid"})).await;
    assert!(!passes(&app, &cookie, "https://shop.invalid/", true, &[]).await);
    assert!(passes(&app, &cookie, "https://new.invalid/", true, &[]).await);
    let refused = |app: App, cookie: String, why: &'static str| async move {
        for path in ["rules", "work", "work/ack", "work/result", "socket"] {
            let body = json!({"session":"","page":"p","id":"i","url":"wss://shop.invalid/"});
            let (status, said) = page(&app, &cookie, path, body).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{why} {path} {said}");
        }
        let about = json!({"method":"GET","url":"https://shop.invalid/"});
        let (status, _) = hop(&app, &cookie, AGENT, about).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{why}");
    };
    // No list, whatever else is on; and another browser than the one inside the app.
    for (settings, why) in [
        (json!({"browser":"page"}), "no list"),
        (
            json!({"browser":"page","unrestricted":true,"helper_sites":"shop.invalid"}),
            "unrestricted",
        ),
        (
            json!({"browser":"page","allow_sites":"127.0.0.1"}),
            "nothing usable",
        ),
        (
            json!({"browser":"server","allow_sites":SITES}),
            "server browser",
        ),
        (json!({"browser":"both","allow_sites":SITES}), "both"),
        (json!({"allow_sites":SITES}), "never chosen"),
    ] {
        save(&app, settings).await;
        refused(app.clone(), cookie.clone(), why).await;
        let has = webagent_browser_relay::available(&app.store, &guest, AGENT).await;
        assert!(!has.unwrap(), "{why}");
    }
    // The ability, from the visitors' level.
    open_to_visitors(&app).await;
    assert!(passes(&app, &cookie, "https://shop.invalid/", true, &[]).await);
    let levels = app.store.capability_levels(AGENT).await.unwrap();
    let mut level = levels.levels["visitor"].clone();
    let off = access::capabilities::Exposure::Off;
    level.ability_exposure.insert("browser_control".into(), off);
    app.store
        .save_capability_level(AGENT, level, levels.revision)
        .await
        .unwrap();
    refused(app.clone(), cookie, "no ability").await;
}

#[tokio::test]
async fn a_live_connection_is_checked_when_asked_for_and_when_made() {
    let (_root, app) = fixture().await;
    open_to_visitors(&app).await;
    let (_, cookie) = visitor(&app).await;
    let ticket = |url: &str| {
        let body = json!({"url":url,"origin":"https://shop.invalid"});
        page(&app, &cookie, "socket", body)
    };
    for url in [
        "wss://other.invalid/",
        "wss://bad.invalid/",
        "ws://127.0.0.1/",
        "wss://shop.invalid@other.invalid/",
    ] {
        assert_eq!(
            ticket(url).await.0,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{url}"
        );
    }
    let connect = |ticket: Value| {
        let request = axum::http::Request::get(format!(
            "/api/v3/browser/page/socket?ticket={}",
            ticket["ticket"].as_str().unwrap()
        ))
        .header("host", "127.0.0.1:4567")
        .header("origin", "http://127.0.0.1:4567")
        .header("cookie", &cookie)
        .body(Body::empty())
        .unwrap();
        let app = app.clone();
        async move { crate::router(app).oneshot(request).await.unwrap().status() }
    };
    // Past every check: this request asks for no upgrade, so nothing is sent to the website.
    for url in ["wss://shop.invalid/", "wss://cdn.invalid/"] {
        let (status, given) = ticket(url).await;
        assert_eq!(status, StatusCode::OK, "{url}");
        assert_eq!(connect(given).await, StatusCode::UPGRADE_REQUIRED, "{url}");
    }
    let (_, late) = ticket("wss://shop.invalid/").await;
    save(&app, json!({"browser":"page","allow_sites":"new.invalid"})).await;
    assert_eq!(connect(late).await, StatusCode::FORBIDDEN);
}

/// `user` is in the chat `sid` of `owner`.
async fn come(app: &App, owner: &str, sid: &str, user: &str, what: PersonChange) {
    let store = app.store.for_user(owner).await.unwrap();
    store
        .register_shared_session(owner, sid, AGENT)
        .await
        .unwrap();
    store
        .publish_shared_change(sid, user, user, chat_people::PARTICIPANT, "Owner", what)
        .await
        .unwrap();
}

#[tokio::test]
async fn a_site_an_editor_allowed_in_a_chat_counts_there_and_only_while_they_are_in_it() {
    let (_root, app) = fixture().await;
    open_to_visitors(&app).await;
    share_chats(&app, true).await;
    let (guest, cookie) = visitor(&app).await;
    let (_, stranger) = visitor(&app).await;
    let (sid, other) = (conversation(&app).await, conversation(&app).await);
    let joined = PersonChange::Joined {
        whole_history: true,
        guest: true,
    };
    come(&app, "admin", &sid, &guest, joined).await;
    app.store.shared_join(&sid, &guest).await.unwrap();
    let admin = app.store.for_user("admin").await.unwrap();
    let grant = |host: &str| json!({"grants":[{"host":host,"expires_at":now() + 3600}]});
    for (key, host) in [
        (grants::chat_key(&sid), "news.invalid"),
        (grants::chat_key(&other), "private.invalid"),
        (grants::agent_key(AGENT), "mine.invalid"),
    ] {
        admin.put(&key, &grant(host)).await.unwrap();
    }
    let here = [sid.as_str()];
    let news = "https://news.invalid/";
    assert!(passes(&app, &cookie, news, true, &here).await);
    let (_, rules) = page(&app, &cookie, "rules", json!({"session":sid})).await;
    assert!(
        rules["sites"].to_string().contains("news.invalid"),
        "{rules}"
    );
    assert!(
        !passes(&app, &cookie, news, true, &[]).await,
        "no chat named"
    );
    let made_up = uuid();
    let all = [sid.as_str(), other.as_str(), made_up.as_str()];
    for (url, why) in [
        ("https://private.invalid/", "approved in another chat"),
        ("https://mine.invalid/", "for the editor's own chats"),
    ] {
        assert!(!passes(&app, &cookie, url, true, &all).await, "{why}");
    }
    assert!(
        !passes(&app, &stranger, news, true, &all).await,
        "not in it"
    );
    // What a visitor writes into their own store gives them nothing.
    let own = app.store.for_user(&guest).await.unwrap();
    let forged = grant("forged.invalid");
    own.put(&grants::agent_key(AGENT), &forged).await.unwrap();
    own.put(&grants::chat_key(&made_up), &forged).await.unwrap();
    assert!(!passes(&app, &cookie, "https://forged.invalid/", true, &all).await);
    // An approval opens nothing where the owner listed no site.
    save(&app, json!({"browser":"page"})).await;
    let about = json!({"method":"GET","url":news,"chats":here});
    assert_eq!(
        hop(&app, &cookie, AGENT, about).await.0,
        StatusCode::FORBIDDEN
    );
    open_to_visitors(&app).await;
    assert!(passes(&app, &cookie, news, true, &here).await);
    // Out of the chat, out of its sites: from the first step of the app's own removal on.
    assert!(app.store.shared_leave(&sid, &guest, true).await.unwrap());
    assert!(!passes(&app, &cookie, news, true, &here).await);
    come(&app, "admin", &sid, &guest, PersonChange::Removed).await;
    assert!(!passes(&app, &cookie, news, true, &here).await);
}

#[tokio::test]
async fn staff_answer_in_a_visitors_chat_and_the_visitor_never_sees_the_question() {
    let (_root, app) = fixture().await;
    open_to_visitors(&app).await;
    let _ = settings(State(app.clone()), Json(json!({"model":"pinned-model"})))
        .await
        .unwrap();
    fixture_model(&app, "pinned-model").await;
    set_tool_permission(&app, "request_site", access::Permission::Auto).await;
    let (guest, cookie) = visitor(&app).await;
    let sid = reviewable_chat(&app, &guest).await;
    let sam = operator(&app, "visitor-sites-sam").await;
    let staff = sign_in(&app, &sam).await;
    let (status, said) = call(&app, &staff, "POST", &format!("{sid}/join"), json!({})).await;
    assert_eq!(status, StatusCode::OK, "{said}");

    // The agent asks in a run of the staff member.
    let body = json!({"client_message_id":uuid(),"text":"please open the news"});
    let (status, sent) = call(&app, &staff, "POST", &format!("{sid}/messages"), body).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{sent}");
    let id = sent["run_id"].as_str().unwrap().to_owned();
    // The chat and its runs are in the visitor's store.
    let hers = app.store.for_user(&guest).await.unwrap();
    let mut theirs = app.clone();
    theirs.store = hers.for_agent(AGENT).await.unwrap();
    let mut run = theirs.run(&id).await.unwrap();
    let asked = json!({"type":"function_call","call_id":"call-site","name":"request_site",
        "arguments":json!({"site":"news.invalid","reason":"To read it"}).to_string()});
    let mut input = hers.shared_model_context(&sid, &sam).await.unwrap();
    input.push(asked.clone());
    run["input"] = json!(input);
    run["context_hydration_pending"] = json!(false);
    run["loaded_abilities"] = json!(["browser_control"]);
    run["phase"] = json!("tools");
    run["call_index"] = json!(0);
    run["calls"] = json!([asked]);
    hers.put(&key("run", &id), &run).await.unwrap();
    running(&theirs, &id, "generation").await;
    let done = execute_run(
        theirs.clone(),
        id.clone(),
        "generation".into(),
        CancellationToken::new(),
    );
    done.await.unwrap();
    let panel = hers.module_state(&format!("core_ui:{sid}")).await.unwrap()["state"].clone();
    let run = theirs.run(&id).await.unwrap();
    assert_eq!(
        panel["host"], "news.invalid",
        "{} {}",
        run["status"], run["error"]
    );
    assert_eq!(panel["actor_id"], sam);
    assert_eq!(
        panel["visitors_too"], true,
        "the panel says whom it lets in"
    );
    let shown = |cookie: String| {
        let (app, sid) = (app.clone(), sid.clone());
        async move {
            let (status, chat) = call(&app, &cookie, "GET", &sid, Value::Null).await;
            assert_eq!(status, StatusCode::OK);
            chat["app_view"]["request"]["host"].clone()
        }
    };
    assert_eq!(shown(staff.clone()).await, "news.invalid");
    assert_eq!(shown(cookie.clone()).await, Value::Null);

    // The visitor cannot answer it, not even knowing its id.
    let answer = json!({"session":sid,"request_id":panel["request_id"],"decision":"remember",
        "scope":"chat","hours":1});
    let route = "browser/site-request";
    let (status, _) = request(&app, &cookie, "POST", route, answer.clone()).await;
    assert!(status.is_client_error(), "{status}");
    let here = [sid.as_str()];
    let news = "https://news.invalid/";
    assert!(!passes(&app, &cookie, news, true, &here).await);
    let (status, said) = request(&app, &staff, "POST", route, answer).await;
    assert_eq!(status, StatusCode::OK, "{said}");
    assert!(passes(&app, &cookie, news, true, &here).await);
    let (_, stranger) = visitor(&app).await;
    assert!(!passes(&app, &stranger, news, true, &here).await);
    // It lasts no longer than the right of the one who gave it.
    set_operator(&app, &sam, false).await;
    assert!(!passes(&app, &cookie, news, true, &here).await);
}
