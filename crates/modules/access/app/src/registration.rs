//! Thin registration adapters; Access continues to own the shared policy writer and page decisions.
use crate::account_management::AccountsHost;
use crate::*;
pub use access::configuration::{page_allowed, validate_configuration, validate_pages};
use webagent_access_host_storage::AccessRepositoryStore;
pub async fn mode(app: &App) -> Result<String> {
    Ok(
        webagent_accounts::RegistrationMode::from_policy(&app.store.read_access_policy()?)?
            .access_mode_name()
            .into(),
    )
}
pub async fn access_mode(State(app): State<App>) -> Api {
    let Json(mut mode) =
        webagent_accounts::registration_api::access_mode(AccountsHost::of(&app)).await?;
    // Signed-out visitors are told how long guest chats are kept, and about the guest archive.
    if let Some(agent) = mode["onboarding_agent"].as_str().map(str::to_owned) {
        mode["guest_notice"] = crate::guest_archive::guest_notice(&app, &agent).await?;
    }
    Ok(Json(mode))
}
pub async fn set_mode(
    State(app): State<App>,
    axum::Extension(identity): axum::Extension<Value>,
    Json(body): Json<Value>,
) -> Api {
    webagent_accounts::registration_api::set_mode(AccountsHost::of(&app), &identity, &body)
        .await
        .map_err(Into::into)
}
pub async fn register(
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
pub async fn guest_login(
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
    let target = crate::guest_rules::guest_target(&app, agent, true).await?;
    guest_login_to(&app, peer, &headers, target, None).await
}
/// Signs a visitor in as a guest of `target` (`None`: no new guests), under the name they typed on
/// an invitation, checked by `webagent_accounts::registration_api::guest_name`.
pub async fn guest_login_to(
    app: &App,
    peer: Option<axum::Extension<axum::extract::ConnectInfo<std::net::SocketAddr>>>,
    headers: &HeaderMap,
    target: Option<webagent_accounts::GuestTarget>,
    name: Option<&str>,
) -> std::result::Result<Response, ApiError> {
    let (client, via_edge) = crate::account_authentication::throttle_source(app, peer, headers)?;
    webagent_accounts::registration_api::guest_login(
        &app.store.accounts_repository(),
        AccountsHost::of(app),
        &app.login_attempts,
        headers,
        app.secure,
        webagent_accounts::AdmissionContext { now: now(), client },
        via_edge,
        target,
        name,
    )
    .await
    .map_err(Into::into)
}
