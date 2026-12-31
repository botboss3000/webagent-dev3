//! What the browser on an agent's Browser page needs from the server (docs/browser-page.md). The
//! browser itself (the engine, the pages, the cookies) runs in the person's own tab; a web page
//! cannot ask another website for its files, so each request comes here and goes on to that
//! website. Bodies pass through unread. The page also gets here what the agent asks of the browser
//! ([`work`]). Only public addresses are reached, never this app, and
//! only for a signed-in person whose agent has Browser Control, checked on every request.
use axum::extract::{DefaultBodyLimit, Extension};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::Router;
use webagent_access::identity::CredentialKind;
use webagent_access::Role;
use webagent_access_host_storage::AccessPolicyStore;
use webagent_app_state::App;
use webagent_host_core::ApiError;
use webagent_store_host::Store;

mod address;
mod engine;
mod hop;
mod limiter;
mod live;
mod sites;
mod work;

/// The ability whose people have the Browser page.
pub const ABILITY: &str = webagent_browser::SERVER_ABILITY;
/// Names the agent whose page sends the request.
const AGENT_HEADER: &str = "x-browser-agent";
/// The largest request a website is sent (an upload), with its description.
const MAX_REQUEST: usize = 4 * 1024 * 1024 + 256 * 1024;

/// The routes, mounted under `/api/v3` for signed-in callers.
pub fn router() -> Router<App> {
    Router::new()
        .route("/browser/page/hop", post(hop::hop))
        .route(
            "/browser/page/socket",
            post(live::ticket).get(live::connect),
        )
        .route("/browser/page/engine/{name}", get(engine::file))
        .route("/browser/page/rules", post(sites::rules))
        .route("/browser/page/work", post(work::wait))
        .route("/browser/page/work/ack", post(work::ack))
        .route("/browser/page/work/result", post(work::result))
        .layer(DefaultBodyLimit::max(MAX_REQUEST))
}

/// Whether `user` has the Browser page with `agent`: an account of their own (not a visitor) that
/// may use the agent, and Browser Control on for them there.
///
/// # Errors
/// When the access records cannot be read; callers treat that as no.
pub async fn available(store: &Store, user: &str, agent: &str) -> anyhow::Result<bool> {
    let access = store.live_access(user, agent).await?;
    Ok(
        access.admitted()
            && access.principal.role != Role::Guest
            && access.ability_offered(ABILITY),
    )
}

fn refused() -> ApiError {
    ApiError(
        StatusCode::FORBIDDEN,
        "The browser is not available with this agent".into(),
    )
}

/// The person behind a request, signed in as themselves.
fn person(app: &App) -> Result<&str, ApiError> {
    app.identity
        .as_deref()
        .filter(|caller| {
            matches!(
                caller.kind,
                CredentialKind::Person | CredentialKind::TestPersona
            )
        })
        .map(webagent_access::identity::Identity::user_id)
        .ok_or_else(refused)
}

/// The agent a request names.
fn agent_of(headers: &HeaderMap) -> Result<&str, ApiError> {
    headers
        .get(AGENT_HEADER)
        .and_then(|value| value.to_str().ok())
        .ok_or_else(refused)
}

/// The person whose page sends this request, when they have the page with the agent it names.
async fn admitted(app: &App, headers: &HeaderMap) -> Result<String, ApiError> {
    let user = person(app)?;
    match available(&app.store, user, agent_of(headers)?).await {
        Ok(true) => Ok(user.to_owned()),
        _ => Err(refused()),
    }
}

/// The app as the signed-in caller has it.
type Caller = Extension<App>;

#[cfg(test)]
mod tests;
