//! Thin registration adapters; Access continues to own the shared policy writer and page decisions.
use crate::account_management::AccountsHost;
use crate::sign_in_group::{
    leave_other_group, list_at_agent, new_sign_in, signed_in_elsewhere, signs_in, Asked, Try,
};
use crate::*;
pub use access::configuration::{page_allowed, validate_configuration, validate_pages};
use webagent_access_host_storage::AccessRepositoryStore;
use webagent_accounts_host::group_accounts::GroupAccounts;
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
    let client = crate::account_authentication::throttle_client(&app, peer, &headers)?;
    let who = Try {
        kind: webagent_accounts::Admission::Registration,
        client,
    };
    let Asked { accounts, body } = Asked::read(&app, body, who).await?;
    let answer = webagent_accounts::registration_api::register(
        &accounts.repository(),
        AccountsHost::of(&app),
        &app.login_attempts,
        &headers,
        &body,
        app.secure,
        webagent_accounts::AdmissionContext { now: now(), client },
    )
    .await?;
    if let Some(token) = new_sign_in(&answer) {
        leave_other_group(&app, &accounts, &headers).await;
        list_at_agent(&app, &accounts, &body, &token).await;
    }
    Ok(answer)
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
    let leave = body["leave"] == true;
    guest_in(&app, peer, &headers, agent, target, None, leave).await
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
    let agent = target
        .as_ref()
        .map_or("shared_default", |target| target.agent.as_str())
        .to_owned();
    guest_in(app, peer, headers, &agent, target, name, false).await
}
/// The refusal when the browser has chats as somebody else, which a new guest could not open.
const ELSEWHERE: &str =
    "This agent has its own accounts. Continuing leaves the chats you have here";
/// The guest sign-in among the accounts of `agent`. A browser signed in elsewhere keeps that
/// sign-in until the page asked and says so with `leave`.
async fn guest_in(
    app: &App,
    peer: Option<axum::Extension<axum::extract::ConnectInfo<std::net::SocketAddr>>>,
    headers: &HeaderMap,
    agent: &str,
    target: Option<webagent_accounts::GuestTarget>,
    name: Option<&str>,
    leave: bool,
) -> std::result::Result<Response, ApiError> {
    let (client, via_edge) = crate::account_authentication::throttle_source(app, peer, headers)?;
    // An agent nobody knows takes no guests: the answer of the app's own accounts says so.
    let group = app.store.accounts_id_of_agent(agent).await?;
    let accounts = match group {
        // A guest who comes back here is no try and is not counted as one.
        Some(group)
            if webagent_accounts::groups::cookie_group(webagent_accounts::session_token(
                headers,
            ))
            .as_ref()
                == Some(&group) =>
        {
            GroupAccounts::open(&app.store, group).await?
        }
        Some(group) => {
            let kind = webagent_accounts::Admission::Guest;
            Try { kind, client }.open(app, group).await?
        }
        None => GroupAccounts::App(&app.store),
    };
    // Only for an agent that takes guests: nobody is asked to leave their chats for a refusal.
    if target.is_some() && !leave && signed_in_elsewhere(app, &accounts, headers).await? {
        return Err(ApiError(StatusCode::CONFLICT, ELSEWHERE.into()));
    }
    let answer = webagent_accounts::registration_api::guest_login(
        &accounts.repository(),
        AccountsHost::of(app),
        &app.login_attempts,
        headers,
        app.secure,
        webagent_accounts::AdmissionContext { now: now(), client },
        via_edge,
        target,
        name,
        Some(agent),
    )
    .await?;
    if signs_in(&answer) {
        leave_other_group(app, &accounts, headers).await;
    }
    Ok(answer)
}
