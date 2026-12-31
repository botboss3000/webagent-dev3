//! The agent behind the short name in a shared link.
use crate::consent::{refused, signed_in};
use crate::routes::{not_found, uncached, Door};
use anyhow::Result;
use axum::extract::{ConnectInfo, Extension, Path};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::json;
use std::net::SocketAddr;
use webagent_app_access::account_authentication::throttle_source;
use webagent_app_state::{App, State};
use webagent_host_core::ApiError;
use webagent_storage_host::agent_short_names;

/// Look-ups of one address in a minute.
const PER_MINUTE: u32 = 60;

/// Count one look-up by the address it comes from; the refusal when there were too many.
async fn too_many(
    app: &App,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: &HeaderMap,
) -> Result<Option<Response>, ApiError> {
    let (client, _) = throttle_source(app, peer, headers)?;
    let key = format!("agent-link:{}", webagent_accounts::client_group(client));
    let now = webagent_host_core::now();
    if app
        .login_attempts
        .hit(key.clone(), PER_MINUTE, 60, now)
        .await
    {
        return Ok(None);
    }
    let wait = app.login_attempts.retry_after(&key, PER_MINUTE, now).await;
    let text = "Too many tries. Wait a moment and try again.";
    let mut response = refused(StatusCode::TOO_MANY_REQUESTS, text);
    let headers = response.headers_mut();
    headers.insert(header::RETRY_AFTER, wait.max(1).into());
    Ok(Some(response))
}

/// The agent id behind the short name of a shared chat link. Somebody who is not signed in gets
/// it only for an agent that takes visitors by its link; whether a person may use the agent, the
/// chat itself decides.
pub(crate) async fn agent_of_link(
    State(app): State<App>,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Result<Response, ApiError> {
    if let Some(refusal) = too_many(&app, peer, &headers).await? {
        return Ok(refusal);
    }
    let Some(agent) = agent_short_names::agent_of(&app.store.app_pool, &name).await? else {
        return Ok(not_found());
    };
    if signed_in(&app, &headers).await?.is_none()
        && Door::live(&app).guests(&agent).await?.is_none()
    {
        return Ok(not_found());
    }
    Ok(uncached(Json(json!({"id": agent})).into_response()))
}
