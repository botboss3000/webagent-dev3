//! Real HTTP/host wiring for Accounts; domain primitives and response contracts live in native tests.
use crate::runtime_tests::{fixture, fixture_uninitialized};
use crate::store::storage_limits::HistoryRetentionStoreExt;
use crate::store::StoreRootExt;
use crate::*;
use axum::body::Body;
use tower::ServiceExt;
use webagent_access_host_storage::AccessRepositoryStore;
use webagent_chat_host_storage::SharedChatStore;
#[tokio::test]
async fn first_run_setup_is_single_claim_and_revokes_old_sessions() {
    let (_root, app) = fixture_uninitialized().await;
    let old_token = crate::runtime_tests::new_cookie();
    app.store
        .put_account_doc(
            &format!("auth:{}", digest(&json!(old_token))),
            &json!({"user":"admin","csrf":"old","generation":null,"expires":now()+3600}),
        )
        .await
        .unwrap();
    assert_eq!(
        setup_status(State(app.clone())).await.unwrap().0["initialized"],
        false
    );
    let response = setup_admin(
        State(app.clone()),
        None,
        HeaderMap::new(),
        Json(json!({"username":"operator","password":"new-secret"})),
    )
    .await
    .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert!(response.headers().get("set-cookie").is_some());
    assert_eq!(
        setup_status(State(app.clone())).await.unwrap().0["initialized"],
        true
    );
    let repeated = setup_admin(
        State(app.clone()),
        None,
        HeaderMap::new(),
        Json(json!({"username":"other","password":"another-secret"})),
    )
    .await
    .unwrap_err();
    assert_eq!(repeated.0, StatusCode::CONFLICT);
    let old = router(app.clone())
        .oneshot(
            Request::builder()
                .uri("/api/v3/status")
                .header("cookie", format!("v3_session={old_token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(old.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(
        setup_status(State(app.clone())).await.unwrap().0["initialized"],
        true
    );
    let wrong = login(
        State(app.clone()),
        None,
        HeaderMap::new(),
        Json(json!({"username":"admin","password":"new-secret"})),
    )
    .await
    .unwrap_err();
    assert_eq!(wrong.0, StatusCode::UNAUTHORIZED);
    let valid = login(
        State(app.clone()),
        None,
        HeaderMap::new(),
        Json(json!({"username":"operator","password":"new-secret"})),
    )
    .await
    .unwrap();
    assert_eq!(valid.status(), StatusCode::OK);
    let profile = app.store.user_profile("admin").await.unwrap().unwrap();
    assert_eq!(profile["display_name"], "operator");
    assert!(profile["last_login_at"].as_u64().unwrap() > 0);
    let cookie = valid
        .headers()
        .get("set-cookie")
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap();
    let me_response = router(app.clone())
        .oneshot(
            Request::builder()
                .uri("/api/v3/auth/me")
                .header("cookie", cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(me_response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(me_response.into_body(), 4096)
        .await
        .unwrap();
    let me: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(me["user_id"], "admin");
    assert_eq!(me["display_name"], "operator");
    assert_eq!(me["is_admin"], true);
}

#[tokio::test]
async fn account_panel_updates_profile_and_rotates_password_generation() {
    let (_root, app) = fixture_uninitialized().await;
    setup_admin(
        State(app.clone()),
        None,
        HeaderMap::new(),
        Json(json!({"username":"operator","password":"first-secret"})),
    )
    .await
    .unwrap();
    let signed_in = login(
        State(app.clone()),
        None,
        HeaderMap::new(),
        Json(json!({"username":"operator","password":"first-secret"})),
    )
    .await
    .unwrap();
    let cookie = signed_in
        .headers()
        .get("set-cookie")
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let old_generation =
        app.store.account_by_id("admin").await.unwrap().unwrap()["generation"].clone();
    let doc = json!({"_user_id":"admin","user":"operator"});
    // A new username needs the current password; the display name alone does not.
    assert_eq!(
        update_profile(
            State(app.clone()),
            axum::Extension(doc.clone()),
            Json(json!({"username":"operator2","display_name":"Operator One"})),
        )
        .await
        .unwrap_err()
        .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        update_profile(
            State(app.clone()),
            axum::Extension(doc.clone()),
            Json(json!({"username":"operator","display_name":"Operator Zero"})),
        )
        .await
        .unwrap()
        .0["display_name"],
        "Operator Zero"
    );
    assert_eq!(
        update_profile(
            State(app.clone()),
            axum::Extension(doc.clone()),
            Json(json!({"username":"operator2","display_name":"Operator One",
                "current_password":"first-secret"})),
        )
        .await
        .unwrap()
        .0["display_name"],
        "Operator One"
    );
    // The new username is announced on the person's Notifications page by the real entry
    // writer (account_security, a warning).
    {
        use webagent_notifications_host_storage::UserNotices as _;
        let page = app
            .store
            .for_user("admin")
            .await
            .unwrap()
            .notices()
            .await
            .unwrap();
        let entry = &page["notices"][0];
        assert_eq!(entry["kind"], "account_security");
        assert_eq!(entry["severity"], "warning");
        assert!(entry["message"]
            .as_str()
            .is_some_and(|message| message.contains("username")));
    }
    assert_eq!(
        change_password(
            State(app.clone()),
            axum::Extension(doc.clone()),
            Json(json!({"current_password":"wrong","new_password":"second-secret"})),
        )
        .await
        .unwrap_err()
        .0,
        StatusCode::FORBIDDEN
    );
    let _ = change_password(
        State(app.clone()),
        axum::Extension(doc),
        Json(json!({"current_password":"first-secret","new_password":"second-secret"})),
    )
    .await
    .unwrap();
    let new_account = app.store.account_by_id("admin").await.unwrap().unwrap();
    assert_ne!(new_account["generation"], old_generation);
    let revoked = router(app.clone())
        .oneshot(
            Request::builder()
                .uri("/api/v3/auth/me")
                .header("cookie", cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(revoked.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(
        login(
            State(app.clone()),
            None,
            HeaderMap::new(),
            Json(json!({"username":"operator","password":"first-secret"}))
        )
        .await
        .unwrap_err()
        .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        login(
            State(app),
            None,
            HeaderMap::new(),
            Json(json!({"username":"operator2","password":"second-secret"}))
        )
        .await
        .unwrap()
        .status(),
        StatusCode::OK
    );
}
#[tokio::test]
async fn sign_in_duration_and_session_revocation_use_the_app_store() {
    let (_root, app) = fixture_uninitialized().await;
    setup_admin(
        State(app.clone()),
        None,
        HeaderMap::new(),
        Json(json!({"username":"operator","password":"first-secret"})),
    )
    .await
    .unwrap();
    let doc = json!({"_user_id":"admin"});
    assert_eq!(
        update_session_policy(
            State(app.clone()),
            axum::Extension(doc.clone()),
            Json(json!({"days":2})),
        )
        .await
        .unwrap_err()
        .0,
        StatusCode::BAD_REQUEST
    );
    let _ = update_session_policy(
        State(app.clone()),
        axum::Extension(doc),
        Json(json!({"days":7})),
    )
    .await
    .unwrap();
    let response = login(
        State(app.clone()),
        None,
        HeaderMap::new(),
        Json(json!({"username":"operator","password":"first-secret"})),
    )
    .await
    .unwrap();
    let cookie_header = response
        .headers()
        .get("set-cookie")
        .unwrap()
        .to_str()
        .unwrap();
    assert!(cookie_header.contains("Max-Age=604800"));
    let cookie = cookie_header.split(';').next().unwrap().to_owned();
    let body = axum::body::to_bytes(response.into_body(), 4096)
        .await
        .unwrap();
    let login_body: Value = serde_json::from_slice(&body).unwrap();
    let listing = router(app.clone())
        .oneshot(
            Request::builder()
                .uri("/api/v3/auth/sessions")
                .header("cookie", &cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(listing.status(), StatusCode::OK);
    let body = axum::body::to_bytes(listing.into_body(), 8192)
        .await
        .unwrap();
    let sessions: Value = serde_json::from_slice(&body).unwrap();
    let current = sessions["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["current"] == true)
        .unwrap();
    let id = current["id"].as_str().unwrap();
    let revoked = router(app.clone())
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri(format!("/api/v3/auth/sessions/{id}"))
                .header("cookie", &cookie)
                .header("x-csrf-token", login_body["csrf_token"].as_str().unwrap())
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(revoked.status(), StatusCode::OK);
    let denied = router(app)
        .oneshot(
            Request::builder()
                .uri("/api/v3/auth/me")
                .header("cookie", &cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(denied.status(), StatusCode::UNAUTHORIZED);
}
#[tokio::test]
async fn retired_browser_login_route_is_gone_and_its_variables_are_ignored() {
    let (_root, app) = fixture().await;
    let bearer = "d".repeat(32);
    let post = |cookie: Option<String>| {
        let mut builder = Request::builder()
            .method("POST")
            .uri("/api/v3/diagnostics/browser-login")
            .header("content-type", "application/json")
            .header("authorization", format!("Bearer {bearer}"))
            .header("x-csrf-token", "fixture-csrf");
        if let Some(cookie) = cookie {
            builder = builder.header("cookie", format!("v3_session={cookie}"));
        }
        builder
            .body(Body::from(json!({"caller_id":"admin"}).to_string()))
            .unwrap()
    };
    // Without a sign-in the bearer no longer signs anyone in.
    let anonymous = router(app.clone()).oneshot(post(None)).await.unwrap();
    assert!(anonymous.headers().get("set-cookie").is_none());
    assert!(matches!(
        anonymous.status(),
        StatusCode::NOT_FOUND | StatusCode::UNAUTHORIZED
    ));
    // A signed-in administrator reaches the router's end: the route does not exist.
    let admin = sign_in_as(&app, "admin").await;
    let signed_in = router(app.clone())
        .oneshot(post(Some(admin)))
        .await
        .unwrap();
    assert_eq!(signed_in.status(), StatusCode::NOT_FOUND);
    assert!(signed_in.headers().get("set-cookie").is_none());
    // Present variables are named in one warning and otherwise ignored; absent ones are silent.
    assert_eq!(
        crate::warn_retired_environment(|_| true),
        ["V3_BROWSER_LOGIN_TOKEN", "V3_BROWSER_LOGIN_CALLER_ID"]
    );
    assert!(crate::warn_retired_environment(|_| false).is_empty());
}

/// A sign-in record for `user` at the account's current generation; returns the cookie value.
async fn sign_in_as(app: &App, user: &str) -> String {
    let token = crate::runtime_tests::new_cookie();
    let account = app.store.account_by_id(user).await.unwrap().unwrap();
    app.store
        .put_account_doc(
            &format!("auth:{}", digest(&json!(token))),
            &json!({"id":uuid(),"user_id":user,"csrf":"fixture-csrf",
                "generation":account["generation"],"expires":now()+3600}),
        )
        .await
        .unwrap();
    token
}
async fn call(app: &App, method: &str, uri: &str, token: &str, body: Value) -> StatusCode {
    router(app.clone())
        .oneshot(
            Request::builder()
                .method(method)
                .uri(uri)
                .header("cookie", format!("v3_session={token}"))
                .header("x-csrf-token", "fixture-csrf")
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap()
        .status()
}
async fn me_status(app: &App, token: &str) -> StatusCode {
    call(app, "GET", "/api/v3/auth/me", token, Value::Null).await
}
async fn epoch(app: &App, user: &str) -> i64 {
    app.store
        .accounts_repository()
        .auth_epoch(user)
        .await
        .unwrap()
        .unwrap()
}

#[tokio::test]
async fn each_identity_change_ends_a_remembered_identity_on_the_next_request() {
    let (_root, app) = fixture().await;
    // A real hash: the username change below needs the current password.
    let words = concat!("epoch", "-member-words");
    let hash = webagent_accounts::hash_password(words.into())
        .await
        .unwrap();
    let member = app
        .store
        .create_user_account("epoch-member", &hash)
        .await
        .unwrap()["user_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let tier = app.store.full_user_tier().await;
    app.store
        .update_account_access(&member, 1, crate::access::AccountStatus::Active, tier)
        .await
        .unwrap();
    let revision = |app: App, member: String| async move {
        app.store.account_by_id(&member).await.unwrap().unwrap()["access_revision"]
            .as_u64()
            .unwrap()
    };
    // `first` is the remembered sign-in; every change is made elsewhere (`second`, the
    // administrator's routes or the store), then `first` asks again.
    let first = sign_in_as(&app, &member).await;
    let second = sign_in_as(&app, &member).await;
    assert_eq!(me_status(&app, &first).await, StatusCode::OK);
    assert_eq!(
        remembered_epoch(&app, &first),
        Some(epoch(&app, &member).await)
    );
    // Unchanged records: the remembered identity is used again, not rebuilt.
    assert_eq!(me_status(&app, &first).await, StatusCode::OK);

    // Username change from the second sign-in.
    let before = epoch(&app, &member).await;
    assert_eq!(
        call(
            &app,
            "PUT",
            "/api/v3/auth/profile",
            &second,
            json!({"username":"epoch-renamed","display_name":"Renamed",
                "current_password": words}),
        )
        .await,
        StatusCode::OK
    );
    assert!(epoch(&app, &member).await > before);
    assert_eq!(me_status(&app, &first).await, StatusCode::OK);
    assert_eq!(
        remembered_epoch(&app, &first),
        Some(epoch(&app, &member).await),
        "username change"
    );

    // Tier edit: every member of the tier moves.
    let mut edited = app.store.entitlement_tier(tier).await.unwrap().unwrap();
    let tier_revision = edited.revision;
    edited.max_sessions -= 1;
    let before = epoch(&app, &member).await;
    app.store
        .save_entitlement_tier(edited, tier_revision)
        .await
        .unwrap();
    assert!(epoch(&app, &member).await > before, "tier edit");
    assert_eq!(me_status(&app, &first).await, StatusCode::OK);
    assert_eq!(
        remembered_epoch(&app, &first),
        Some(epoch(&app, &member).await)
    );

    // Role and tier change (administrator's access update).
    let current = revision(app.clone(), member.clone()).await;
    app.store
        .update_account_access(
            &member,
            current,
            crate::access::AccountStatus::Active,
            crate::access::ADMINISTRATOR_TIER,
        )
        .await
        .unwrap();
    assert_eq!(me_status(&app, &first).await, StatusCode::OK);
    assert_eq!(
        remembered_epoch(&app, &first),
        Some(epoch(&app, &member).await),
        "role change"
    );

    // Disabling the account ends both sign-ins on their next request.
    let current = revision(app.clone(), member.clone()).await;
    app.store
        .update_account_access(
            &member,
            current,
            crate::access::AccountStatus::Disabled,
            crate::access::ADMINISTRATOR_TIER,
        )
        .await
        .unwrap();
    assert_eq!(me_status(&app, &first).await, StatusCode::UNAUTHORIZED);
    assert_eq!(remembered_epoch(&app, &first), None);
    let current = revision(app.clone(), member.clone()).await;
    app.store
        .update_account_access(&member, current, crate::access::AccountStatus::Active, tier)
        .await
        .unwrap();

    // Revoking one sign-in from another.
    let first = sign_in_as(&app, &member).await;
    let second = sign_in_as(&app, &member).await;
    assert_eq!(me_status(&app, &first).await, StatusCode::OK);
    let first_id = app
        .store
        .account_doc(&format!("auth:{}", digest(&json!(first))))
        .await
        .unwrap()
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        call(
            &app,
            "DELETE",
            &format!("/api/v3/auth/sessions/{first_id}"),
            &second,
            Value::Null,
        )
        .await,
        StatusCode::OK
    );
    assert_eq!(me_status(&app, &first).await, StatusCode::UNAUTHORIZED);

    // Signing out ends that sign-in only.
    let first = sign_in_as(&app, &member).await;
    assert_eq!(me_status(&app, &first).await, StatusCode::OK);
    assert_eq!(me_status(&app, &second).await, StatusCode::OK);
    assert_eq!(
        call(&app, "POST", "/api/v3/auth/logout", &first, Value::Null).await,
        StatusCode::OK
    );
    assert_eq!(me_status(&app, &first).await, StatusCode::UNAUTHORIZED);
    assert_eq!(me_status(&app, &second).await, StatusCode::OK);

    // A password change elsewhere ends every older sign-in (new account generation).
    let first = sign_in_as(&app, &member).await;
    assert_eq!(me_status(&app, &first).await, StatusCode::OK);
    let generation = app.store.account_by_id(&member).await.unwrap().unwrap()["generation"]
        .as_str()
        .unwrap()
        .to_owned();
    app.store
        .accounts_repository()
        .replace_user_password(
            &member,
            &generation,
            "replacement-hash-placeholder",
            "rotated",
        )
        .await
        .unwrap();
    assert_eq!(me_status(&app, &first).await, StatusCode::UNAUTHORIZED);
    assert_eq!(me_status(&app, &second).await, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn each_credential_kind_has_its_refused_and_allowed_side() {
    let (_root, app) = fixture().await;
    let generation = app.store.account_by_id("admin").await.unwrap().unwrap()["generation"]
        .as_str()
        .unwrap()
        .to_owned();
    // A person: the administrator's own sign-in reaches admin routes and may change things.
    let person = sign_in_as(&app, "admin").await;
    assert_eq!(
        call(&app, "GET", "/api/v3/status", &person, Value::Null).await,
        StatusCode::OK
    );
    assert_eq!(
        call(
            &app,
            "PUT",
            "/api/v3/auth/session-policy",
            &person,
            json!({"days":7})
        )
        .await,
        StatusCode::OK
    );
    // An agent's browser signed in as the same administrator: reads only, never admin routes.
    let issued = app
        .store
        .accounts_repository()
        .issue_trusted_browser_session(
            "admin",
            &generation,
            now(),
            "Browser Control signed-in browser",
            600,
            webagent_accounts::AgentBrowserBinding {
                agent_id: "shared_default",
                allowed_session_ids: &["s1".to_owned()],
            },
        )
        .await
        .unwrap();
    let browser = |method: &'static str, uri: &'static str, body: Value| {
        let app = app.clone();
        let token = issued.token.clone();
        let csrf = issued.csrf.clone();
        async move {
            router(app)
                .oneshot(
                    Request::builder()
                        .method(method)
                        .uri(uri)
                        .header("cookie", format!("v3_session={token}"))
                        .header("x-csrf-token", csrf)
                        .header("content-type", "application/json")
                        .body(Body::from(body.to_string()))
                        .unwrap(),
                )
                .await
                .unwrap()
                .status()
        }
    };
    assert_eq!(
        browser("GET", "/api/v3/auth/me", Value::Null).await,
        StatusCode::OK
    );
    assert_eq!(
        browser("GET", "/api/v3/sessions", Value::Null).await,
        StatusCode::OK
    );
    for (method, uri) in [
        ("PUT", "/api/v3/auth/session-policy"),
        ("POST", "/api/v3/sessions"),
        ("POST", "/api/v3/approvals/a/decision"),
        ("PUT", "/api/v3/auth/profile"),
    ] {
        assert_eq!(
            browser(method, uri, json!({"days":7})).await,
            StatusCode::FORBIDDEN,
            "{method} {uri}"
        );
    }
    assert_eq!(
        browser("GET", "/api/v3/status", Value::Null).await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        browser("GET", "/api/v3/admin/events", Value::Null).await,
        StatusCode::FORBIDDEN
    );
    // It reads only routes marked readable (credential_routes.rs): never stored sign-ins or
    // credentials, though the same person's own sign-in reads them.
    for uri in [
        "/api/v3/auth/sessions",
        "/api/v3/browser/sites",
        "/api/v3/browser/devices",
    ] {
        assert_eq!(
            browser("GET", uri, Value::Null).await,
            StatusCode::FORBIDDEN,
            "{uri}"
        );
        assert_eq!(
            call(&app, "GET", uri, &person, Value::Null).await,
            StatusCode::OK,
            "{uri}"
        );
    }
    // A sign-in made before records had a kind is recognised by its label.
    let legacy = crate::runtime_tests::new_cookie();
    app.store
        .put_account_doc(
            &format!("auth:{}", digest(&json!(legacy))),
            &json!({"id":uuid(),"user_id":"admin","csrf":"fixture-csrf","generation":generation,
                "user_agent":"Browser Control signed-in browser","expires":now()+3600}),
        )
        .await
        .unwrap();
    assert_eq!(
        call(&app, "GET", "/api/v3/status", &legacy, Value::Null).await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call(&app, "POST", "/api/v3/sessions", &legacy, json!({})).await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call(&app, "GET", "/api/v3/auth/me", &legacy, Value::Null).await,
        StatusCode::OK
    );
}

/// A browser that checks its own draft reads the administrator pages and its own conversation
/// while its run is going; it changes nothing and reads no keys or approvals.
#[tokio::test]
async fn a_draft_check_reads_pages_and_changes_nothing() {
    let (_root, app) = fixture().await;
    let admin = app.store.account_by_id("admin").await.unwrap().unwrap();
    let generation = admin["generation"].as_str().unwrap();
    let run = "0d0d0d0d-bbbb-4ccc-8ddd-eeeeeeeeeeee";
    let own = "0c0c0c0c-bbbb-4ccc-8ddd-eeeeeeeeeeee";
    running_admin_run(&app, own, run).await;
    let signed = app
        .store
        .accounts_repository()
        .issue_draft_browser_session(
            "admin",
            generation,
            now(),
            600,
            webagent_accounts::AgentBrowserBinding {
                agent_id: "shared_default",
                allowed_session_ids: &[own.to_owned()],
            },
            run,
        )
        .await
        .unwrap();
    for uri in [
        "/api/v3/status",
        "/api/v3/sessions",
        "/api/v3/admin/access/tiers",
    ] {
        let (status, body) = persona_call(&app, "GET", uri, &signed, Value::Null).await;
        assert_eq!(status, StatusCode::OK, "{uri} {body}");
    }
    for (method, uri) in [
        ("GET", "/api/v3/auth/sessions"),
        ("GET", "/api/v3/browser/sites"),
        ("GET", "/api/v3/admin/host/requests"),
        ("GET", "/api/v3/sessions/search"),
        ("GET", "/api/v3/sessions/someone-elses/events"),
        ("PUT", "/api/v3/auth/session-policy"),
        ("POST", "/api/v3/sessions"),
        ("POST", "/api/v3/admin/live-preview"),
        ("PUT", "/api/v3/admin/access/registration"),
    ] {
        let (status, body) = persona_call(&app, method, uri, &signed, json!({"days":7})).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {uri} {body}");
    }
    end_admin_run(&app, run).await;
    let (status, _) = persona_call(&app, "GET", "/api/v3/status", &signed, Value::Null).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

/// One request with an explicit sign-in cookie and CSRF token; returns status and JSON body.
async fn persona_call(
    app: &App,
    method: &str,
    uri: &str,
    session: &webagent_accounts::IssuedSession,
    body: Value,
) -> (StatusCode, Value) {
    let response = router(app.clone())
        .oneshot(
            Request::builder()
                .method(method)
                .uri(uri)
                .header("cookie", format!("v3_session={}", session.token))
                .header("x-csrf-token", &session.csrf)
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

/// A running administrator run in session `sid`, as `test_login` requires.
async fn running_admin_run(app: &App, sid: &str, run: &str) {
    let admin = app.store.for_user("admin").await.unwrap();
    sqlx::query("INSERT INTO run_index(id,session_id,status,updated_at) VALUES(?,?,'running',1)")
        .bind(run)
        .bind(sid)
        .execute(&admin.pool)
        .await
        .unwrap();
}

async fn end_admin_run(app: &App, run: &str) {
    let admin = app.store.for_user("admin").await.unwrap();
    sqlx::query("UPDATE run_index SET status='completed' WHERE id=?")
        .bind(run)
        .execute(&admin.pool)
        .await
        .unwrap();
}

const PERSONA_SID: &str = "11111111-2222-4333-8444-555555555555";
const PERSONA_RUN: &str = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee";

#[tokio::test]
async fn a_test_persona_acts_as_its_tier_only_while_its_run_lasts() {
    let (_root, app) = fixture().await;
    running_admin_run(&app, PERSONA_SID, PERSONA_RUN).await;
    let issue = |user: &'static str| {
        let app = app.clone();
        async move {
            app.store
                .accounts_repository()
                .issue_test_persona_session(
                    user,
                    now(),
                    600,
                    webagent_accounts::TestPersonaBinding {
                        creator_user_id: "admin",
                        creator_session_id: PERSONA_SID,
                        creator_run_id: PERSONA_RUN,
                    },
                )
                .await
        }
    };
    let persona = issue("test_free").await.unwrap();
    // Allowed: the test account's own identity and settings.
    let (status, me) = persona_call(&app, "GET", "/api/v3/auth/me", &persona, Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(me["user_id"], "test_free");
    let (status, _) = persona_call(
        &app,
        "PUT",
        "/api/v3/auth/profile",
        &persona,
        json!({"username":"test-free","display_name":"Free tester"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    // Refused: administrator routes and another account's conversation.
    let (status, _) = persona_call(
        &app,
        "GET",
        "/api/v3/admin/access/accounts",
        &persona,
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let admin = app.store.for_user("admin").await.unwrap();
    admin
        .put(
            "session:persona-private",
            &json!({"id":"persona-private","agent_id":"shared_default","status":"active"}),
        )
        .await
        .unwrap();
    app.store
        .register_shared_session("admin", "persona-private", "shared_default")
        .await
        .unwrap();
    let (status, _) = persona_call(
        &app,
        "GET",
        "/api/v3/sessions/persona-private",
        &persona,
        Value::Null,
    )
    .await;
    assert!(!status.is_success(), "{status}");
    // The run ends: so does the sign-in, on its next request.
    end_admin_run(&app, PERSONA_RUN).await;
    let (status, _) = persona_call(&app, "GET", "/api/v3/auth/me", &persona, Value::Null).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    // A test account through an ordinary sign-in is refused; a person cannot get the kind.
    let ordinary = sign_in_as(&app, "test_free").await;
    assert_eq!(me_status(&app, &ordinary).await, StatusCode::UNAUTHORIZED);
    assert!(issue("admin").await.is_err());
}

#[tokio::test]
async fn test_login_signs_the_browser_in_without_showing_the_cookie() {
    let (_root, app) = fixture().await;
    // Refused outside a running turn of the caller's own chat.
    let outside =
        crate::browser::test_persona_sign_in(&app, "admin", PERSONA_SID, PERSONA_RUN, "free")
            .await
            .unwrap_err();
    assert!(outside.to_string().contains("own chat"));
    running_admin_run(&app, PERSONA_SID, PERSONA_RUN).await;
    for (tier, refusal) in [
        ("administrator", "administrator"),
        ("gold", "Unknown account tier"),
    ] {
        let error =
            crate::browser::test_persona_sign_in(&app, "admin", PERSONA_SID, PERSONA_RUN, tier)
                .await
                .unwrap_err();
        assert!(error.to_string().contains(refusal), "{tier}: {error}");
    }
    let output =
        crate::browser::test_persona_sign_in(&app, "admin", PERSONA_SID, PERSONA_RUN, "free")
            .await
            .unwrap();
    assert_eq!(output["user_id"], "test_free");
    assert_eq!(output["signed_in_as"], "test-free");
    // The test account owns its own test agent, and a repeat sign-in reuses it.
    let agent = output["test_agent_id"].as_str().unwrap().to_owned();
    let owner: String = sqlx::query_scalar("SELECT owner_id FROM agent_directory WHERE id=?")
        .bind(&agent)
        .fetch_one(&app.store.app_pool)
        .await
        .unwrap();
    assert_eq!(owner, "test_free");
    let again =
        crate::browser::test_persona_sign_in(&app, "admin", PERSONA_SID, PERSONA_RUN, "free")
            .await
            .unwrap();
    assert_eq!(again["test_agent_id"], agent.as_str());
    let record = app
        .store
        .get(&format!("test_persona_browser:{PERSONA_SID}"))
        .await
        .unwrap()
        .unwrap();
    let cookie = record["cookie"].as_str().unwrap().to_owned();
    assert!(!output.to_string().contains(&cookie));
    // The sign-in works, as the test account, and only through this record's cookie.
    let doc = app
        .store
        .accounts_repository()
        .inspect_session(&cookie, now())
        .await
        .unwrap()
        .unwrap()
        .finish()
        .unwrap()
        .document;
    assert_eq!(doc["kind"], "test_persona");
    assert_eq!(doc["creator_run_id"], PERSONA_RUN);
    // No event payload carries the cookie.
    let events = app.store.events("", 0).await.unwrap();
    assert!(!serde_json::to_string(&events).unwrap().contains(&cookie));
    // A repeat replaces the earlier sign-in, which ends at once.
    let again =
        crate::browser::test_persona_sign_in(&app, "admin", PERSONA_SID, PERSONA_RUN, "free")
            .await
            .unwrap();
    assert!(!again.to_string().contains(&cookie));
    assert!(app
        .store
        .accounts_repository()
        .inspect_session(&cookie, now())
        .await
        .unwrap()
        .is_none());
    // The anonymous tier: a fresh flagged guest each time.
    let visitor =
        crate::browser::test_persona_sign_in(&app, "admin", PERSONA_SID, PERSONA_RUN, "anonymous")
            .await
            .unwrap();
    let id = visitor["user_id"].as_str().unwrap();
    assert_eq!(visitor["tier"], "anonymous");
    assert!(app
        .store
        .accounts_repository()
        .is_test_account_id(id)
        .await
        .unwrap());
}

/// A session record and one chat message at `at` (Unix seconds) in `store`.
async fn aged_session(store: &crate::store::Store, sid: &str, at: i64) {
    store
        .put(
            &format!("session:{sid}"),
            &json!({"id":sid,"agent_id":"shared_default","status":"active","metadata_revision":1,"created_at":at}),
        )
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO chat(id,session_id,run_id,role,content,created_at) VALUES(?,?,'r','user',?,?)",
    )
    .bind(uuid())
    .bind(sid)
    .bind(store.seal(&json!("hello")).unwrap())
    .bind(at)
    .execute(&store.pool)
    .await
    .unwrap();
}

#[tokio::test]
async fn test_accounts_lose_chats_idle_past_retention_and_people_keep_theirs() {
    let (_root, app) = fixture().await;
    let day = 86_400;
    let at = now() as i64;
    let tester = app.store.for_user("test_free").await.unwrap();
    aged_session(&tester, "retention-old", at - 8 * day).await;
    aged_session(&tester, "retention-new", at - day).await;
    let member = app
        .store
        .create_user_account("retention-member", "fixture-long-password-hash")
        .await
        .unwrap();
    let member = member["user_id"].as_str().unwrap().to_owned();
    let person = app.store.for_user(&member).await.unwrap();
    aged_session(&person, "retention-person", at - 30 * day).await;
    tester.trim_history_when_due().await.unwrap();
    person.trim_history_when_due().await.unwrap();
    let gone = tester.get("session:retention-old").await.unwrap();
    assert!(gone.is_none() || gone.unwrap()["status"] == "deleted");
    assert_eq!(
        tester.get("session:retention-new").await.unwrap().unwrap()["status"],
        "active"
    );
    assert_eq!(
        person
            .get("session:retention-person")
            .await
            .unwrap()
            .unwrap()["status"],
        "active"
    );
}

/// R2 wiring: an address verified from one sign-in raises `auth_epoch`; another sign-in of the
/// same account is rebuilt at the new epoch on its next request and still allowed. The public
/// verify route answers one refusal text.
#[tokio::test]
async fn verified_address_keeps_other_sign_ins_and_links_refuse_with_one_text() {
    let (_root, app) = crate::runtime_tests::fixture().await;
    let account = app
        .store
        .create_user_account("mailverify", "fixture-long-password-hash")
        .await
        .unwrap();
    let id = account["user_id"].as_str().unwrap().to_owned();
    app.store
        .update_account_access(&id, 1, crate::access::AccountStatus::Active, "free")
        .await
        .unwrap();
    let generation = app.store.account_by_id(&id).await.unwrap().unwrap()["generation"].clone();
    let mut cookies = Vec::new();
    for _ in 0..2 {
        let token = crate::runtime_tests::new_cookie();
        app.store
            .put_account_doc(
                &format!("auth:{}", digest(&json!(token))),
                &json!({"user_id":id,"csrf":"fixture","expires":now()+3600,"generation":generation}),
            )
            .await
            .unwrap();
        cookies.push(format!("v3_session={token}"));
    }
    let get = |cookie: String, uri: &'static str| {
        let app = app.clone();
        async move {
            let response = router(app)
                .oneshot(
                    Request::builder()
                        .uri(uri)
                        .header("cookie", cookie)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            let status = response.status();
            let body = axum::body::to_bytes(response.into_body(), 65_536)
                .await
                .unwrap();
            (
                status,
                serde_json::from_slice::<Value>(&body).unwrap_or(Value::Null),
            )
        }
    };
    assert_eq!(
        get(cookies[0].clone(), "/api/v3/auth/me").await.0,
        StatusCode::OK
    );
    let mut settings: Value =
        serde_json::from_slice(include_bytes!("../../../config/notifications/mail.json")).unwrap();
    settings["smtp"]["host"] = json!("smtp.example.com");
    settings["smtp"]["username"] = json!("sender");
    settings["smtp"]["from_address"] = json!("noreply@example.com");
    settings["app_url"] = json!("https://app.example.com");
    // The live file's limits may be changed on the server; tests use fixed ones.
    settings["limits"] = serde_json::json!({"per_minute": 30, "per_day": 500, "per_address_per_hour": 3,
            "per_address_per_day": 6, "verification_per_account_per_hour": 3,
            "verification_per_account_per_day": 10});
    let settings =
        webagent_notifications::mail::Settings::parse(&serde_json::to_vec(&settings).unwrap())
            .unwrap();
    let repo = app.store.accounts_repository();
    let at = i64::try_from(now()).unwrap();
    // Asked from the first sign-in; the link is bound to it.
    let asking = webagent_accounts::session_key(cookies[0].trim_start_matches("v3_session="));
    repo.request_email_verification(&settings, &id, asking.as_deref(), "verify@example.com", at)
        .await
        .unwrap();
    repo.hand_over_mail(at).await.unwrap();
    let content: Vec<u8> =
        sqlx::query_scalar("SELECT content FROM mail_outbox WHERE kind='verify_email'")
            .fetch_one(&app.store.app_pool)
            .await
            .unwrap();
    let body = app.store.unseal(&content).unwrap()["body"]
        .as_str()
        .unwrap()
        .to_owned();
    let token = body
        .split("#verify=")
        .nth(1)
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap();
    let before = repo.auth_epoch(&id).await.unwrap().unwrap();
    // The change is made from the second sign-in's account (any sign-in may open the link).
    assert!(repo.verify_email(&settings, token, at + 1).await.unwrap());
    assert_eq!(repo.auth_epoch(&id).await.unwrap().unwrap(), before + 1);
    // The first sign-in's next request is rebuilt at the new epoch and still allowed.
    let (status, view) = get(cookies[0].clone(), "/api/v3/auth/email").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(view["email"], "verify@example.com");
    assert_eq!(
        get(cookies[1].clone(), "/api/v3/auth/me").await.0,
        StatusCode::OK
    );
    // A used link and a junk one get the same refusal through the public route.
    for sent in [token.to_owned(), "junk".to_owned()] {
        let response = router(app.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v3/auth/email/verify")
                    .header("content-type", "application/json")
                    .body(Body::from(json!({ "token": sent }).to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let body = axum::body::to_bytes(response.into_body(), 4096)
            .await
            .unwrap();
        let body: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["error"], webagent_accounts::email::LINK_REFUSED);
    }
}

/// R3: the host recovery command gives the administrator a new password and a new
/// generation: an earlier administrator sign-in is refused, the new password signs in.
#[tokio::test]
async fn recovery_command_replaces_the_administrator_password_and_ends_sign_ins() {
    let (_root, app) = fixture_uninitialized().await;
    let first = concat!("first", "-secret");
    let next = concat!("recovered", "-words");
    setup_admin(
        State(app.clone()),
        None,
        HeaderMap::new(),
        Json(json!({"username":"operator","password":first})),
    )
    .await
    .unwrap();
    let old = login(
        State(app.clone()),
        None,
        HeaderMap::new(),
        Json(json!({"username":"operator","password":first})),
    )
    .await
    .unwrap();
    let cookie = old.headers().get("set-cookie").unwrap().to_str().unwrap();
    let cookie = cookie.split(';').next().unwrap().to_owned();
    assert!(
        crate::accounts::recover_admin_with(&app.store, "short".into())
            .await
            .is_err()
    );
    let username = crate::accounts::recover_admin_with(&app.store, next.into())
        .await
        .unwrap();
    // The printed line names the (possibly changed) username and nothing else of the account.
    assert_eq!(username, "operator");
    let line = crate::accounts::recovered_line(&username);
    assert!(line.contains("sign in as operator."));
    assert!(!line.contains(next) && !line.contains(first) && !line.contains("argon2"));
    let me = router(app.clone())
        .oneshot(
            Request::builder()
                .uri("/api/v3/auth/me")
                .header("cookie", cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(me.status(), StatusCode::UNAUTHORIZED);
    let wrong = login(
        State(app.clone()),
        None,
        HeaderMap::new(),
        Json(json!({"username":"operator","password":first})),
    )
    .await
    .unwrap_err();
    assert_eq!(wrong.0, StatusCode::UNAUTHORIZED);
    let valid = login(
        State(app.clone()),
        None,
        HeaderMap::new(),
        Json(json!({"username":"operator","password":next})),
    )
    .await
    .unwrap();
    assert_eq!(valid.status(), StatusCode::OK);
}
