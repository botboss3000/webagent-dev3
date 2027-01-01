//! Browser Control calls are decided, approved and remembered for the browser the chat uses
//! (docs/roadmap/browser-control-merge.md, "Which browser a chat uses").
use super::*;
use webagent_access_host_storage::{AccessPolicyStore, CapabilityStore};

/// `visibility` with the Browser Control `browser` setting and, under `both`, the chat's record.
fn with_browser(visibility: &Value, setting: &str, chat: Option<&str>) -> Value {
    let mut visibility = visibility.clone();
    visibility["settings"]["browser_control"]["browser"] = json!(setting);
    access::browser_choice::decorate(&mut visibility, chat.map(|c| json!({"browser":c})));
    visibility
}

/// The decision follows the chat's browser: unchanged on the server browser, never looser on
/// the own browser, the stricter of both while the browser is unknown.
#[tokio::test]
async fn a_browser_call_is_decided_for_the_chats_browser() {
    let (_root, app) = fixture().await;
    enable_ability(&app, "browser_control").await;
    set_tool_permission(&app, "browser_test", access::Permission::Auto).await;
    let sid = conversation(&app).await;
    let engine = app.engine();
    let access = app
        .store
        .live_access("admin", "shared_default")
        .await
        .unwrap();
    let (_, visibility, state) = engine.ability_controls(&sid).await.unwrap();
    let loaded = json!(["browser_control"]);
    let decide = |visibility: &Value, tool: &str| {
        engine
            .live_tool_decision(&access, tool, visibility, &state, &loaded)
            .permission
    };
    for tool in access::browser_choice::SHARED_TOOLS {
        let server = decide(&visibility, tool);
        assert_eq!(
            decide(&with_browser(&visibility, "server", Some("own")), tool),
            server
        );
        assert_eq!(
            decide(&with_browser(&visibility, "both", Some("server")), tool),
            server
        );
        // No own-browser permission is set here, so the own browser takes the ceiling.
        let own = access::browser_choice::decide(
            tool,
            access::browser_choice::Browser::Own,
            server,
            None,
        );
        assert_eq!(
            decide(&with_browser(&visibility, "own", None), tool),
            own,
            "{tool}"
        );
        assert_eq!(
            decide(&with_browser(&visibility, "both", Some("own")), tool),
            own,
            "{tool}"
        );
        assert_eq!(
            decide(&with_browser(&visibility, "both", None), tool),
            access::browser_choice::stricter(server, own),
            "{tool}"
        );
    }
    // The browser inside the app: the stricter of the server's permission and the ceiling.
    let page = with_browser(&visibility, "page", None);
    for tool in access::browser_choice::SHARED_TOOLS {
        let ceiling = access::browser_choice::own_ceiling(tool);
        let expected = access::browser_choice::stricter(decide(&visibility, tool), ceiling);
        assert_eq!(decide(&page, tool), expected, "{tool}");
    }
    // The developer tools are off on the own browser whatever the server browser allows.
    assert_eq!(
        decide(&with_browser(&visibility, "own", None), "browser_test"),
        access::Permission::Off
    );
}

/// A saved approval answers only calls in the browser it was given for, none is offered or used
/// while the browser is unknown, and an approval asked in one browser never runs in the other.
#[tokio::test]
async fn an_approval_counts_only_in_its_browser() {
    let (_root, app) = fixture().await;
    enable_ability(&app, "browser_control").await;
    set_tool_permission(&app, "browser_input", access::Permission::Ask).await;
    let sid = conversation(&app).await;
    let rid = queued(&app, &sid).await;
    let engine = app.engine();
    let run = app.run(&rid).await.unwrap();
    let owner = app
        .store
        .live_access("admin", "shared_default")
        .await
        .unwrap();
    let mode = engine.session_mode(&sid).await.unwrap();
    let (_, visibility, state) = engine.ability_controls(&sid).await.unwrap();
    let args = json!({"action":"click","ref":"1"});
    let offer = |visibility: Value| {
        let (engine, owner, run, mode, state, args) = (&engine, &owner, &run, &mode, &state, &args);
        async move {
            let mut pending =
                json!({"id":"next","call_id":"next","name":"browser_input","arguments":args});
            // Recorded when the call is decided (`policy::browser_call`), before any card.
            let now = access::browser_choice::effective(&visibility);
            access::browser_choice::record("browser_input", &mut pending, now).unwrap();
            let answered = engine
                .saved_approval(owner, run, &mut pending, mode, &visibility, state)
                .await
                .unwrap();
            (answered.is_some(), pending)
        }
    };
    let server = visibility.clone();
    let own = with_browser(&visibility, "own", None);
    let both_own = with_browser(&visibility, "both", Some("own"));
    let page = with_browser(&visibility, "page", None);
    let unknown = with_browser(&visibility, "both", None);
    let (_, page_card) = offer(page.clone()).await;
    assert_eq!(page_card["browser"], "page");
    assert_eq!(page_card["remember"]["browser"], "page");
    let (_, server_card) = offer(server.clone()).await;
    let (_, own_card) = offer(own.clone()).await;
    assert_eq!(server_card["browser"], "server");
    assert_eq!(own_card["browser"], "own");
    assert!(server_card["remember"]["browser"].is_null());
    assert_eq!(own_card["remember"]["browser"], "own");
    assert_ne!(
        server_card["remember"]["fingerprint"],
        own_card["remember"]["fingerprint"]
    );
    // Unknown: the card records it, and nothing is offered to remember.
    let (answered, unknown_card) = offer(unknown.clone()).await;
    assert!(!answered);
    assert_eq!(unknown_card["browser"], "unknown");
    assert!(unknown_card["remember"].is_null());
    // An approval saved for the own browser.
    let entry = access::saved_approvals::NewEntry {
        id: "own-entry",
        choice: access::saved_approvals::Choice::parse(&json!({"match":"any","reach":"agent"}))
            .unwrap(),
        tool: "browser_input",
        args: &args,
        session_id: &sid,
        agent_id: "shared_default",
        owner: "admin",
        fingerprint: own_card["remember"]["fingerprint"].as_str().unwrap(),
        browser: Some("own"),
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
    assert!(offer(own).await.0);
    assert!(offer(both_own).await.0);
    assert!(
        !offer(server).await.0,
        "an own approval never answers a server call"
    );
    assert!(
        !offer(page).await.0,
        "nor one in the browser inside the app"
    );
    assert!(!offer(unknown).await.0);
}

/// Every Browser Control call records the browser it is decided for, Auto ones too, and is
/// refused with nothing done while the browser is unknown, after a switch, for a visitor without
/// an account, in a run without the person, and for sign-in in the own browser.
#[tokio::test]
async fn every_browser_call_records_its_browser_or_does_nothing() {
    use access::browser_choice as choice;
    use access::Permission::{Ask, Auto, Off};
    use webagent_engine::runtime::policy::{attended, browser_call};
    let (_root, app) = fixture().await;
    enable_ability(&app, "browser_control").await;
    let sid = conversation(&app).await;
    let access = app
        .store
        .live_access("admin", "shared_default")
        .await
        .unwrap();
    let (_, server, _) = app.engine().ability_controls(&sid).await.unwrap();
    let own = with_browser(&server, "own", None);
    let unknown = with_browser(&server, "both", None);
    let both_own = with_browser(&server, "both", Some("own"));
    let call = |access: &access::authority::LiveAccess,
                visibility: &Value,
                name: &str,
                pending: &mut Value,
                attended: bool,
                permission| {
        browser_call(access, attended, name, pending, visibility, permission)
    };
    let mut pending = json!({"id":"a"});
    assert_eq!(
        call(&access, &server, "browser_read", &mut pending, true, Auto),
        None
    );
    assert_eq!(pending["browser"], "server", "an Auto call records it too");
    let mut pending = json!({"id":"b"});
    assert_eq!(
        call(&access, &unknown, "browser_read", &mut pending, true, Auto).as_deref(),
        Some(choice::UNKNOWN_REFUSAL)
    );
    // live_tool_allowed and the browser host refuse such a record too.
    assert_eq!(choice::recorded(&pending), None);
    let mut pending = json!({"id":"c"});
    assert_eq!(
        call(&access, &own, "browser_input", &mut pending, true, Ask),
        None
    );
    assert_eq!(pending["browser"], "own");
    assert_eq!(
        call(&access, &server, "browser_input", &mut pending, true, Ask).as_deref(),
        Some(choice::CHANGED_REFUSAL),
        "a call decided for the own browser never runs on the server"
    );
    assert_eq!(pending["browser"], "own");
    let mut pending = json!({"id":"d"});
    assert_eq!(
        call(&access, &own, "browser_sign_in", &mut pending, true, Ask).as_deref(),
        Some(choice::OWN_SIGN_IN_REFUSAL)
    );
    let mut pending = json!({"id":"e"});
    assert!(
        call(&access, &own, "browser_read", &mut pending, false, Auto)
            .unwrap()
            .contains("automations")
    );
    let mut visitor = access.clone();
    visitor.principal.role = access::Role::Guest;
    let mut pending = json!({"id":"f"});
    assert!(
        call(&visitor, &own, "browser_read", &mut pending, true, Auto)
            .unwrap()
            .contains("signed in")
    );
    let mut pending = json!({"id":"g"});
    assert!(
        call(&access, &both_own, "browser_test", &mut pending, true, Off)
            .unwrap()
            .contains("browser_test is off for the person's own browser")
    );
    // Other tools are untouched.
    let mut pending = json!({"id":"h"});
    assert_eq!(
        call(&access, &unknown, "file_read", &mut pending, true, Auto),
        None
    );
    assert!(pending.get("browser").is_none());
    // Who is in the run.
    assert!(attended(&json!({"requester_user_id":"admin"})));
    for run in [
        json!({"module_binding":{"id":"automation","automation_id":"job"}}),
        json!({"module_binding":{"id":"webhooks"}}),
        json!({"outside":{"connection":"c"}}),
        json!({"received_agent_message":true}),
        json!({"origin_agent_message":{"from":"other"}}),
    ] {
        assert!(!attended(&run), "{run}");
    }
}

/// An own-browser permission set on the agent's levels decides the own browser by itself
/// (still Auto-mode waived for Ask, which B4's check replaces), a change stops a call decided
/// under the old one, and own-browser sign-in cannot be raised.
#[tokio::test]
async fn an_own_level_decides_the_own_browser() {
    use access::Permission::{Ask, Auto, Off};
    let (_root, app) = fixture().await;
    enable_ability(&app, "browser_control").await;
    set_tool_permission(&app, "browser_input", Ask).await;
    let sid = conversation(&app).await;
    let engine = app.engine();
    let loaded = json!(["browser_control"]);
    let decide = |tool: &'static str, setting: &'static str| {
        let (app, engine, sid, loaded) = (&app, &engine, &sid, &loaded);
        async move {
            let access = app
                .store
                .live_access("admin", "shared_default")
                .await
                .unwrap();
            let (_, visibility, state) = engine.ability_controls(sid).await.unwrap();
            let visibility = with_browser(&visibility, setting, None);
            engine.live_tool_decision(&access, tool, &visibility, &state, loaded)
        }
    };
    // Not set: the ceiling (input asks).
    assert_eq!(decide("browser_input", "own").await.permission, Ask);
    set_tool_permission(&app, "own_browser_input", Auto).await;
    assert_eq!(decide("browser_input", "own").await.permission, Auto);
    assert_eq!(
        decide("browser_input", "server").await.permission,
        Ask,
        "the server browser keeps its own"
    );
    set_tool_permission(&app, "own_browser_input", Off).await;
    let off = decide("browser_input", "own").await;
    assert_eq!(off.permission, Off);
    // Auto mode waives Ask but never Off.
    let auto = json!({"execution_mode":"auto"});
    assert_eq!(off.for_execution_mode(&auto).permission, Off);
    set_tool_permission(&app, "own_browser_input", Ask).await;
    let ask = decide("browser_input", "own").await;
    assert_eq!(ask.permission, Ask);
    assert_eq!(ask.for_execution_mode(&auto).permission, Auto);
    // The fingerprint follows the own level, so a saved approval lapses when it changes.
    let fingerprint = |app: &App| {
        let app = app.clone();
        async move {
            app.store
                .live_access("admin", "shared_default")
                .await
                .unwrap()
                .tool_permission_fingerprint("own_browser_input", &["browser_control".into()])
        }
    };
    let before = fingerprint(&app).await;
    set_tool_permission(&app, "own_browser_input", Auto).await;
    assert_ne!(before, fingerprint(&app).await);
    // Sign-in in the own browser stays off: a raise is refused when saved.
    let levels = app.store.capability_levels("shared_default").await.unwrap();
    let mut level = levels.levels["operator"].clone();
    level
        .tool_permissions
        .insert("own_browser_sign_in".into(), Ask);
    assert!(app
        .store
        .save_capability_level("shared_default", level, levels.revision)
        .await
        .is_err());
    assert_eq!(decide("browser_sign_in", "own").await.permission, Off);
}

/// An `own_<tool>` in the agent's permission map holds with no level saving one, and only ever
/// tightens.
#[tokio::test]
async fn the_agent_maps_own_permission_holds_without_a_level() {
    use access::Permission::{Ask, Auto, Off};
    let (_root, app) = fixture().await;
    enable_ability(&app, "browser_control").await;
    set_tool_permission(&app, "browser_read", Auto).await;
    set_tool_permission(&app, "browser_input", Auto).await;
    let sid = conversation(&app).await;
    let engine = app.engine();
    let loaded = json!(["browser_control"]);
    let map = |entries: Vec<(&'static str, access::Permission)>| {
        let app = app.clone();
        async move {
            let current = app
                .store
                .agent_tool_permissions("shared_default")
                .await
                .unwrap();
            app.store
                .set_agent_tool_permissions(
                    "shared_default",
                    current["revision"].as_u64().unwrap(),
                    entries
                        .into_iter()
                        .map(|(k, v)| (k.to_owned(), v))
                        .collect(),
                )
                .await
                .unwrap();
        }
    };
    let decide = |tool: &'static str| {
        let (app, engine, sid, loaded) = (&app, &engine, &sid, &loaded);
        async move {
            let access = app
                .store
                .live_access("admin", "shared_default")
                .await
                .unwrap();
            let (_, visibility, state) = engine.ability_controls(sid).await.unwrap();
            let visibility = with_browser(&visibility, "own", None);
            engine
                .live_tool_decision(&access, tool, &visibility, &state, loaded)
                .permission
        }
    };
    assert_eq!(decide("browser_read").await, Auto);
    map(vec![("own_browser_read", Off), ("own_browser_input", Ask)]).await;
    assert_eq!(decide("browser_read").await, Off);
    assert_eq!(decide("browser_input").await, Ask);
    // A looser own value never lifts the map's own `tool`.
    map(vec![("browser_read", Ask), ("own_browser_read", Auto)]).await;
    assert_eq!(decide("browser_read").await, Ask);
}

/// The owner can now save `own` and `both`; under `both` the chat's controls carry its browser
/// for the Chat options switch (unknown until chosen, then the person's choice), and under one
/// browser they carry none.
#[tokio::test]
async fn the_chat_controls_show_the_browser_only_under_both() {
    use crate::api::ability_admin::{read, settings_set};
    let (_root, app) = fixture().await;
    enable_ability(&app, "browser_control").await;
    let sid = conversation(&app).await;
    let admin = || axum::Extension(json!({"_user_id":"admin"}));
    let save = |browser: &'static str| {
        let app = app.clone();
        async move {
            let Json(current) = read(State(app.clone()), admin(), Path("shared_default".into()))
                .await
                .unwrap();
            let mut settings = current["settings"]["browser_control"].clone();
            settings["browser"] = json!(browser);
            settings_set(
                State(app),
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
        }
    };
    let controls = || {
        let (app, sid) = (app.clone(), sid.clone());
        async move { chat_controls_get(State(app), Path(sid)).await.unwrap().0["browser"].clone() }
    };
    assert_eq!(controls().await, Value::Null, "the server browser only");
    save("own").await.unwrap();
    assert_eq!(controls().await, Value::Null, "the own browser only");
    save("both").await.unwrap();
    let unknown = controls().await;
    assert_eq!(unknown["browser"], "unknown");
    assert_eq!(unknown["chosen_by"], Value::Null);
    session_browser_set(
        State(app.clone()),
        Path(sid.clone()),
        Json(ChatBrowserBody {
            browser: "own".into(),
        }),
    )
    .await
    .unwrap();
    let chosen = controls().await;
    assert_eq!(chosen["browser"], "own");
    assert_eq!(chosen["chosen_by"], "person");
    assert!(save("elsewhere").await.is_err(), "only the offered values");
}

/// What the removed Browser Extension ability left on an agent (its settings, a level that loads
/// it, a tool permission and a saved approval for its action tool) still loads, and gives
/// nothing: neither of its tools is available or allowed, and the own browser reads only
/// Browser Control's sites.
#[tokio::test]
async fn leftovers_of_the_removed_browser_extension_give_nothing() {
    let (_root, app) = fixture().await;
    enable_ability(&app, "browser_extension").await;
    set_tool_permission(&app, "browser_extension_action", access::Permission::Auto).await;
    let mut stored = app.store.agent_abilities().await.unwrap();
    let revision = stored["revision"].as_u64().unwrap();
    stored["settings"]["browser_extension"] = json!({"sites": "example.com"});
    app.store
        .save_agent_abilities(&stored, revision)
        .await
        .unwrap();
    let args = json!({"action": "open", "url": "https://example.com/"});
    let entry = access::saved_approvals::NewEntry {
        id: "leftover-entry",
        choice: access::saved_approvals::Choice::parse(&json!({"match":"any","reach":"agent"}))
            .unwrap(),
        tool: "browser_extension_action",
        args: &args,
        session_id: "any",
        agent_id: "shared_default",
        owner: "admin",
        fingerprint: "leftover",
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
    let sid = conversation(&app).await;
    let engine = app.engine();
    let (_, visibility, state) = engine.ability_controls(&sid).await.unwrap();
    assert_eq!(
        visibility["settings"]["browser_extension"]["sites"],
        "example.com"
    );
    let access = app
        .store
        .live_access("admin", "shared_default")
        .await
        .unwrap();
    let loaded = json!(["browser_extension"]);
    for tool in ["browser_extension_action", "browser_extension_status"] {
        assert!(
            !app.abilities
                .tool_available(tool, &visibility, &state, &loaded),
            "{tool}"
        );
        assert_eq!(
            engine
                .live_tool_decision(&access, tool, &visibility, &state, &loaded)
                .permission,
            access::Permission::Off,
            "{tool}"
        );
    }
    assert!(
        webagent_browser::own_sites(&visibility["settings"]["browser_control"], &[], false)
            .allow
            .is_empty()
    );
}
