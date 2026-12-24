//! Thin HTTP adapters preserve the existing host State extractor and authenticated identity.
use crate::account_management::AccountsHost;
use crate::*;
use axum::{extract::Path, response::IntoResponse, Extension, Json};
pub async fn login(
    State(app): State<App>,
    peer: Option<Extension<axum::extract::ConnectInfo<std::net::SocketAddr>>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> std::result::Result<Response, ApiError> {
    let result: std::result::Result<Response, ApiError> =
        webagent_accounts::authentication_api::login(
            &app.store.accounts_repository(),
            AccountsHost::of(&app),
            &app.login_attempts,
            &headers,
            &body,
            app.secure,
            webagent_accounts::AdmissionContext {
                now: now(),
                client: throttle_client(&app, peer, &headers)?,
            },
        )
        .await
        .map_err(Into::into);
    let status = match &result {
        Ok(response) => response.status(),
        Err(error) => error.0,
    };
    if status == StatusCode::UNAUTHORIZED {
        webagent_notifications_host_storage::alert(&app.store.app_pool, "login_failed");
    } else if status == StatusCode::TOO_MANY_REQUESTS {
        webagent_notifications_host_storage::alert(&app.store.app_pool, "login_blocked");
    }
    result
}
pub async fn setup_status(State(app): State<App>) -> Api {
    webagent_accounts::authentication_api::setup_status(&app.store.accounts_repository())
        .await
        .map_err(Into::into)
}
pub async fn setup_admin(
    State(app): State<App>,
    peer: Option<Extension<axum::extract::ConnectInfo<std::net::SocketAddr>>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> std::result::Result<Response, ApiError> {
    webagent_accounts::authentication_api::setup_admin(
        &app.store.accounts_repository(),
        AccountsHost::of(&app),
        &app.login_attempts,
        &headers,
        &body,
        app.secure,
        webagent_accounts::AdmissionContext {
            now: now(),
            client: throttle_client(&app, peer, &headers)?,
        },
    )
    .await
    .map_err(Into::into)
}
pub async fn me(State(app): State<App>, Extension(doc): Extension<Value>) -> Api {
    webagent_accounts::authentication_api::me(
        &app.store.accounts_repository(),
        AccountsHost::of(&app),
        &doc,
    )
    .await
    .map_err(Into::into)
}
pub async fn update_profile(
    State(app): State<App>,
    Extension(doc): Extension<Value>,
    Json(body): Json<Value>,
) -> Api {
    webagent_accounts::self_service::update_profile(
        &app.store.accounts_repository(),
        AccountsHost::of(&app),
        &app.login_attempts,
        &doc,
        &body,
        now(),
    )
    .await
    .map_err(Into::into)
}
pub async fn update_time_zone(
    State(app): State<App>,
    Extension(doc): Extension<Value>,
    Json(body): Json<Value>,
) -> Api {
    webagent_accounts::self_service::update_time_zone(&app.store.accounts_repository(), &doc, &body)
        .await
        .map_err(Into::into)
}
pub async fn session_policy(State(app): State<App>, Extension(doc): Extension<Value>) -> Api {
    webagent_accounts::self_service::session_policy(&app.store.accounts_repository(), &doc)
        .await
        .map_err(Into::into)
}
pub async fn update_session_policy(
    State(app): State<App>,
    Extension(doc): Extension<Value>,
    Json(body): Json<Value>,
) -> Api {
    webagent_accounts::self_service::update_session_policy(
        &app.store.accounts_repository(),
        &doc,
        &body,
    )
    .await
    .map_err(Into::into)
}
pub async fn list_auth_sessions(State(app): State<App>, Extension(doc): Extension<Value>) -> Api {
    webagent_accounts::self_service::list_auth_sessions(
        &app.store.accounts_repository(),
        &doc,
        now(),
    )
    .await
    .map_err(Into::into)
}
pub async fn revoke_auth_session(
    State(app): State<App>,
    Extension(doc): Extension<Value>,
    Path(id): Path<String>,
) -> Api {
    webagent_accounts::self_service::revoke_auth_session(
        &app.store.accounts_repository(),
        &doc,
        &id,
        now(),
    )
    .await
    .map_err(Into::into)
}
pub async fn change_password(
    State(app): State<App>,
    Extension(doc): Extension<Value>,
    Json(body): Json<Value>,
) -> Api {
    webagent_accounts::self_service::change_password(
        &app.store.accounts_repository(),
        AccountsHost::of(&app),
        &doc,
        &body,
        &app.login_attempts,
        now(),
    )
    .await
    .map_err(Into::into)
}
type Peer = Option<Extension<axum::extract::ConnectInfo<std::net::SocketAddr>>>;
fn admission(
    app: &App,
    peer: Peer,
    headers: &HeaderMap,
) -> std::result::Result<webagent_accounts::AdmissionContext, ApiError> {
    Ok(webagent_accounts::AdmissionContext {
        now: now(),
        client: throttle_client(app, peer, headers)?,
    })
}
pub async fn email_view(State(app): State<App>, Extension(doc): Extension<Value>) -> Api {
    webagent_accounts::email::view(&app.store.accounts_repository(), &doc, now())
        .await
        .map_err(Into::into)
}
pub async fn email_request(
    State(app): State<App>,
    peer: Peer,
    headers: HeaderMap,
    Extension(doc): Extension<Value>,
    Json(body): Json<Value>,
) -> Api {
    let request = admission(&app, peer, &headers)?;
    webagent_accounts::email::request(
        &app.store.accounts_repository(),
        AccountsHost::of(&app),
        &app.login_attempts,
        &doc,
        &body,
        request,
    )
    .await
    .map_err(Into::into)
}
pub async fn email_resend(
    State(app): State<App>,
    peer: Peer,
    headers: HeaderMap,
    Extension(doc): Extension<Value>,
    Json(body): Json<Value>,
) -> Api {
    let request = admission(&app, peer, &headers)?;
    webagent_accounts::email::resend(
        &app.store.accounts_repository(),
        AccountsHost::of(&app),
        &app.login_attempts,
        &doc,
        &body,
        request,
    )
    .await
    .map_err(Into::into)
}
pub async fn email_remove(
    State(app): State<App>,
    Extension(doc): Extension<Value>,
    Json(body): Json<Value>,
) -> Api {
    webagent_accounts::email::remove(
        &app.store.accounts_repository(),
        AccountsHost::of(&app),
        &app.login_attempts,
        &doc,
        &body,
        now(),
    )
    .await
    .map_err(Into::into)
}
/// Public: the link may be opened signed out or in another browser.
pub async fn email_verify(
    State(app): State<App>,
    peer: Peer,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Api {
    let request = admission(&app, peer, &headers)?;
    webagent_accounts::email::verify(
        &app.store.accounts_repository(),
        AccountsHost::of(&app),
        &app.login_attempts,
        &headers,
        &body,
        app.secure,
        request,
    )
    .await
    .map_err(Into::into)
}
/// Public: ask for a reset link (always the same 202 answer).
pub async fn password_reset(
    State(app): State<App>,
    peer: Peer,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> std::result::Result<Response, ApiError> {
    let request = admission(&app, peer, &headers)?;
    webagent_accounts::password_reset::request(
        &app.store.accounts_repository(),
        AccountsHost::of(&app),
        &app.login_attempts,
        &headers,
        &body,
        app.secure,
        request,
    )
    .await
    .map(IntoResponse::into_response)
    .map_err(Into::into)
}
/// Public: choose a new password from a reset link (never signs in).
pub async fn password_reset_confirm(
    State(app): State<App>,
    peer: Peer,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Api {
    let request = admission(&app, peer, &headers)?;
    webagent_accounts::password_reset::confirm(
        &app.store.accounts_repository(),
        AccountsHost::of(&app),
        &app.login_attempts,
        &headers,
        &body,
        app.secure,
        request,
    )
    .await
    .map_err(Into::into)
}
/// Public: the second sign-in step after a correct password.
pub async fn login_second_factor(
    State(app): State<App>,
    peer: Peer,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> std::result::Result<Response, ApiError> {
    let request = admission(&app, peer, &headers)?;
    let result: std::result::Result<Response, ApiError> =
        webagent_accounts::second_factor::second_step(
            &app.store.accounts_repository(),
            AccountsHost::of(&app),
            &app.login_attempts,
            &headers,
            &body,
            app.secure,
            request,
        )
        .await
        .map_err(Into::into);
    if matches!(&result, Err(error) if error.0 == StatusCode::UNAUTHORIZED) {
        webagent_notifications_host_storage::alert(&app.store.app_pool, "login_failed");
    }
    result
}
pub async fn auth_reauth(
    State(app): State<App>,
    headers: HeaderMap,
    Extension(doc): Extension<Value>,
    Json(body): Json<Value>,
) -> Api {
    webagent_accounts::second_factor::reauth_any(
        &app.store.accounts_repository(),
        AccountsHost::of(&app),
        &app.login_attempts,
        &doc,
        &headers,
        &body,
        app.secure,
        now(),
    )
    .await
    .map_err(Into::into)
}
pub async fn auth_second_factors(State(app): State<App>, Extension(doc): Extension<Value>) -> Api {
    webagent_accounts::second_factor::summary(&app.store.accounts_repository(), &doc)
        .await
        .map_err(Into::into)
}
pub async fn auth_totp_setup(State(app): State<App>, Extension(doc): Extension<Value>) -> Api {
    webagent_accounts::second_factor::totp_setup(
        &app.store.accounts_repository(),
        AccountsHost::of(&app),
        &doc,
        now(),
    )
    .await
    .map_err(Into::into)
}
pub async fn auth_totp_enable(
    State(app): State<App>,
    headers: HeaderMap,
    Extension(doc): Extension<Value>,
    Json(body): Json<Value>,
) -> std::result::Result<Response, ApiError> {
    webagent_accounts::second_factor::totp_enable(
        &app.store.accounts_repository(),
        AccountsHost::of(&app),
        &doc,
        &headers,
        &body,
        app.secure,
        now(),
    )
    .await
    .map_err(Into::into)
}
pub async fn auth_totp_disable(
    State(app): State<App>,
    headers: HeaderMap,
    Extension(doc): Extension<Value>,
) -> std::result::Result<Response, ApiError> {
    webagent_accounts::second_factor::totp_disable(
        &app.store.accounts_repository(),
        AccountsHost::of(&app),
        &doc,
        &headers,
        app.secure,
        now(),
    )
    .await
    .map_err(Into::into)
}
pub async fn auth_recovery_codes(
    State(app): State<App>,
    headers: HeaderMap,
    Extension(doc): Extension<Value>,
) -> std::result::Result<Response, ApiError> {
    webagent_accounts::second_factor::new_recovery_codes(
        &app.store.accounts_repository(),
        AccountsHost::of(&app),
        &doc,
        &headers,
        app.secure,
        now(),
    )
    .await
    .map_err(Into::into)
}
pub async fn logout(
    State(app): State<App>,
    headers: HeaderMap,
) -> std::result::Result<Response, ApiError> {
    webagent_accounts::authentication_api::logout(&app.store.accounts_repository(), &headers)
        .await
        .map_err(Into::into)
}
pub fn throttle_client(
    app: &App,
    peer: Option<Extension<axum::extract::ConnectInfo<std::net::SocketAddr>>>,
    headers: &HeaderMap,
) -> std::result::Result<std::net::IpAddr, ApiError> {
    throttle_source(app, peer, headers).map(|(client, _)| client)
}
/// [`throttle_client`], and whether the edge proved that address (`webagent_accounts::client_source`).
pub fn throttle_source(
    app: &App,
    peer: Option<Extension<axum::extract::ConnectInfo<std::net::SocketAddr>>>,
    headers: &HeaderMap,
) -> std::result::Result<(std::net::IpAddr, bool), ApiError> {
    let settings = webagent_accounts::trust_settings(&app.store.root).map_err(|_| {
        ApiError(
            StatusCode::SERVICE_UNAVAILABLE,
            "Authentication configuration unavailable".into(),
        )
    })?;
    webagent_accounts::client_source(peer.map(|p| p.0 .0), headers, &settings).map_err(|_| {
        ApiError(
            StatusCode::SERVICE_UNAVAILABLE,
            "Client identity unavailable".into(),
        )
    })
}
/// Public: a challenge for signing in with a passkey alone.
pub async fn passkey_login_options(State(app): State<App>, peer: Peer, headers: HeaderMap) -> Api {
    let request = admission(&app, peer, &headers)?;
    webagent_accounts::passkeys::login_options(
        &app.store.accounts_repository(),
        AccountsHost::of(&app),
        &app.login_attempts,
        &headers,
        app.secure,
        request,
    )
    .await
    .map_err(Into::into)
}
/// Public: sign in with a passkey alone.
pub async fn passkey_login_finish(
    State(app): State<App>,
    peer: Peer,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> std::result::Result<Response, ApiError> {
    let request = admission(&app, peer, &headers)?;
    let result: std::result::Result<Response, ApiError> =
        webagent_accounts::passkeys::login_finish(
            &app.store.accounts_repository(),
            AccountsHost::of(&app),
            &app.login_attempts,
            &headers,
            &body,
            app.secure,
            request,
        )
        .await
        .map_err(Into::into);
    // The same alerts as a password sign-in.
    match &result {
        Err(error) if error.0 == StatusCode::UNAUTHORIZED => {
            webagent_notifications_host_storage::alert(&app.store.app_pool, "login_failed");
        }
        Err(error) if error.0 == StatusCode::TOO_MANY_REQUESTS => {
            webagent_notifications_host_storage::alert(&app.store.app_pool, "login_blocked");
        }
        _ => {}
    }
    result
}
/// Public: a challenge for using a passkey as the second sign-in step.
pub async fn login_second_factor_passkey_options(
    State(app): State<App>,
    peer: Peer,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Api {
    let request = admission(&app, peer, &headers)?;
    webagent_accounts::passkeys::step_options(
        &app.store.accounts_repository(),
        AccountsHost::of(&app),
        &app.login_attempts,
        &headers,
        &body,
        app.secure,
        request,
    )
    .await
    .map_err(Into::into)
}
pub async fn auth_reauth_passkey_options(
    State(app): State<App>,
    headers: HeaderMap,
    Extension(doc): Extension<Value>,
) -> Api {
    webagent_accounts::passkeys::reauth_options(
        &app.store.accounts_repository(),
        AccountsHost::of(&app),
        &app.login_attempts,
        &doc,
        &headers,
        app.secure,
        now(),
    )
    .await
    .map_err(Into::into)
}
pub async fn auth_passkey_register_options(
    State(app): State<App>,
    headers: HeaderMap,
    Extension(doc): Extension<Value>,
) -> Api {
    webagent_accounts::passkeys::register_options(
        &app.store.accounts_repository(),
        AccountsHost::of(&app),
        &app.login_attempts,
        &doc,
        &headers,
        app.secure,
        now(),
    )
    .await
    .map_err(Into::into)
}
pub async fn auth_passkey_register_finish(
    State(app): State<App>,
    headers: HeaderMap,
    Extension(doc): Extension<Value>,
    Json(body): Json<Value>,
) -> std::result::Result<Response, ApiError> {
    webagent_accounts::passkeys::register_finish(
        &app.store.accounts_repository(),
        AccountsHost::of(&app),
        &doc,
        &headers,
        &body,
        app.secure,
        now(),
    )
    .await
    .map_err(Into::into)
}
pub async fn auth_passkeys(State(app): State<App>, Extension(doc): Extension<Value>) -> Api {
    webagent_accounts::passkeys::list(&app.store.accounts_repository(), &doc)
        .await
        .map_err(Into::into)
}
pub async fn auth_passkey_rename(
    State(app): State<App>,
    Extension(doc): Extension<Value>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Api {
    webagent_accounts::passkeys::rename(&app.store.accounts_repository(), &doc, &id, &body)
        .await
        .map_err(Into::into)
}
pub async fn auth_passkey_remove(
    State(app): State<App>,
    headers: HeaderMap,
    Extension(doc): Extension<Value>,
    Path(id): Path<String>,
) -> std::result::Result<Response, ApiError> {
    webagent_accounts::passkeys::remove(
        &app.store.accounts_repository(),
        AccountsHost::of(&app),
        &doc,
        &headers,
        &id,
        app.secure,
        now(),
    )
    .await
    .map_err(Into::into)
}
