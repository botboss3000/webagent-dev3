//! What the browser on an agent's Browser page needs from the server (docs/browser-page.md). The
//! browser itself (the engine, the pages, the cookies) runs in the person's own tab; a web page
//! cannot ask another website for its files, so each request comes here and goes on to that
//! website. Bodies pass through unread. The page also gets here what the agent asks of the browser
//! ([`work`]). Only public addresses are reached, this app only while the agent checks its own
//! draft ([`draft`]), and
//! only for a person whose agent has Browser Control, checked on every request. Somebody
//! signed in to the chat on a website has it there too, with that chat's agent only. A visitor
//! has it only on the sites the agent's owner listed ([`visitors`]).
use axum::extract::{ConnectInfo, DefaultBodyLimit, Extension};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::Router;
use std::net::SocketAddr;
use webagent_access::identity::{CredentialKind, Identity};
use webagent_access::Role;
use webagent_access_host_storage::AccessPolicyStore;
use webagent_app_state::App;
use webagent_browser::limits::Limits;
use webagent_host_core::ApiError;
use webagent_store_host::Store;

mod address;
mod draft;
mod engine;
mod hop;
mod limiter;
mod live;
mod sites;
mod visitors;
mod work;

use limiter::{Counts, Shared};
pub use sites::page_opens;
pub use visitors::visitor_sites;
pub use work::change;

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

/// The live connection of somebody signed in to the chat on a website. A browser can send no
/// credential with it, so it is mounted outside the sign-in and its one-use ticket admits it.
pub fn public_router() -> Router<App> {
    Router::new().route("/api/v3/browser/page/live", get(live::connect_from_website))
}

/// How `user` has the browser with an agent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Standing {
    None,
    Person,
    /// Somebody without an account.
    Visitor,
}

/// Whether `user` has the Browser page with `agent`: an account that may use the agent, and
/// Browser Control on for them there. A visitor also needs a site the owner listed.
///
/// # Errors
/// When the access records cannot be read; callers treat that as no.
pub async fn available(store: &Store, user: &str, agent: &str) -> anyhow::Result<bool> {
    Ok(standing(store, user, agent).await?.0 != Standing::None)
}

/// How `user` has the browser with `agent`, and the agent's owner.
async fn standing(store: &Store, user: &str, agent: &str) -> anyhow::Result<(Standing, String)> {
    let access = store.live_access(user, agent).await?;
    let standing = if !access.admitted() || !access.ability_offered(ABILITY) {
        Standing::None
    } else if access.principal.role != Role::Guest {
        Standing::Person
    } else if visitors::listed(store, agent).await?.open() {
        Standing::Visitor
    } else {
        Standing::None
    };
    Ok((standing, access.agent_owner_id))
}

fn refused() -> ApiError {
    ApiError(
        StatusCode::FORBIDDEN,
        "The browser is not available with this agent".into(),
    )
}

/// The person behind a request: in the app as themselves, or in the chat on a website.
fn person(app: &App) -> Result<&Identity, ApiError> {
    app.identity
        .as_deref()
        .filter(|caller| match caller.kind {
            CredentialKind::Person | CredentialKind::TestPersona | CredentialKind::Widget => true,
            _ => false,
        })
        .ok_or_else(refused)
}

/// Whether `caller` uses the chat on a website, whose sign-in is for one agent.
fn on_website(caller: &Identity) -> bool {
    caller.kind == CredentialKind::Widget
}

/// The agent a request names.
fn agent_of(headers: &HeaderMap) -> Result<&str, ApiError> {
    headers
        .get(AGENT_HEADER)
        .and_then(|value| value.to_str().ok())
        .ok_or_else(refused)
}

/// Who sends a request, admitted to the browser with `agent`.
#[derive(Clone, Debug)]
struct Asker {
    user: String,
    agent: String,
    owner: String,
    visitor: bool,
}

/// The connection a request came by.
type Peer = Option<Extension<ConnectInfo<SocketAddr>>>;

impl Asker {
    /// What this request counts for. A client address the server cannot tell is left out: it
    /// would stand for many people at once.
    fn counts(&self, app: &App, peer: Peer, headers: &HeaderMap) -> Counts {
        let limits = Limits::live();
        if !self.visitor {
            return Counts::person(&self.user, &limits.page);
        }
        let address = webagent_accounts::trust_settings(&app.store.root)
            .and_then(|trust| {
                webagent_accounts::client_ip(peer.map(|peer| peer.0 .0), headers, &trust)
            })
            .ok()
            .filter(|address| !address.is_unspecified());
        let shared = Shared {
            agent: &self.agent,
            owner: &self.owner,
            address,
        };
        Counts::visitor(&self.user, &shared, &limits)
    }
}

/// The person whose page sends this request, when they have the page with the agent it names.
async fn admitted(app: &App, headers: &HeaderMap) -> Result<Asker, ApiError> {
    admitted_with(app, agent_of(headers)?).await
}

async fn admitted_with(app: &App, agent: &str) -> Result<Asker, ApiError> {
    let caller = person(app)?;
    if on_website(caller) && caller.agent_id.as_deref() != Some(agent) {
        return Err(refused());
    }
    match standing(&app.store, caller.user_id(), agent).await {
        Ok((standing @ (Standing::Person | Standing::Visitor), owner)) => Ok(Asker {
            user: caller.user_id().to_owned(),
            agent: agent.to_owned(),
            owner,
            visitor: standing == Standing::Visitor,
        }),
        _ => Err(refused()),
    }
}

/// The person whose own page in the app sends this request, and the agent it names: never the chat
/// on a website, a visitor or a test account.
///
/// # Errors
/// When somebody else asks, or the browser is not theirs with that agent.
pub async fn app_person(app: &App, headers: &HeaderMap) -> Result<(String, String), ApiError> {
    if person(app)?.kind != CredentialKind::Person {
        return Err(refused());
    }
    let asker = admitted(app, headers).await?;
    if asker.visitor {
        return Err(refused());
    }
    Ok((asker.user, asker.agent))
}

/// The app as the signed-in caller has it.
type Caller = Extension<App>;

#[cfg(test)]
mod tests;
