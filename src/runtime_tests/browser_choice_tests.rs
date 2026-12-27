//! Browser Control calls are decided, approved and remembered for the browser the chat uses
//! (docs/roadmap/browser-control-merge.md, "Which browser a chat uses").
use super::*;
use webagent_access_host_storage::AccessPolicyStore;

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
        let own =
            access::browser_choice::decide(tool, access::browser_choice::Browser::Own, server);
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
    let args = json!({"action":"click","ref":"e1"});
    let offer = |visibility: Value| {
        let (engine, owner, run, mode, state, args) = (&engine, &owner, &run, &mode, &state, &args);
        async move {
            let mut pending =
                json!({"id":"next","call_id":"next","name":"browser_input","arguments":args});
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
    let unknown = with_browser(&visibility, "both", None);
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
    assert!(!offer(unknown).await.0);
}
