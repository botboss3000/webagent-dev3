//! Sign-ins saved from the browser inside the app, asked through the app's own routes as a changed
//! page could (docs/browser-sign-ins.md).
use super::shared_choices_tests::sign_in as cookie_of;
use super::shared_people_tests::take_visitors;
use super::shared_staff_tests::AGENT;
use super::*;
use crate::personal_reach_moved_tests::people;
use webagent_access_host_storage::{AccessRepositoryStore, AccountsInit, CapabilityStore};
use webagent_browser::SITE_PREFIX;
use webagent_notifications_host_storage::UserNotices;

const SHOP: &str = "https://shop.invalid";
/// Typed by nobody else, so it can be looked for everywhere.
const TYPED: &str = concat!("fixture-", "typed-once");

/// `agent` with the browser inside the app that goes on in the server browser.
async fn moving(app: &App, agent: &str, browser: &str, sites: &str) {
    let mut levels = app.store.capability_levels(agent).await.unwrap();
    for id in ["operator", "member", "visitor"] {
        let mut level = levels.levels[id].clone();
        level.ability_exposure.insert(
            "browser_control".into(),
            crate::access::capabilities::Exposure::Loaded,
        );
        levels = app
            .store
            .save_capability_level(agent, level, levels.revision)
            .await
            .unwrap();
    }
    let store = app.store.for_agent(agent).await.unwrap();
    let mut abilities = store.agent_abilities_for(agent).await.unwrap();
    let revision = abilities["revision"].as_u64().unwrap();
    abilities["settings"]["browser_control"] =
        json!({"browser":browser,"allow_sites":sites,"block_sites":"bad.invalid"});
    store
        .save_agent_abilities(&abilities, revision)
        .await
        .unwrap();
}

/// A person and the cookie of their sign-in to the app.
type Who = (String, String);

async fn sign_in(app: &App, user: &str) -> Who {
    (user.to_owned(), cookie_of(app, user).await)
}

/// One request of the page; a Save without `replaces` is for what is kept now, as a card's is.
async fn ask(app: &App, who: &Who, agent: &str, mut body: Value) -> (StatusCode, Value) {
    if body["action"] == "save" && body.get("replaces").is_none() {
        let asks = json!({"action":"ask","origin":body["origin"],"chats":[]});
        body["replaces"] = send(app, who, agent, asks).await.1["saved"].take();
    }
    send(app, who, agent, body).await
}

async fn send(app: &App, who: &Who, agent: &str, mut body: Value) -> (StatusCode, Value) {
    if body.get("user").is_none() {
        body["user"] = json!(who.0);
    }
    let request = axum::http::Request::post("/api/v3/browser/page/sign-in")
        .header("cookie", &who.1)
        .header("x-csrf-token", "fixture")
        .header("x-browser-agent", agent)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = crate::router(app.clone()).oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn cookies(value: &str) -> Value {
    json!([{"name":"sid","value":value,"domain":"shop.invalid","path":"/","httpOnly":true,"secure":true}])
}

fn save_of(origin: &str, value: &str, password: Option<&str>) -> Value {
    let login = password.map(|password| {
        json!({"url":format!("{origin}/login"),"user":{"selector":"#user","value":"ann"},
            "password":{"selector":"#pass","value":password},"two_pages":false})
    });
    let mut jar = cookies(value);
    jar[0]["domain"] = json!(origin.trim_start_matches("https://"));
    json!({"action":"save","origin":origin,"chats":[],"cookies":jar,"login":login})
}

async fn kept(app: &App, user: &str, prefix: &str) -> Vec<Value> {
    let store = app.store.for_user(user).await.unwrap();
    store.list(prefix).await.unwrap()
}

/// What `user` was told about their account, newest first.
async fn told(app: &App, user: &str) -> Vec<String> {
    let store = app.store.for_user(user).await.unwrap();
    let page = store.notices().await.unwrap();
    let notices = page["notices"].as_array().unwrap();
    assert!(notices.iter().all(|it| it["kind"] == "account_security"));
    let text = |it: &Value| it["message"].as_str().unwrap().to_owned();
    notices.iter().map(text).collect()
}

#[tokio::test]
async fn a_saved_sign_in_is_kept_whole_renewed_and_removed_whole() {
    let (_root, app) = fixture().await;
    moving(&app, AGENT, "page_server", "shop.invalid").await;
    let admin = sign_in(&app, "admin").await;
    let own = json!({"name":"mine","value":"v","origin":SHOP,"revision":1});
    let store = app.store.for_user("admin").await.unwrap();
    store.put("core_vault:mine", &own).await.unwrap();
    let asks = json!({"action":"ask","origin":SHOP,"chats":[]});
    let (_, offer) = ask(&app, &admin, AGENT, asks.clone()).await;
    assert_eq!(
        offer,
        json!({"offer":true,"saved":null,"signs_in":false,"owner_only":false})
    );
    // Renewing makes nothing.
    let renew = |version: &Value, value: &str| json!({"action":"renew","origin":SHOP,"chats":[],"version":version,"cookies":cookies(value)});
    let (_, none) = ask(&app, &admin, AGENT, renew(&json!("x"), "a")).await;
    assert_eq!(none, json!({"renewed":false}));
    assert!(kept(&app, "admin", SITE_PREFIX).await.is_empty());

    let (status, saved) = ask(&app, &admin, AGENT, save_of(SHOP, "one", Some(TYPED))).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert!(!saved.to_string().contains(TYPED));
    let site = kept(&app, "admin", SITE_PREFIX).await.remove(0);
    assert!(
        !site.to_string().contains(TYPED),
        "the record names entries only"
    );
    let entries = kept(&app, "admin", "core_vault:").await;
    assert_eq!(entries.len(), 3);
    let password = entries.iter().find(|entry| entry["value"] == TYPED);
    assert_eq!(password.unwrap()["origin"], SHOP);
    assert_eq!(site["vault"].as_array().unwrap().len(), 2);
    assert_eq!(site["steps"][0]["selector"], "#user");

    assert_eq!(site["saved_by"], json!({"kind":"app"}));
    let word = told(&app, "admin").await;
    assert_eq!(word.len(), 1);
    assert!(
        word[0].contains(SHOP) && word[0].contains("was saved from the browser inside the app")
    );
    assert!(!word[0].contains(TYPED) && !word[0].contains("ann"));

    // A newer session goes in; one of another version does not.
    let (_, done) = ask(&app, &admin, AGENT, renew(&saved["version"], "two")).await;
    assert_eq!(done, json!({"renewed":true}));
    ask(&app, &admin, AGENT, renew(&json!("other"), "three")).await;
    let site = kept(&app, "admin", SITE_PREFIX).await.remove(0);
    assert_eq!(site["cookies"][0]["value"], "two");

    // A session without a password does not take the place of one that signs in by itself.
    let (status, _) = ask(&app, &admin, AGENT, save_of(SHOP, "four", None)).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(
        ask(&app, &admin, AGENT, asks).await.1["signs_in"],
        json!(true)
    );
    // Saving again replaces its own entries and leaves the person's.
    let (_, again) = ask(&app, &admin, AGENT, save_of(SHOP, "five", Some("other"))).await;
    let entries = kept(&app, "admin", "core_vault:").await;
    assert_eq!(entries.len(), 3);
    assert!(!json!(entries).to_string().contains(TYPED));
    assert!(entries.contains(&own));

    // Removed: its entries go too, and no renewing brings it back.
    let id = crate::digest(&json!(SHOP));
    let removed = axum::http::Request::delete(format!("/api/v3/browser/sites/{id}"))
        .header("cookie", &admin.1)
        .header("x-csrf-token", "fixture")
        .body(Body::empty())
        .unwrap();
    let removed = crate::router(app.clone()).oneshot(removed).await.unwrap();
    assert_eq!(removed.status(), StatusCode::OK);
    assert_eq!(kept(&app, "admin", "core_vault:").await, [own]);
    let (_, gone) = ask(&app, &admin, AGENT, renew(&again["version"], "six")).await;
    assert_eq!(gone, json!({"renewed":false}));
    assert!(kept(&app, "admin", SITE_PREFIX).await.is_empty());
}

#[tokio::test]
async fn nothing_is_offered_or_kept_where_the_agent_may_not_go_on() {
    let (_root, app) = fixture().await;
    let admin = sign_in(&app, "admin").await;
    let refused = |app: App, who: Who, origin: &'static str, why: &'static str| async move {
        let asks = json!({"action":"ask","origin":origin,"chats":[]});
        let (_, offer) = ask(&app, &who, AGENT, asks).await;
        assert_ne!(offer["offer"], true, "{why}");
        let (status, _) = ask(&app, &who, AGENT, save_of(origin, "v", Some(TYPED))).await;
        assert!(status.is_client_error(), "{why}: {status}");
    };
    moving(&app, AGENT, "page", "shop.invalid").await;
    refused(app.clone(), admin.clone(), SHOP, "it stays in the app").await;
    moving(
        &app,
        AGENT,
        "page_server",
        "shop.invalid, bad.invalid, x.bad.invalid",
    )
    .await;
    for (origin, why) in [
        ("https://other.invalid", "not allowed"),
        ("https://bad.invalid", "blocked although listed"),
        ("http://shop.invalid", "no https"),
        ("https://shop.invalid/", "not an origin"),
        ("https://127.0.0.1", "this computer"),
    ] {
        refused(app.clone(), admin.clone(), origin, why).await;
    }
    // Allowed when it was saved, and not any more: neither another save nor a renewing.
    let (_, saved) = ask(&app, &admin, AGENT, save_of(SHOP, "one", None)).await;
    assert_eq!(saved["saved"], true, "{saved}");
    moving(&app, AGENT, "page_server", "new.invalid").await;
    refused(app.clone(), admin.clone(), SHOP, "no longer allowed").await;
    let renew = json!({"action":"renew","origin":SHOP,"chats":[],"version":saved["version"],
        "cookies":cookies("two")});
    let (status, _) = ask(&app, &admin, AGENT, renew).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let site = kept(&app, "admin", SITE_PREFIX).await.remove(0);
    assert_eq!(site["cookies"][0]["value"], "one");

    // A visitor, and nobody.
    app.store.set_registration_policy("open").unwrap();
    take_visitors(&app, true).await;
    moving(&app, AGENT, "page_server", "shop.invalid").await;
    let guest = app.store.create_guest_account().await.unwrap();
    let guest = guest["user_id"].as_str().unwrap();
    app.store
        .set_agent_membership(guest, AGENT, access::Relationship::Caller, 0)
        .await
        .unwrap();
    let guest = sign_in(&app, guest).await;
    refused(app.clone(), guest, SHOP, "a visitor").await;
    refused(app.clone(), (String::new(), String::new()), SHOP, "nobody").await;
    let (status, _) = ask(
        &app,
        &admin,
        "agent-elsewhere",
        save_of(SHOP, "v", Some(TYPED)),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(kept(&app, "admin", "core_vault:").await.is_empty());
}

#[tokio::test]
async fn cookies_of_other_websites_and_full_vaults_save_nothing() {
    let (_root, app) = fixture().await;
    moving(&app, AGENT, "page_server", "shop.invalid").await;
    let admin = sign_in(&app, "admin").await;
    for (field, value) in [
        ("domain", json!("bank.invalid")),
        ("domain", json!(".invalid")),
        ("name", Value::Null),
        ("path", json!("x")),
    ] {
        let mut wrong = save_of(SHOP, "v", Some(TYPED));
        wrong["cookies"][0][field] = value;
        let (status, _) = ask(&app, &admin, AGENT, wrong).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{field}");
    }
    let mut elsewhere = save_of(SHOP, "v", Some(TYPED));
    elsewhere["login"]["url"] = json!("https://accounts.invalid/login");
    assert_eq!(
        ask(&app, &admin, AGENT, elsewhere).await.0,
        StatusCode::BAD_REQUEST
    );
    let mut large = save_of(SHOP, "v", Some(TYPED));
    large["cookies"][0]["value"] = json!("v".repeat(webagent_browser::SITE_MAX_BYTES));
    assert_eq!(
        ask(&app, &admin, AGENT, large).await.0,
        StatusCode::CONFLICT
    );
    assert!(kept(&app, "admin", "core_vault:").await.is_empty());
    let store = app.store.for_user("admin").await.unwrap();
    for n in 0..99 {
        let entry = json!({"name":format!("k{n}"),"value":"v","revision":1});
        store
            .put(&format!("core_vault:k{n}"), &entry)
            .await
            .unwrap();
    }
    let (status, _) = ask(&app, &admin, AGENT, save_of(SHOP, "v", Some(TYPED))).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(kept(&app, "admin", SITE_PREFIX).await.is_empty());
    assert_eq!(kept(&app, "admin", "core_vault:").await.len(), 99);
}

/// PERSONAL-REACH: saved on another owner's agent it is for that owner's agents only, and stands
/// beside the person's own.
#[tokio::test]
async fn a_sign_in_saved_on_another_owners_agent_stays_with_that_owner() {
    let (_root, app) = fixture().await;
    let p = people(&app).await;
    let alice = sign_in(&app, &p.alice).await;
    for agent in [&p.own, &p.bobs] {
        moving(&app, agent, "page_server", "shop.invalid").await;
    }
    app.store
        .set_agent_membership(&p.alice, &p.bobs, access::Relationship::Member, 0)
        .await
        .unwrap();
    let asks = json!({"action":"ask","origin":SHOP,"chats":[]});
    let (_, on_bobs) = ask(&app, &alice, &p.bobs, asks.clone()).await;
    assert_eq!(on_bobs["owner_only"], true, "{on_bobs}");
    let (_, first) = ask(&app, &alice, &p.bobs, save_of(SHOP, "bobs", Some(TYPED))).await;
    assert_eq!(first["saved"], true, "{first}");
    assert_eq!(
        ask(&app, &alice, &p.own, asks).await.1["saved"],
        Value::Null,
        "not seen on her own agent"
    );
    // Its version is of no use through her own agent.
    let renew = json!({"action":"renew","origin":SHOP,"chats":[],"version":first["version"],
        "cookies":cookies("own")});
    assert_eq!(
        ask(&app, &alice, &p.own, renew).await.1,
        json!({"renewed":false})
    );
    ask(&app, &alice, &p.own, save_of(SHOP, "own", Some("other"))).await;
    let mut owners: Vec<(Value, Value)> = kept(&app, &p.alice, SITE_PREFIX)
        .await
        .iter()
        .map(|site| (site["owner"].clone(), site["cookies"][0]["value"].clone()))
        .collect();
    owners.sort_by_key(|(_, cookie)| cookie.to_string());
    assert_eq!(
        owners,
        [
            (json!(p.bob), json!("bobs")),
            (json!(p.alice), json!("own"))
        ]
    );
    let entries = kept(&app, &p.alice, "core_vault:").await;
    let bobs: Vec<_> = entries.iter().filter(|it| it["owner"] == p.bob).collect();
    assert_eq!((entries.len(), bobs.len()), (4, 2));
    assert!(kept(&app, &p.bob, SITE_PREFIX).await.is_empty());
}

/// The saved password is for the website's own form: no tool sends it as a token, and the page of
/// the Git providers does not list it as one.
#[tokio::test]
async fn a_saved_password_is_no_token_for_git_tools() {
    const LAB: &str = "https://gitlab.com";
    let (_root, app) = fixture().await;
    moving(&app, AGENT, "page_server", "gitlab.com").await;
    let admin = sign_in(&app, "admin").await;
    let (_, saved) = ask(&app, &admin, AGENT, save_of(LAB, "one", Some(TYPED))).await;
    assert_eq!(saved["saved"], true, "{saved}");
    let store = app.store.for_user("admin").await.unwrap();
    for entry in kept(&app, "admin", "core_vault:").await {
        let entry = &entry;
        let name = entry["name"].as_str().unwrap();
        let said = crate::git_hosts::gl_check_credential(&store, name)
            .await
            .unwrap_err()
            .to_string();
        assert!(said.contains("website sign-in"), "{said}");
        assert!(!said.contains(TYPED));
        // Nor does the page for tokens replace it.
        let token = json!({"value":"other","provider":"gitlab"}).to_string();
        let request = axum::http::Request::post(format!("/api/v3/git-hosts/credentials/{name}"))
            .header("cookie", &admin.1)
            .header("x-csrf-token", "fixture")
            .header("content-type", "application/json")
            .body(Body::from(token))
            .unwrap();
        let answer = crate::router(app.clone()).oneshot(request).await.unwrap();
        assert_eq!(answer.status(), StatusCode::BAD_REQUEST);
        assert!(kept(&app, "admin", "core_vault:").await.contains(entry));
    }
    let view = crate::git_hosts::access_view(&store).await.unwrap();
    assert!(!view.to_string().contains("signin_"), "{view}");
}

/// Two windows of one web browser share the sign-in to the app: what Ann typed in one is not kept
/// for whoever signed in to the app in the other.
#[tokio::test]
async fn what_one_person_typed_is_never_kept_for_another() {
    let (_root, app) = fixture().await;
    moving(&app, AGENT, "page_server", "shop.invalid").await;
    let admin = sign_in(&app, "admin").await;
    for user in [json!("ann"), Value::Null] {
        let mut anns = save_of(SHOP, "one", Some(TYPED));
        anns["user"] = user;
        let (status, _) = ask(&app, &admin, AGENT, anns).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }
    assert!(kept(&app, "admin", SITE_PREFIX).await.is_empty());
    assert!(kept(&app, "admin", "core_vault:").await.is_empty());
}

#[tokio::test]
async fn a_session_alone_never_takes_the_way_to_sign_in_again() {
    let (_root, app) = fixture().await;
    moving(&app, AGENT, "page_server", "shop.invalid").await;
    let admin = sign_in(&app, "admin").await;
    ask(&app, &admin, AGENT, save_of(SHOP, "one", Some(TYPED))).await;
    let store = app.store.for_user("admin").await.unwrap();
    let mut site = kept(&app, "admin", SITE_PREFIX).await.remove(0);
    let key = format!("{SITE_PREFIX}{}", site["id"].as_str().unwrap());
    site["status"] = json!("failed");
    store.put(&key, &site).await.unwrap();
    // A card that spoke of another save changes nothing.
    let mut late = save_of(SHOP, "late", None);
    late["replaces"] = Value::Null;
    let (status, _) = ask(&app, &admin, AGENT, late).await;
    assert_eq!(status, StatusCode::CONFLICT);

    let (_, saved) = ask(&app, &admin, AGENT, save_of(SHOP, "two", None)).await;
    assert_eq!(saved["saved"], true, "{saved}");
    let now = kept(&app, "admin", SITE_PREFIX).await.remove(0);
    for field in ["steps", "vault", "login_url"] {
        assert_eq!(now[field], site[field], "{field}");
    }
    assert_eq!(now["cookies"][0]["value"], "two");
    assert_eq!(now["status"], "signed_in");
    assert_eq!(kept(&app, "admin", "core_vault:").await.len(), 2);
}

/// One request of a linked browser's extension.
async fn extension(app: &App, secret: &str, path: &str, body: Value) -> (StatusCode, Value) {
    let request = axum::http::Request::post(format!("/api/v3/browser/{path}"))
        .header("authorization", format!("Bearer {secret}"))
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = crate::router(app.clone()).oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20).await;
    (
        status,
        serde_json::from_slice(&bytes.unwrap()).unwrap_or(Value::Null),
    )
}

/// The secret and id of a browser linked to `who`.
async fn linked(app: &App, who: &Who) -> (String, String) {
    let request = axum::http::Request::post("/api/v3/browser/link-code")
        .header("cookie", &who.1)
        .header("x-csrf-token", "fixture")
        .header("content-type", "application/json")
        .body(Body::from("{}"))
        .unwrap();
    let response = crate::router(app.clone()).oneshot(request).await.unwrap();
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 16).await;
    let code: Value = serde_json::from_slice(&bytes.unwrap()).unwrap();
    let (status, device) = extension(app, "none-none", "link", json!({"code":code["code"]})).await;
    assert_eq!(status, StatusCode::OK, "{device}");
    let text = |field: &str| device[field].as_str().unwrap().to_owned();
    (text("secret"), text("device_id"))
}

#[tokio::test]
async fn the_persons_own_browser_saves_a_login_and_never_a_session() {
    let (_root, app) = fixture().await;
    moving(&app, AGENT, "own_server", "shop.invalid").await;
    let admin = sign_in(&app, "admin").await;
    let Json(chat) = crate::create_session(
        State(app.clone()),
        Json(json!({"client_request_id":"own-browser","title":"Own","agent_id":AGENT})),
    )
    .await
    .unwrap();
    let sid = chat["id"].as_str().unwrap();
    let (secret, device) = linked(&app, &admin).await;
    let (other_secret, _) = linked(&app, &admin).await;
    let id = "a".repeat(64);
    let call = json!({"id":id,"session":sid,"device":device,"state":"replied","created":now(),
        "sites":["shop.invalid"],"args":{"action":"read"}});
    let key = format!("browser_call:admin:{id}");
    app.store.put(&key, &call).await.unwrap();
    let asks = |origin: &str| json!({"action":"ask","call":id,"origin":origin});
    let save = |origin: &str, replaces: &Value| {
        let mut body = save_of(origin, "session", Some(TYPED));
        body["call"] = json!(id);
        body["replaces"] = replaces.clone();
        body
    };
    let (_, offer) = extension(&app, &secret, "sign-in", asks(SHOP)).await;
    assert_eq!(offer["offer"], true, "{offer}");

    // Not with another browser's secret, on another website, for an old action or one that
    // nobody took.
    for (secret, origin, change) in [
        (&other_secret, SHOP, json!({})),
        (&secret, "https://other.invalid", json!({})),
        (&secret, SHOP, json!({"created":now() - 3600})),
        (&secret, SHOP, json!({"state":"offered","offered":now()})),
        (&secret, SHOP, json!({"session":"gone"})),
    ] {
        let mut changed = call.clone();
        for (field, value) in change.as_object().unwrap() {
            changed[field] = value.clone();
        }
        app.store.put(&key, &changed).await.unwrap();
        let (_, offer) = extension(&app, secret, "sign-in", asks(origin)).await;
        assert_eq!(offer, json!({"offer":false}), "{origin} {change}");
        let (status, _) = extension(&app, secret, "sign-in", save(origin, &Value::Null)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{origin} {change}");
    }
    app.store.put(&key, &call).await.unwrap();
    let (status, _) = extension(&app, "wrong-secret", "sign-in", asks(SHOP)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert!(kept(&app, "admin", SITE_PREFIX).await.is_empty());

    // Without a login there is nothing to keep, and the session it sent is not kept either.
    let mut bare = save(SHOP, &Value::Null);
    bare["login"] = Value::Null;
    let (status, _) = extension(&app, &secret, "sign-in", bare).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, saved) = extension(&app, &secret, "sign-in", save(SHOP, &Value::Null)).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert!(!saved.to_string().contains(TYPED));
    let site = kept(&app, "admin", SITE_PREFIX).await.remove(0);
    assert_eq!(site["cookies"], json!([]));
    assert_eq!(site["steps"][0]["selector"], "#user");
    assert_eq!(kept(&app, "admin", "core_vault:").await.len(), 2);

    assert_eq!(site["saved_by"]["kind"], "linked");
    let name = site["saved_by"]["name"].as_str().unwrap().to_owned();
    assert!(!name.is_empty());
    let first = told(&app, "admin").await;
    assert_eq!(first.len(), 1, "what was refused tells nothing");
    assert!(first[0].contains(&name) && first[0].contains(SHOP));
    assert!(!first[0].contains(TYPED) && !first[0].contains("ann"));
    let (status, _) = extension(&app, &secret, "sign-in", save(SHOP, &saved["version"])).await;
    assert_eq!(status, StatusCode::OK);
    let both = told(&app, "admin").await;
    // One for each website and browser: many saves push nothing else out.
    assert!(
        both.len() == 1 && both[0].contains("was replaced"),
        "{both:?}"
    );
    assert!(both[0].contains("an earlier save from that browser"));
    let saved = json!({"version":kept(&app, "admin", SITE_PREFIX).await[0]["version"]});

    // A card that spoke of an older one changes nothing.
    let (status, _) = extension(&app, &secret, "sign-in", save(SHOP, &Value::Null)).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (_, offer) = extension(&app, &secret, "sign-in", asks(SHOP)).await;
    assert_eq!(offer["saved"], saved["version"]);
    assert!(!offer.to_string().contains("signin_"));

    // An agent that does not go on elsewhere saves nothing.
    for browser in ["own", "both", "page_server"] {
        moving(&app, AGENT, browser, "shop.invalid").await;
        let (_, offer) = extension(&app, &secret, "sign-in", asks(SHOP)).await;
        assert_eq!(offer, json!({"offer":false}), "{browser}");
    }
}

/// A chat of a person who is not the administrator is in their own database, and on another
/// owner's agent they agree to each website.
#[tokio::test]
async fn another_persons_own_browser_saves_for_their_own_chat() {
    let (_root, app) = fixture().await;
    let p = people(&app).await;
    let alice = sign_in(&app, &p.alice).await;
    app.store
        .set_agent_membership(&p.alice, &p.bobs, access::Relationship::Member, 0)
        .await
        .unwrap();
    let (secret, device) = linked(&app, &alice).await;
    let (bob_secret, bob_device) = linked(&app, &sign_in(&app, &p.bob).await).await;
    let id = "b".repeat(64);
    let asks = || json!({"action":"ask","call":id,"origin":SHOP});
    for agent in [&p.own, &p.bobs] {
        moving(&app, agent, "own_server", "shop.invalid").await;
        let request = axum::http::Request::post("/api/v3/sessions")
            .header("cookie", &alice.1)
            .header("x-csrf-token", "fixture")
            .header("content-type", "application/json")
            .body(Body::from(
                json!({"client_request_id":agent,"title":"Own","agent_id":agent}).to_string(),
            ))
            .unwrap();
        let response = crate::router(app.clone()).oneshot(request).await.unwrap();
        let bytes = axum::body::to_bytes(response.into_body(), 1 << 20).await;
        let chat: Value = serde_json::from_slice(&bytes.unwrap()).unwrap();
        let call = |user: &str, device: &str, sites: Value| {
            let call = json!({"id":id,"session":chat["id"],"device":device,"state":"replied",
                "created":now(),"sites":sites,"args":{"action":"read"}});
            (format!("browser_call:{user}:{id}"), call)
        };
        // Somebody who is not in the chat.
        let (key, other) = call(&p.bob, &bob_device, json!(["shop.invalid"]));
        app.store.put(&key, &other).await.unwrap();
        let (_, offer) = extension(&app, &bob_secret, "sign-in", asks()).await;
        assert_eq!(offer, json!({"offer":false}), "{agent}");

        let (key, listed) = call(&p.alice, &device, json!(["shop.invalid"]));
        app.store.put(&key, &listed).await.unwrap();
        if agent == &p.bobs {
            let (_, offer) = extension(&app, &secret, "sign-in", asks()).await;
            assert_eq!(offer, json!({"offer":false}), "not agreed yet");
            let site = webagent_configuration::digest(&json!([agent, "shop.invalid"]));
            let store = app.store.for_user(&p.alice).await.unwrap();
            let agreed = json!({"id":site,"agent":agent,"host":"shop.invalid","state":"allowed"});
            let consent = format!("administrator_browser:extension_consent:{site}");
            store.put(&consent, &agreed).await.unwrap();
            // Allowed for the agent only after the action.
            let (key, before) = call(&p.alice, &device, json!(["other.invalid"]));
            app.store.put(&key, &before).await.unwrap();
            let (_, offer) = extension(&app, &secret, "sign-in", asks()).await;
            assert_eq!(offer, json!({"offer":false}), "not in the action's list");
            app.store.put(&key, &listed).await.unwrap();
        }
        let (_, offer) = extension(&app, &secret, "sign-in", asks()).await;
        assert_eq!(offer["offer"], true, "{agent}: {offer}");
        let mut body = save_of(SHOP, "session", Some(TYPED));
        body["call"] = json!(id);
        body["replaces"] = Value::Null;
        let (status, saved) = extension(&app, &secret, "sign-in", body).await;
        assert_eq!(status, StatusCode::OK, "{agent}: {saved}");
    }
    assert_eq!(kept(&app, &p.alice, SITE_PREFIX).await.len(), 2);
    assert!(kept(&app, "admin", SITE_PREFIX).await.is_empty());
    assert!(kept(&app, &p.bob, SITE_PREFIX).await.is_empty());
}
