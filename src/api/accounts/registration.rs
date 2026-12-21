//! Thin registration adapters; Access continues to own the shared policy writer and page decisions.
#[cfg(test)]
use crate::store::StoreRootExt;
use crate::account_management::AccountsHost;
use crate::*;
pub(crate) use access::configuration::{page_allowed, validate_configuration, validate_pages};
#[cfg(test)]
use webagent_access_host_storage::AccessPolicyStore;
use webagent_access_host_storage::AccessRepositoryStore;
#[cfg(test)]
use webagent_access_host_storage::AccountsInit;
pub(crate) async fn mode(app: &App) -> Result<String> {
    Ok(
        webagent_accounts::RegistrationMode::from_policy(&app.store.read_access_policy()?)?
            .access_mode_name()
            .into(),
    )
}
pub(crate) async fn access_mode(State(app): State<App>) -> Api {
    webagent_accounts::registration_api::access_mode(AccountsHost::of(&app))
        .await
        .map_err(Into::into)
}
pub(crate) async fn set_mode(
    State(app): State<App>,
    axum::Extension(identity): axum::Extension<Value>,
    Json(body): Json<Value>,
) -> Api {
    webagent_accounts::registration_api::set_mode(AccountsHost::of(&app), &identity, &body)
        .await
        .map_err(Into::into)
}
pub(crate) async fn register(
    State(app): State<App>,
    peer: Option<axum::Extension<axum::extract::ConnectInfo<std::net::SocketAddr>>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> std::result::Result<Response, ApiError> {
    webagent_accounts::registration_api::register(
        &app.store.accounts_repository(),
        AccountsHost::of(&app),
        &app.login_attempts,
        &headers,
        &body,
        app.secure,
        webagent_accounts::AdmissionContext {
            now: now(),
            client: crate::account_authentication::throttle_client(&app, peer, &headers)?,
        },
    )
    .await
    .map_err(Into::into)
}
/// The app's guest sign-in. The body names the agent the visitor is about to chat with
/// (`agent`, default the onboarding agent), whose guest rules a new guest is admitted under.
pub(crate) async fn guest_login(
    State(app): State<App>,
    peer: Option<axum::Extension<axum::extract::ConnectInfo<std::net::SocketAddr>>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> std::result::Result<Response, ApiError> {
    let agent = match &body["agent"] {
        Value::Null => "shared_default",
        Value::String(agent) if agent.len() <= 128 => agent.as_str(),
        _ => return Err(ApiError(StatusCode::BAD_REQUEST, "Invalid agent".into())),
    };
    let target = crate::api::embed::guest_target(&app, agent, true).await?;
    let (client, via_edge) = crate::account_authentication::throttle_source(&app, peer, &headers)?;
    webagent_accounts::registration_api::guest_login(
        &app.store.accounts_repository(),
        AccountsHost::of(&app),
        &app.login_attempts,
        &headers,
        app.secure,
        webagent_accounts::AdmissionContext { now: now(), client },
        via_edge,
        target,
    )
    .await
    .map_err(Into::into)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn policy_file_defaults_preserves_extensions_and_rejects_invalid_values() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        assert_eq!(
            app.store.read_access_policy().unwrap()["registration"],
            "restricted"
        );
        let path = app.store.access_policy_path();
        // Extension preservation is separate from the now-validated page-policy schema.
        std::fs::write(
            &path,
            br#"{"registration":"open","extension":{"future":"restricted"}}"#,
        )
        .unwrap();
        assert_eq!(mode(&app).await.unwrap(), "public_registered");
        app.store.set_registration_policy("restricted").unwrap();
        assert_eq!(
            app.store.read_access_policy().unwrap()["extension"]["future"],
            "restricted"
        );
        assert!(app.store.set_registration_policy("invalid").is_err());
        std::fs::write(&path, br#"{"registration":"invalid"}"#).unwrap();
        assert!(mode(&app).await.is_err());
        assert!(app.store.init_access_policy().await.is_err());
    }
    #[tokio::test]
    async fn policy_file_migrates_legacy_only_when_missing() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        app.store
            .put(
                "auth:registration_policy",
                &json!({"access_mode":"public_registered"}),
            )
            .await
            .unwrap();
        std::fs::remove_file(app.store.access_policy_path()).unwrap();
        app.store.init_access_policy().await.unwrap();
        assert_eq!(
            app.store.read_access_policy().unwrap()["registration"],
            "open"
        );
        app.store.set_registration_policy("restricted").unwrap();
        app.store.init_access_policy().await.unwrap();
        assert_eq!(mode(&app).await.unwrap(), "admin_approval");
    }
    #[tokio::test]
    async fn guest_cookie_rotates_and_policy_revokes_runtime_access() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        assert!(
            guest_login(State(app.clone()), None, HeaderMap::new(), Json(json!({})))
                .await
                .is_err()
        );
        app.store.set_registration_policy("open").unwrap();
        let response = guest_login(State(app.clone()), None, HeaderMap::new(), Json(json!({})))
            .await
            .unwrap();
        let cookie = response.headers()["set-cookie"]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned();
        let token = cookie.strip_prefix("v3_session=").unwrap();
        let old_key = format!("auth:{}", digest(&json!(token)));
        let doc = app.store.get(&old_key).await.unwrap().unwrap();
        let id = doc["user_id"].as_str().unwrap();
        let account = app.store.account_by_id(id).await.unwrap().unwrap();
        assert_eq!(account["role"], "guest");
        assert!(account["password_hash"].is_null());
        assert!(!access::Principal::from_account(&account)
            .unwrap()
            .administrator());
        // The onboarding agent admits signed-out visitors in open mode.
        assert!(app
            .store
            .live_access(id, "shared_default")
            .await
            .unwrap()
            .admitted());
        assert!(login(
            State(app.clone()),
            None,
            HeaderMap::new(),
            Json(json!({"username":id,"password":"anything"}))
        )
        .await
        .is_err());
        let mut headers = HeaderMap::new();
        headers.insert("cookie", HeaderValue::from_str(&cookie).unwrap());
        let rotated = guest_login(State(app.clone()), None, headers, Json(json!({})))
            .await
            .unwrap();
        let next = rotated.headers()["set-cookie"]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap();
        assert_ne!(next, cookie);
        assert!(app.store.get(&old_key).await.unwrap().is_none());
        let next_doc = app
            .store
            .get(&format!(
                "auth:{}",
                digest(&json!(next.strip_prefix("v3_session=").unwrap()))
            ))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(next_doc["user_id"], id);
        app.store.set_registration_policy("restricted").unwrap();
        assert!(app.store.live_access(id, "shared_default").await.is_err());
    }
    /// Accounts stored, guests included.
    async fn accounts(app: &App) -> i64 {
        sqlx::query_scalar("SELECT COUNT(*) FROM user_accounts")
            .fetch_one(&app.store.app_pool)
            .await
            .unwrap()
    }
    /// A guest sign-in from a browser without a guest, for `agent` with `browser`'s id cookie.
    async fn new_guest(
        app: &App,
        agent: Value,
        browser: Option<&str>,
    ) -> std::result::Result<Response, ApiError> {
        let mut headers = HeaderMap::new();
        if let Some(id) = browser {
            let cookie = HeaderValue::from_str(&format!("v3_browser={id}")).unwrap();
            headers.insert("cookie", cookie);
        }
        guest_login(
            State(app.clone()),
            None,
            headers,
            Json(json!({"agent":agent})),
        )
        .await
    }
    #[tokio::test]
    async fn app_guests_follow_their_agents_rules_and_refused_visitors_get_no_account() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        app.store.set_registration_policy("open").unwrap();
        // Guests no longer spend the daily sign-up cap: fill it first.
        let mut used = 0;
        while crate::request_limits::new_account_admitted(&app).await {
            used += 1;
            assert!(used < 1000, "the daily new-account cap never filled");
        }
        let before = accounts(&app).await;
        // An unknown agent takes no guests; a malformed one is refused outright.
        let refused = new_guest(&app, json!("no-such-agent"), None)
            .await
            .err()
            .unwrap();
        assert_eq!(refused.0, StatusCode::FORBIDDEN);
        let refused = new_guest(&app, json!(7), None).await.err().unwrap();
        assert_eq!(refused.0, StatusCode::BAD_REQUEST);
        assert_eq!(accounts(&app).await, before);
        // A new browser gets its id cookie with its guest; five guests a day per browser id.
        let first = new_guest(&app, Value::Null, None).await.unwrap();
        let cookies: Vec<_> = first.headers().get_all("set-cookie").iter().collect();
        let browser = cookies
            .iter()
            .find_map(|c| c.to_str().unwrap().strip_prefix("v3_browser="))
            .and_then(|c| c.split(';').next())
            .unwrap()
            .to_owned();
        assert!(webagent_accounts::valid_browser_id(&browser));
        for _ in 0..4 {
            new_guest(&app, json!("shared_default"), Some(&browser))
                .await
                .unwrap();
        }
        let refused = new_guest(&app, json!("shared_default"), Some(&browser))
            .await
            .err()
            .unwrap();
        assert_eq!(refused.0, StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(accounts(&app).await, before + 5);
        // The agent's own New guests per day applies to app visitors too: busy after 8.
        // (Saved as the widget settings page does: the agent's own setting lives there.)
        app.store
            .for_agent("shared_default")
            .await
            .unwrap()
            .put(
                "agent:shared_default:embed",
                &json!({"revision":1,"config":{"enabled":false,"guest_access":false,
                    "allowed_origins":[],"new_guests_per_day":8}}),
            )
            .await
            .unwrap();
        for _ in 0..3 {
            new_guest(&app, json!("shared_default"), None)
                .await
                .unwrap();
        }
        let busy = new_guest(&app, json!("shared_default"), None)
            .await
            .err()
            .unwrap();
        assert_eq!(busy.0, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(busy.1, "This agent is busy, try later");
        assert_eq!(accounts(&app).await, before + 8);
        // Member access closed to visitors: no guest for that agent.
        let store = app.store.for_agent("shared_default").await.unwrap();
        let raw: Vec<u8> = sqlx::query_scalar("SELECT metadata FROM agents WHERE id=?")
            .bind("shared_default")
            .fetch_one(&store.agent_pool)
            .await
            .unwrap();
        let mut metadata = store.unseal_agent(&raw).unwrap();
        metadata["member_access"]["visitor_access"] = json!(false);
        sqlx::query("UPDATE agents SET metadata=? WHERE id=?")
            .bind(store.seal_agent(&metadata).unwrap())
            .bind("shared_default")
            .execute(&store.agent_pool)
            .await
            .unwrap();
        let refused = new_guest(&app, Value::Null, None).await.err().unwrap();
        assert_eq!(refused.0, StatusCode::FORBIDDEN);
        assert_eq!(accounts(&app).await, before + 8);
    }
    #[tokio::test]
    async fn registration_defaults_pending_and_never_grants_admin() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let response=register(State(app.clone()), None,HeaderMap::new(),Json(json!({"username":"new@example.test","password":"fixture-password","display_name":"New person"}))).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert!(!response.headers().contains_key("set-cookie"));
        let account = app
            .store
            .account_by_username("new@example.test")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(account["status"], "pending");
        assert_eq!(account["role"], "user");
        assert_eq!(account["tier_id"], "free");
        assert!(register(
            State(app),
            None,
            HeaderMap::new(),
            Json(json!({"username":"new@example.test","password":"fixture-password"}))
        )
        .await
        .is_err());
    }
    /// The app is one website: its guest is the visitor's guest for every agent chatted with in
    /// the app, and signing up keeps that one id.
    #[tokio::test]
    async fn an_app_guest_is_one_guest_for_every_agent_and_sign_up_keeps_its_id() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        app.store.set_registration_policy("open").unwrap();
        crate::runtime_tests::admin_agent(&app, "app-agent").await;
        let cookie_of = |response: &Response| {
            response.headers()["set-cookie"]
                .to_str()
                .unwrap()
                .split(';')
                .next()
                .unwrap()
                .to_owned()
        };
        let user_of = |response: Response| async move {
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            serde_json::from_slice::<Value>(&body).unwrap()["user_id"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        let first = new_guest(&app, json!("shared_default"), None)
            .await
            .unwrap();
        let cookie = cookie_of(&first);
        let guest = user_of(first).await;
        let before = accounts(&app).await;
        let mut headers = HeaderMap::new();
        headers.insert("cookie", HeaderValue::from_str(&cookie).unwrap());
        let again = guest_login(
            State(app.clone()),
            None,
            headers,
            Json(json!({"agent":"app-agent"})),
        )
        .await
        .unwrap();
        let cookie = cookie_of(&again);
        assert_eq!(user_of(again).await, guest);
        assert_eq!(accounts(&app).await, before);
        let mut headers = HeaderMap::new();
        headers.insert("cookie", HeaderValue::from_str(&cookie).unwrap());
        let _ = register(
            State(app.clone()),
            None,
            headers,
            Json(json!({"username":"site-visitor","password":"fixture-password"})),
        )
        .await
        .unwrap();
        let account = app
            .store
            .account_by_username("site-visitor")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(account["user_id"], guest.as_str());
        assert_eq!(account["role"], "user");
        assert_eq!(accounts(&app).await, before);
    }
    #[tokio::test]
    async fn public_signup_uses_regular_cookie_and_joins_the_onboarding_agent() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        app.store.set_registration_policy("open").unwrap();
        let response = register(
            State(app.clone()),
            None,
            HeaderMap::new(),
            Json(json!({"username":"second","password":"fixture-password"})),
        )
        .await
        .unwrap();
        assert!(response.headers()["set-cookie"]
            .to_str()
            .unwrap()
            .contains("HttpOnly"));
        let account = app
            .store
            .account_by_username("second")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(account["status"], "active");
        // Every app login joins the onboarding agent as a member.
        assert!(app
            .store
            .live_access(account["user_id"].as_str().unwrap(), "shared_default")
            .await
            .unwrap()
            .admitted());
    }
}

#[cfg(test)]
mod advanced_policy_tests {
    use super::*;
    #[tokio::test]
    async fn policy_cas_and_file_tiers_preserve_extensions() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let before = app.store.read_access_policy().unwrap();
        let revision = before["revision"].as_u64().unwrap();
        app.store
            .set_registration_policy_revision("open", Some(revision))
            .unwrap();
        assert!(app
            .store
            .set_registration_policy_revision("restricted", Some(revision))
            .is_err());
        assert_eq!(
            app.store
                .entitlement_tier("free")
                .await
                .unwrap()
                .unwrap()
                .id,
            "free"
        );
        let mut policy = app.store.read_access_policy().unwrap();
        policy["extension"] = json!({"future":true});
        app.store.write_access_policy(&policy).unwrap();
        app.store
            .save_page_policy(
                json!({"main":{"chat":"admin"}}),
                policy["revision"].as_u64().unwrap(),
            )
            .unwrap();
        let current = app.store.read_access_policy().unwrap();
        assert_eq!(current["extension"]["future"], true);
        let user = app
            .store
            .create_user_account("fixture-user", "long-hash-placeholder")
            .await
            .unwrap();
        app.store
            .update_account_access(
                user["user_id"].as_str().unwrap(),
                1,
                access::AccountStatus::Active,
                "free",
            )
            .await
            .unwrap();
        let account = app
            .store
            .account_by_id(user["user_id"].as_str().unwrap())
            .await
            .unwrap()
            .unwrap();
        assert!(!page_allowed(
            &current,
            "main",
            "chat",
            &access::Principal::from_account(&account).unwrap()
        ));
        assert!(validate_pages(&json!({"main":{"chat":"invalid"}})).is_err());
    }
    #[tokio::test]
    async fn file_edits_change_live_access_fingerprint() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let before = app
            .store
            .live_access("admin", "shared_default")
            .await
            .unwrap();
        let mut policy = app.store.read_access_policy().unwrap();
        policy["extension"] = json!("changed");
        app.store.write_access_policy(&policy).unwrap();
        let after = app
            .store
            .live_access("admin", "shared_default")
            .await
            .unwrap();
        assert_ne!(before.revision.policy, after.revision.policy);
    }
}
