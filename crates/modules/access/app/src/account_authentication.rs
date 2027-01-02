//! Thin HTTP adapters preserve the existing host State extractor and authenticated identity.
use crate::account_management::AccountsHost;
use crate::sign_in_group::{leave_other_group, list_at_agent, new_sign_in, signs_in, Asked, Try};
use crate::*;
use axum::{extract::Path, response::IntoResponse, Extension, Json};
use webagent_accounts::Admission;
use webagent_accounts_host::group_accounts::GroupAccounts;
pub async fn login(
    State(app): State<App>,
    peer: Option<Extension<axum::extract::ConnectInfo<std::net::SocketAddr>>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> std::result::Result<Response, ApiError> {
    let request = admission(&app, peer, &headers)?;
    let Asked { accounts, body } =
        Asked::read(&app, body, tries(Admission::Login, &request)).await?;
    let result: std::result::Result<Response, ApiError> =
        webagent_accounts::authentication_api::login(
            &accounts.repository(),
            AccountsHost::of(&app),
            &app.login_attempts,
            &headers,
            &body,
            app.secure,
            request,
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
    if let Some(token) = result.as_ref().ok().and_then(new_sign_in) {
        leave_other_group(&app, &accounts, &headers).await;
        list_at_agent(&app, &accounts, &body, &token).await;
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
    let accounts = GroupAccounts::of_request(&app.store, &doc).await?;
    webagent_accounts::authentication_api::me(&accounts.repository(), AccountsHost::of(&app), &doc)
        .await
        .map_err(Into::into)
}
/// Where somebody is who asks who they are.
#[derive(serde::Deserialize)]
pub struct At {
    agent: Option<String>,
}
/// [`me`] for the page of one agent: `other_accounts` says that the agent has other accounts than
/// the ones this sign-in is with, so it cannot be used there.
pub async fn me_at(
    State(app): State<App>,
    Extension(doc): Extension<Value>,
    Query(at): Query<At>,
) -> Api {
    let Json(mut me) = me(State(app.clone()), Extension(doc.clone())).await?;
    if let Some(agent) = at.agent.filter(|agent| access::valid_agent_id(agent)) {
        let signed_in_with = GroupAccounts::of_request(&app.store, &doc).await?.id();
        me["other_accounts"] = json!(app
            .store
            .accounts_id_of_agent(&agent)
            .await?
            .is_some_and(|group| group != signed_in_with));
    }
    Ok(Json(me))
}
pub async fn update_profile(
    State(app): State<App>,
    Extension(doc): Extension<Value>,
    Json(body): Json<Value>,
) -> Api {
    let accounts = GroupAccounts::of_request(&app.store, &doc).await?;
    webagent_accounts::self_service::update_profile(
        &accounts.repository(),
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
    let accounts = GroupAccounts::of_request(&app.store, &doc).await?;
    webagent_accounts::self_service::update_time_zone(&accounts.repository(), &doc, &body)
        .await
        .map_err(Into::into)
}
pub async fn session_policy(State(app): State<App>, Extension(doc): Extension<Value>) -> Api {
    let accounts = GroupAccounts::of_request(&app.store, &doc).await?;
    webagent_accounts::self_service::session_policy(&accounts.repository(), &doc)
        .await
        .map_err(Into::into)
}
pub async fn update_session_policy(
    State(app): State<App>,
    Extension(doc): Extension<Value>,
    Json(body): Json<Value>,
) -> Api {
    let accounts = GroupAccounts::of_request(&app.store, &doc).await?;
    webagent_accounts::self_service::update_session_policy(&accounts.repository(), &doc, &body)
        .await
        .map_err(Into::into)
}
pub async fn list_auth_sessions(State(app): State<App>, Extension(doc): Extension<Value>) -> Api {
    let accounts = GroupAccounts::of_request(&app.store, &doc).await?;
    webagent_accounts::self_service::list_auth_sessions(&accounts.repository(), &doc, now())
        .await
        .map_err(Into::into)
}
pub async fn revoke_auth_session(
    State(app): State<App>,
    Extension(doc): Extension<Value>,
    Path(id): Path<String>,
) -> Api {
    let accounts = GroupAccounts::of_request(&app.store, &doc).await?;
    webagent_accounts::self_service::revoke_auth_session(&accounts.repository(), &doc, &id, now())
        .await
        .map_err(Into::into)
}
pub async fn change_password(
    State(app): State<App>,
    Extension(doc): Extension<Value>,
    Json(body): Json<Value>,
) -> Api {
    let accounts = GroupAccounts::of_request(&app.store, &doc).await?;
    webagent_accounts::self_service::change_password(
        &accounts.repository(),
        AccountsHost::of(&app),
        &doc,
        &body,
        &app.login_attempts,
        now(),
    )
    .await
    .map_err(Into::into)
}
/// What the limit per address knows of `request` before it is counted.
fn tries(kind: Admission, request: &webagent_accounts::AdmissionContext) -> Try {
    Try {
        kind,
        client: request.client,
    }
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
    let accounts = GroupAccounts::of_request(&app.store, &doc).await?;
    webagent_accounts::email::view(&accounts.repository(), &doc, now())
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
    let accounts = GroupAccounts::of_request(&app.store, &doc).await?;
    let request = admission(&app, peer, &headers)?;
    webagent_accounts::email::request(
        &accounts.repository(),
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
    let accounts = GroupAccounts::of_request(&app.store, &doc).await?;
    let request = admission(&app, peer, &headers)?;
    webagent_accounts::email::resend(
        &accounts.repository(),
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
    let accounts = GroupAccounts::of_request(&app.store, &doc).await?;
    webagent_accounts::email::remove(
        &accounts.repository(),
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
    let accounts = tries(Admission::Email, &request)
        .of_value(&app, &body["token"])
        .await?;
    webagent_accounts::email::verify(
        &accounts.repository(),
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
    let Asked { accounts, body } =
        Asked::read(&app, body, tries(Admission::PasswordReset, &request)).await?;
    webagent_accounts::password_reset::request(
        &accounts.repository(),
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
    let accounts = tries(Admission::PasswordReset, &request)
        .of_value(&app, &body["token"])
        .await?;
    webagent_accounts::password_reset::confirm(
        &accounts.repository(),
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
    let accounts = tries(Admission::SecondFactor, &request)
        .of_value(&app, &body["step"])
        .await?;
    let result: std::result::Result<Response, ApiError> =
        webagent_accounts::second_factor::second_step(
            &accounts.repository(),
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
    if result.as_ref().is_ok_and(signs_in) {
        leave_other_group(&app, &accounts, &headers).await;
    }
    result
}
pub async fn auth_reauth(
    State(app): State<App>,
    headers: HeaderMap,
    Extension(doc): Extension<Value>,
    Json(body): Json<Value>,
) -> Api {
    let accounts = GroupAccounts::of_request(&app.store, &doc).await?;
    webagent_accounts::second_factor::reauth_any(
        &accounts.repository(),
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
    let accounts = GroupAccounts::of_request(&app.store, &doc).await?;
    webagent_accounts::second_factor::summary(&accounts.repository(), &doc)
        .await
        .map_err(Into::into)
}
pub async fn auth_totp_setup(State(app): State<App>, Extension(doc): Extension<Value>) -> Api {
    let accounts = GroupAccounts::of_request(&app.store, &doc).await?;
    webagent_accounts::second_factor::totp_setup(
        &accounts.repository(),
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
    let accounts = GroupAccounts::of_request(&app.store, &doc).await?;
    webagent_accounts::second_factor::totp_enable(
        &accounts.repository(),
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
    let accounts = GroupAccounts::of_request(&app.store, &doc).await?;
    webagent_accounts::second_factor::totp_disable(
        &accounts.repository(),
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
    let accounts = GroupAccounts::of_request(&app.store, &doc).await?;
    webagent_accounts::second_factor::new_recovery_codes(
        &accounts.repository(),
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
    let token = webagent_accounts::session_token(&headers);
    // The file can also fail here, after the sign-in was read from it.
    let error = match GroupAccounts::of_cookie(&app.store, token).await {
        Ok(accounts) => {
            let repository = accounts.repository();
            match webagent_accounts::authentication_api::logout(&repository, &headers).await {
                Err(webagent_accounts::api::Error::Storage(error)) => error,
                answer => return answer.map_err(Into::into),
            }
        }
        Err(error) => error,
    };
    sign_out_unopened(&app, &headers, &error)
        .await
        .ok_or_else(|| error.into())
}
/// Signing out, for a client's person whose sign-in could not be read because of `error`: the
/// browser forgets it, and its notification devices, which are the app's, end. The sign-in itself
/// stays in the group's file until its normal end. `None` when that is not the case, or when
/// trying again will do.
pub async fn sign_out_unopened(
    app: &App,
    headers: &HeaderMap,
    error: &anyhow::Error,
) -> Option<Response> {
    let token = webagent_accounts::session_token(headers);
    let group = webagent_accounts::groups::cookie_group(token).filter(|group| !group.is_app())?;
    let header = |name| headers.get(name).and_then(|value| value.to_str().ok());
    let host = header("host").unwrap_or_default();
    if webagent_host_core::retryable_capacity(error)
        || !webagent_accounts::valid_origin(header("origin"), host, app.secure)
    {
        return None;
    }
    let app_accounts = GroupAccounts::App(&app.store);
    app_accounts.repository().end_devices_of(token).await;
    tracing::warn!(
        group = group.as_str(),
        error = format!("{error:#}"),
        "Somebody signed out while their accounts could not be opened"
    );
    Some(webagent_accounts::authentication_api::signed_out())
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
pub async fn passkey_login_options(
    State(app): State<App>,
    peer: Peer,
    headers: HeaderMap,
    body: Option<Json<Value>>,
) -> Api {
    let body = body.map_or(Value::Null, |Json(body)| body);
    let request = admission(&app, peer, &headers)?;
    let accounts = Asked::read(&app, body, tries(Admission::Passkey, &request))
        .await?
        .accounts;
    webagent_accounts::passkeys::login_options(
        &accounts.repository(),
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
    let Asked { accounts, body } =
        Asked::read(&app, body, tries(Admission::Passkey, &request)).await?;
    let result: std::result::Result<Response, ApiError> =
        webagent_accounts::passkeys::login_finish(
            &accounts.repository(),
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
    if let Some(token) = result.as_ref().ok().and_then(new_sign_in) {
        leave_other_group(&app, &accounts, &headers).await;
        list_at_agent(&app, &accounts, &body, &token).await;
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
    let accounts = tries(Admission::SecondFactor, &request)
        .of_value(&app, &body["step"])
        .await?;
    webagent_accounts::passkeys::step_options(
        &accounts.repository(),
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
    let accounts = GroupAccounts::of_request(&app.store, &doc).await?;
    webagent_accounts::passkeys::reauth_options(
        &accounts.repository(),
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
    let accounts = GroupAccounts::of_request(&app.store, &doc).await?;
    webagent_accounts::passkeys::register_options(
        &accounts.repository(),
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
    let accounts = GroupAccounts::of_request(&app.store, &doc).await?;
    webagent_accounts::passkeys::register_finish(
        &accounts.repository(),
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
    let accounts = GroupAccounts::of_request(&app.store, &doc).await?;
    webagent_accounts::passkeys::list(&accounts.repository(), &doc)
        .await
        .map_err(Into::into)
}
pub async fn auth_passkey_rename(
    State(app): State<App>,
    Extension(doc): Extension<Value>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Api {
    let accounts = GroupAccounts::of_request(&app.store, &doc).await?;
    webagent_accounts::passkeys::rename(&accounts.repository(), &doc, &id, &body)
        .await
        .map_err(Into::into)
}
pub async fn auth_passkey_remove(
    State(app): State<App>,
    headers: HeaderMap,
    Extension(doc): Extension<Value>,
    Path(id): Path<String>,
) -> std::result::Result<Response, ApiError> {
    let accounts = GroupAccounts::of_request(&app.store, &doc).await?;
    webagent_accounts::passkeys::remove(
        &accounts.repository(),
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
