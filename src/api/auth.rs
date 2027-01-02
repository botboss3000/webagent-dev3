//! Authentication middleware composes Accounts identity with live Access authorization.
use super::{
    access, json, now, phase3_api, registration, Api, ApiError, App, HashMap, HeaderMap,
    HeaderValue, Json, Next, Request, Response, State, StatusCode, Value,
};
pub(crate) use crate::account_authentication::{
    auth_passkey_register_finish, auth_passkey_register_options, auth_passkey_remove,
    auth_passkey_rename, auth_passkeys, auth_reauth, auth_reauth_passkey_options,
    auth_recovery_codes, auth_second_factors, auth_totp_disable, auth_totp_enable, auth_totp_setup,
    change_password, email_remove, email_request, email_resend, email_verify, email_view,
    list_auth_sessions, login, login_second_factor, login_second_factor_passkey_options, logout,
    me, me_at, passkey_login_finish, passkey_login_options, password_reset, password_reset_confirm,
    revoke_auth_session, session_policy, setup_admin, setup_status, sign_out_unopened,
    update_profile, update_session_policy, update_time_zone,
};
use axum::response::IntoResponse;
use std::sync::Arc;
use webagent_access_host_storage::AccessRepositoryStore;
pub(crate) use webagent_accounts::message_api_token_hash;
use webagent_accounts_host::group_accounts::{GroupAccounts, REQUEST_GROUP};
use webagent_accounts_host::AccountsStore;
pub(crate) fn message_api_authorized(expected: Option<&[u8; 32]>, headers: &HeaderMap) -> bool {
    webagent_accounts::message_api_authorized(
        expected,
        headers
            .get("authorization")
            .and_then(|value| value.to_str().ok()),
    )
}
pub(crate) async fn message_api_auth(
    State(app): State<App>,
    mut request: Request,
    next: Next,
) -> Response {
    if !message_api_authorized(app.message_api_token_hash.as_ref(), request.headers()) {
        return ApiError(
            StatusCode::UNAUTHORIZED,
            "Messaging API authentication required".into(),
        )
        .into_response();
    }
    let account = app.store.account_by_id("admin").await.ok().flatten();
    let identity = account.as_ref().and_then(|account| {
        let principal = access::Principal::from_account(account).ok()?;
        (principal.active() && principal.administrator() && account["is_approved"] == true).then(
            || {
                Arc::new(access::identity::Identity {
                    principal,
                    username: account["username"].as_str().unwrap_or_default().to_owned(),
                    generation: account["generation"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned(),
                    auth_epoch: None,
                    kind: access::identity::CredentialKind::MessagingBearer,
                    credential_key: String::new(),
                    credential_record: Vec::new(),
                    agent_id: None,
                })
            },
        )
    });
    let Some(identity) = identity else {
        return ApiError(StatusCode::UNAUTHORIZED, "Messaging API unavailable".into())
            .into_response();
    };
    let mut caller = app.clone();
    caller.identity = Some(identity);
    caller.store = match app.store.for_user("admin").await {
        Ok(store) => store,
        Err(_) => {
            return ApiError(StatusCode::UNAUTHORIZED, "Messaging API unavailable".into())
                .into_response()
        }
    };
    request.extensions_mut().insert(caller);
    // Only the administrator uses the messaging API.
    webagent_issue_reporting::system::note_account("admin", true);
    let mut response = next.run(request).await;
    response
        .headers_mut()
        .insert("cache-control", HeaderValue::from_static("no-store"));
    response
}
pub(crate) async fn auth(State(app): State<App>, mut request: Request, next: Next) -> Response {
    let method = request.method().clone();
    let path = request.uri().path().to_owned();
    let headers = request.headers().clone();
    if let Some(identity) =
        super::notifications::bearer_identity(&app, &method, &path, &headers).await
    {
        request.extensions_mut().insert(app.clone());
        request.extensions_mut().insert(identity);
        return next.run(request).await;
    }
    if request.headers().contains_key("authorization") {
        // The page behind an outside agent's link, or the website widget.
        let signed = if webagent_outside_agents_host::from_page(&headers) {
            let open = super::credential_routes::page_may(
                &method,
                request
                    .extensions()
                    .get::<axum::extract::MatchedPath>()
                    .map(|matched| matched.as_str()),
            );
            webagent_outside_agents_host::page_bearer(&app, &mut request, open).await
        } else {
            super::embed::bearer(&app, &mut request).await
        };
        if let Err(error) = signed {
            return error.into_response();
        }
        // Embedded chat visitors send messages too: they share the per-user caps.
        let user = request
            .extensions()
            .get::<Value>()
            .and_then(|doc| doc["_user_id"].as_str())
            .unwrap_or("")
            .to_owned();
        if let Some(refused) = crate::request_limits::signed_in(&app, &user, &method, &path).await {
            return refused;
        }
        return next.run(request).await;
    }

    let token = webagent_accounts::session_token(&headers);
    let at = now();
    let known = match webagent_accounts::session_key(token) {
        Some(key) => remembered(&app, token, &key, at).await,
        None => None,
    };
    // A sign-in confirmed unchanged this request, or one read and checked in full.
    let (principal, signed) = match known {
        Some(known) => (known.identity.principal.clone(), Some(known)),
        None => {
            let found = async {
                let accounts = GroupAccounts::of_cookie(&app.store, token).await?;
                accounts.repository().inspect_session(token, at).await
            };
            let candidate = match found.await {
                Ok(Some(candidate)) => candidate,
                // Only an absent or invalid token is "sign in required". A storage failure (a
                // busy account database, an I/O error) is retryable and must not read as a
                // sign-in failure; the ApiError mapping answers 503 with a retry hint.
                Ok(None) => {
                    return ApiError(StatusCode::UNAUTHORIZED, "Sign in required".into())
                        .into_response()
                }
                Err(error) => {
                    let leaves = method == "POST" && path.ends_with("/auth/logout");
                    if leaves {
                        if let Some(left) = sign_out_unopened(&app, &headers, &error).await {
                            return left;
                        }
                    }
                    return ApiError::from(error).into_response();
                }
            };
            let principal = match access::Principal::from_account(candidate.account_state()) {
                Ok(principal) if principal.active() => principal,
                _ => {
                    return ApiError(StatusCode::UNAUTHORIZED, "Sign in required".into())
                        .into_response()
                }
            };
            let epoch = candidate.auth_epoch();
            let record = candidate.record().to_vec();
            let signed = candidate
                .finish()
                .map(|session| remember(&app, session, record, principal.clone(), epoch, at));
            (principal, signed)
        }
    };
    if principal.role == access::Role::Guest
        && registration::mode(&app).await.unwrap_or_default() != "public_registered"
    {
        return ApiError(
            StatusCode::UNAUTHORIZED,
            "Guest access is not enabled".into(),
        )
        .into_response();
    }
    if let Some(page) = access::configuration::main_page_for_request(request.uri().path()) {
        if !app.store.read_access_policy().ok().is_some_and(|policy| {
            access::configuration::page_allowed(&policy, "main", page, &principal)
        }) {
            return ApiError(StatusCode::FORBIDDEN, "Page access denied".into()).into_response();
        }
    }
    let Some(signed) = signed else {
        return ApiError(StatusCode::UNAUTHORIZED, "Sign in required".into()).into_response();
    };
    let identity = signed.identity.clone();
    let user_id = identity.user_id().to_owned();
    let mut doc = signed.document.clone();
    if !webagent_accounts::valid_csrf(
        method.as_str(),
        doc["csrf"].as_str().unwrap_or(""),
        headers
            .get("x-csrf-token")
            .and_then(|value| value.to_str().ok()),
    ) {
        return ApiError(StatusCode::FORBIDDEN, "Invalid request token".into()).into_response();
    }
    if !matches!(method.as_str(), "GET" | "HEAD" | "OPTIONS")
        && !webagent_accounts::valid_origin(
            headers.get("origin").and_then(|value| value.to_str().ok()),
            headers
                .get("host")
                .and_then(|value| value.to_str().ok())
                .unwrap_or(""),
            app.secure,
        )
    {
        return ApiError(StatusCode::FORBIDDEN, "Invalid request origin".into()).into_response();
    }
    // Rules of the credential kind, before any handler runs.
    if let Some(refused) = identity.kind.refuses_method(method.as_str()) {
        return ApiError(StatusCode::FORBIDDEN, refused.into()).into_response();
    }
    // An agent browser reads only the routes marked readable (credential_routes.rs).
    if identity.kind == access::identity::CredentialKind::AgentBrowser
        && !super::credential_routes::agent_browser_may_read(
            request
                .extensions()
                .get::<axum::extract::MatchedPath>()
                .map(|matched| matched.as_str()),
        )
    {
        return ApiError(
            StatusCode::FORBIDDEN,
            "This sign-in cannot read this page".into(),
        )
        .into_response();
    }
    // A browser checking its own draft also reads the administrator pages marked for it, only its
    // own conversation, and only while the run that opened the draft is going.
    if identity.kind == access::identity::CredentialKind::DraftBrowser {
        if !draft_live(&app, &user_id, &signed.document).await {
            return ApiError(StatusCode::UNAUTHORIZED, "Sign in required".into()).into_response();
        }
        let matched = request
            .extensions()
            .get::<axum::extract::MatchedPath>()
            .map(|matched| matched.as_str());
        if !super::credential_routes::draft_browser_may_read(
            matched,
            &path,
            &signed.document["allowed_session_ids"],
        ) {
            return ApiError(
                StatusCode::FORBIDDEN,
                "A draft check does not open this: it shows passwords, keys, approvals or another conversation".into(),
            )
            .into_response();
        }
    }
    // A test account only through its test sign-in, and that sign-in only while the
    // administrator run that made it is still going (checked on every request).
    if !identity.kind_matches_account()
        || (identity.kind == access::identity::CredentialKind::TestPersona
            && !test_persona_live(&app, &signed.document).await)
    {
        return ApiError(StatusCode::UNAUTHORIZED, "Sign in required".into()).into_response();
    }
    doc["_credential"] = json!(identity.kind.name());
    doc["_auth_key"] = json!(identity.credential_key);
    doc["_user_id"] = json!(user_id);
    if let Some(group) = webagent_accounts::groups::cookie_group(token) {
        doc[REQUEST_GROUP] = json!(group.as_str());
    }
    doc["_role"] = json!(identity.effective_role());
    doc["_tier_id"] = json!(principal.tier_id);
    doc["_access_revision"] = json!(principal.access_revision);
    let mut caller = app.clone();
    // This request read the account row (or its epoch) just now, so it still exists.
    caller.store = match app.store.for_identity(&identity).await {
        Ok(store) => store,
        Err(error) => return account_open_refusal(error),
    };
    caller.identity = Some(identity.clone());
    if let Some(refused) = crate::request_limits::signed_in(&app, &user_id, &method, &path).await {
        return refused;
    }
    // Whose failure this request's would be; it counts for an administrator, or an account
    // with Issue Reporting on (docs/issue-reporting.md). Kept in memory only.
    webagent_issue_reporting::system::note_account(&user_id, identity.principal.administrator());
    request.extensions_mut().insert(caller);
    request.extensions_mut().insert(identity);
    request.extensions_mut().insert(doc);
    let mutation = !matches!(
        *request.method(),
        axum::http::Method::GET | axum::http::Method::HEAD | axum::http::Method::OPTIONS
    );
    let mut response = next.run(request).await;
    if mutation && gives_work(&path) && response.status().is_success() {
        crate::wake::notify(&app).await;
    }
    if signed.identity.principal.role == access::Role::Guest && response.status().is_success() {
        roll_guest_sign_in(&app, &signed, token, &mut response).await;
    }
    response
}
/// Whether a write to `path` can leave the agent loop something to do. The browser on a person's
/// page sends every request of the websites it shows through `/browser/page/`, many a second.
fn gives_work(path: &str) -> bool {
    !path
        .strip_prefix("/api/v3")
        .unwrap_or(path)
        .starts_with("/browser/page/")
}
/// A guest stays signed in as long as its chats are kept, counted from its last use: at most
/// once a day a successful request moves its sign-in's end (and the cookie's) forward by the
/// length it was issued with (`docs/guest-accounts.md`, "Retention").
async fn roll_guest_sign_in(app: &App, signed: &Remembered, token: &str, response: &mut Response) {
    let renewed = async {
        let accounts = GroupAccounts::of_cookie(&app.store, token).await?;
        accounts
            .repository()
            .extend_rolling_session(
                &signed.identity.credential_key,
                &signed.identity.credential_record,
                &signed.document,
                now(),
            )
            .await
    };
    match renewed.await {
        Ok(Some(length)) => {
            let cookie = webagent_accounts::session_cookie(token, length, app.secure);
            if let Ok(value) = HeaderValue::from_str(&cookie) {
                response.headers_mut().append("set-cookie", value);
            }
        }
        Ok(None) => {}
        Err(error) => tracing::warn!(%error, "Guest sign-in not renewed"),
    }
}
/// Whether a test-persona sign-in's creating run is still going: one indexed status read in
/// the creator's store, no decryption. Fails closed (missing creator, run or status = ended).
/// The refusal for a valid sign-in whose account database could not be opened; the request
/// stops here either way. A temporary capacity failure
/// (`webagent_host_core::retryable_capacity`: no account-database slot in time
/// (`webagent_storage::pool::Busy`), a connection pool that timed out (`sqlx PoolTimedOut`), a
/// thread that could not start (os error 11)) answers the retryable 503 with `Retry-After`, so a
/// client under load keeps its sign-in and retries (API-SLOT-WAIT). Every other failure refuses
/// with 401 "Sign in required", as before.
fn account_open_refusal(error: anyhow::Error) -> Response {
    if webagent_host_core::retryable_capacity(&error) {
        return ApiError::from(error).into_response();
    }
    ApiError(StatusCode::UNAUTHORIZED, "Sign in required".into()).into_response()
}

pub(crate) async fn test_persona_live(app: &App, record: &Value) -> bool {
    let (Some(creator), Some(run)) = (
        record["creator_user_id"].as_str(),
        record["creator_run_id"].as_str(),
    ) else {
        return false;
    };
    run_live(app, creator, run).await
}
/// Whether the run a draft check's sign-in was made for is still going.
async fn draft_live(app: &App, user: &str, record: &Value) -> bool {
    match record["draft"]["run_id"].as_str() {
        Some(run) => run_live(app, user, run).await,
        None => false,
    }
}
/// Whether `run` of `user` has not ended.
async fn run_live(app: &App, user: &str, run: &str) -> bool {
    let Ok(store) = app.store.for_user(user).await else {
        return false;
    };
    let status: Option<String> = sqlx::query_scalar("SELECT status FROM run_index WHERE id=?")
        .bind(run)
        .fetch_optional(&store.pool)
        .await
        .ok()
        .flatten();
    status.is_some_and(|status| !webagent_engine::runtime::failure::terminal(&status))
}
/// A browser sign-in whose identity was built from its records, kept while they are unchanged.
struct Remembered {
    identity: Arc<access::identity::Identity>,
    document: Value,
    expires: u64,
}
type RememberedKey = (std::path::PathBuf, String);
/// Remembered sign-ins of this process, keyed by store root and sign-in record. An entry is
/// used only after this request's indexed read shows the account's `auth_epoch` unchanged and
/// the sign-in record still present with the same sealed bytes; nothing is reused on time alone. The bound only costs
/// rebuilds: a full map is emptied.
static REMEMBERED: std::sync::LazyLock<std::sync::Mutex<HashMap<RememberedKey, Arc<Remembered>>>> =
    std::sync::LazyLock::new(Default::default);
const REMEMBERED_LIMIT: usize = 4096;

/// The remembered sign-in for `key` when its records are unchanged (one indexed read).
async fn remembered(app: &App, token: &str, key: &str, at: u64) -> Option<Arc<Remembered>> {
    let slot = (app.store.root.clone(), key.to_owned());
    let known = REMEMBERED.lock().ok()?.get(&slot).cloned()?;
    let current = async {
        let accounts = GroupAccounts::of_cookie(&app.store, token).await?;
        accounts
            .repository()
            .sign_in_epoch(
                known.identity.user_id(),
                key,
                &known.identity.credential_record,
            )
            .await
    };
    let current = current.await.ok().flatten();
    if known.expires > at && current.is_some() && current == known.identity.auth_epoch {
        return Some(known);
    }
    if let Ok(mut map) = REMEMBERED.lock() {
        map.remove(&slot);
    }
    None
}

/// The identity of a sign-in checked in full; remembered when its account has an epoch.
fn remember(
    app: &App,
    session: webagent_accounts::AuthenticatedSession,
    record: Vec<u8>,
    principal: access::Principal,
    auth_epoch: Option<i64>,
    at: u64,
) -> Arc<Remembered> {
    let identity = access::identity::Identity {
        principal,
        username: session.identity.username,
        generation: session.document["generation"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
        auth_epoch,
        kind: access::identity::CredentialKind::of_sign_in(&session.document),
        credential_key: session.key.clone(),
        credential_record: record,
        agent_id: session.document["agent_id"].as_str().map(str::to_owned),
    };
    let entry = Arc::new(Remembered {
        expires: session.document["expires"].as_u64().unwrap_or(0),
        identity: Arc::new(identity),
        document: session.document,
    });
    // Fail closed: an account without an epoch is checked in full on every request.
    if auth_epoch.is_some() {
        if let Ok(mut map) = REMEMBERED.lock() {
            if map.len() >= REMEMBERED_LIMIT {
                map.retain(|_, known| known.expires > at);
                if map.len() >= REMEMBERED_LIMIT {
                    map.clear();
                }
            }
            map.insert((app.store.root.clone(), session.key), entry.clone());
        }
    }
    entry
}

/// The `auth_epoch` of the remembered identity for a cookie value, if one is remembered.
#[cfg(test)]
pub(crate) fn remembered_epoch(app: &App, token: &str) -> Option<i64> {
    let key = webagent_accounts::session_key(token)?;
    REMEMBERED
        .lock()
        .ok()?
        .get(&(app.store.root.clone(), key))
        .and_then(|known| known.identity.auth_epoch)
}

pub(crate) async fn admin_auth(State(app): State<App>, request: Request, next: Next) -> Response {
    let Some(identity) = request.extensions().get::<Value>() else {
        return ApiError(StatusCode::UNAUTHORIZED, "Sign in required".into()).into_response();
    };
    if let Err(error) = phase3_api::administrator(&app, identity).await {
        return error.into_response();
    }
    next.run(request).await
}
/// App-wide UI switches (`app_ui`) from the app settings. Chat presentation is not served here:
/// the web chat reads `/config/web/chat/<file>` (per-agent through its `agent`/`profile` query).
pub(crate) async fn chat_ui_config() -> Api {
    let app_ui = webagent_webapp::configuration::app_ui(std::path::Path::new(
        webagent_webapp::configuration::LIVE_SETTINGS,
    ))?;
    Ok(Json(app_ui))
}
/// `chat_ui_config` with an ETag of its exact bytes: tabs revalidate it, so an unchanged
/// document answers 304 with no body.
pub(crate) async fn chat_ui_config_revalidated(
    headers: HeaderMap,
) -> std::result::Result<Response, ApiError> {
    use sha2::Digest;
    let Json(value) = chat_ui_config().await?;
    let body = serde_json::to_vec(&value)
        .map_err(|error| ApiError(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?;
    let digest = sha2::Sha256::digest(&body);
    let etag = format!("\"{}\"", hex::encode(&digest[..16]));
    let matched = headers
        .get("if-none-match")
        .and_then(|value| value.to_str().ok())
        .is_some_and(|tags| {
            tags.split(',')
                .map(|tag| tag.trim().trim_start_matches("W/"))
                .any(|tag| tag == etag || tag == "*")
        });
    let etag = HeaderValue::from_str(&etag).expect("hex ETag is a valid header value");
    if matched {
        return Ok((StatusCode::NOT_MODIFIED, [("etag", etag)]).into_response());
    }
    Ok((
        [
            ("etag", etag),
            ("content-type", HeaderValue::from_static("application/json")),
        ],
        body,
    )
        .into_response())
}
#[cfg(test)]
mod account_open_tests {
    use super::*;

    #[test]
    fn the_browser_pages_requests_give_the_loop_no_work() {
        for path in ["/api/v3/browser/page/hop", "/browser/page/work/result"] {
            assert!(!gives_work(path), "{path}");
        }
        for path in ["/api/v3/sessions/a/messages", "/api/v3/browser/pages"] {
            assert!(gives_work(path), "{path}");
        }
    }

    #[test]
    fn capacity_failures_refuse_503_and_others_401() {
        let eagain = || std::io::Error::from_raw_os_error(11);
        for capacity in [
            anyhow::Error::new(webagent_storage::pool::Busy),
            anyhow::Error::new(sqlx::Error::PoolTimedOut),
            anyhow::Error::new(sqlx::Error::Io(eagain())),
            anyhow::Error::new(eagain()).context("opening the account database"),
        ] {
            let refused = account_open_refusal(capacity);
            assert_eq!(refused.status(), StatusCode::SERVICE_UNAVAILABLE);
            assert!(refused.headers().contains_key("retry-after"));
        }
        for other in [
            anyhow::anyhow!("Account not found"),
            anyhow::Error::new(sqlx::Error::PoolClosed),
            anyhow::Error::new(std::io::Error::from_raw_os_error(2)),
        ] {
            assert_eq!(
                account_open_refusal(other).status(),
                StatusCode::UNAUTHORIZED
            );
        }
    }

    /// A missing or unknown sign-in is refused 401 by the middleware and the handler never
    /// runs.
    #[tokio::test]
    async fn a_missing_or_bad_sign_in_never_reaches_the_handler() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let (_root, app) = crate::runtime_tests::fixture().await;
        let reached = Arc::new(AtomicBool::new(false));
        let flag = reached.clone();
        let router = axum::Router::new()
            .route(
                "/probe",
                axum::routing::get(move || {
                    let flag = flag.clone();
                    async move {
                        flag.store(true, Ordering::SeqCst);
                        "reached"
                    }
                }),
            )
            .route_layer(axum::middleware::from_fn_with_state(app.clone(), auth))
            .with_state(app);
        for cookie in [None, Some("v3_session=unknown-sign-in")] {
            let mut request = axum::http::Request::builder().uri("/probe");
            if let Some(cookie) = cookie {
                request = request.header("cookie", cookie);
            }
            let response = tower::ServiceExt::oneshot(
                router.clone(),
                request.body(axum::body::Body::empty()).unwrap(),
            )
            .await
            .unwrap();
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{cookie:?}");
        }
        assert!(!reached.load(Ordering::SeqCst));
    }
}

#[cfg(test)]
mod webapp_adapter_tests {
    use super::*;

    #[tokio::test]
    async fn ui_config_answers_not_modified_for_its_own_etag() {
        let get = |tag: Option<&str>| {
            let mut headers = HeaderMap::new();
            if let Some(tag) = tag {
                headers.insert("if-none-match", HeaderValue::from_str(tag).unwrap());
            }
            chat_ui_config_revalidated(headers)
        };
        let first = get(None).await.unwrap();
        assert_eq!(first.status(), StatusCode::OK);
        let etag = first.headers()["etag"].to_str().unwrap().to_owned();
        assert_eq!(
            get(Some(&etag)).await.unwrap().status(),
            StatusCode::NOT_MODIFIED
        );
        assert_eq!(
            get(Some("\"other\"")).await.unwrap().status(),
            StatusCode::OK
        );
    }

    #[tokio::test]
    async fn ui_config_serves_app_ui_only() {
        // Domain schema/default/privacy assertions live in Webapp; this verifies host wiring.
        let expected = webagent_webapp::configuration::app_ui(std::path::Path::new(
            webagent_webapp::configuration::LIVE_SETTINGS,
        ))
        .unwrap();
        let served = chat_ui_config().await.unwrap().0;
        assert_eq!(served, expected);
        assert!(served["app_ui"].is_object());
        assert!(served.get("chat_ui").is_none() && served.get("components").is_none());
    }
}
