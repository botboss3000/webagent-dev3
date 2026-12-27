//! The check that every request to an outside agent's address passes first, whatever protocol it
//! speaks (docs/outside-agents/access.md, section 5). Nothing here is remembered between
//! requests: the token, the connection, the person, the agent, the level and both switches are
//! read anew each time.
use axum::extract::ConnectInfo;
use axum::http::request::Parts;
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::Value;
use std::net::SocketAddr;
use std::sync::Arc;
use webagent_access::identity::{CredentialKind, Identity};
use webagent_access::outside_access::Settings;
use webagent_access::Principal;
use webagent_access_host_storage::AccessRepositoryStore;
use webagent_accounts_host::AccountsStore;
use webagent_app_access::request_limits::{client_from, outside_refused, stream_slot, StreamSlot};
use webagent_app_state::App;
use webagent_host_core::{now, ApiError};
use webagent_outside_agents::{Address, Connection, Pause, Standing};
use webagent_outside_agents_host_storage::{standing::check, still_open, store::connection};

/// An outside agent whose request was let in.
#[derive(Clone)]
pub(crate) struct Caller {
    /// The app as the connection's person sees it.
    pub app: App,
    pub connection: Connection,
    /// This installation's public address, `https://host`, for links.
    pub origin: String,
    pub settings: Settings,
}

/// Why a request is not let in. Each protocol puts [`Refusal::text`] into its own body and
/// answers with [`Refusal::answer`].
#[derive(Debug)]
pub(crate) enum Refusal {
    /// Outside agents are switched off in the whole app, it has no public address, or the
    /// address names no possible agent.
    Off,
    /// The request comes from a web page that is not served over https.
    Origin,
    /// No valid token; the value of `WWW-Authenticate`, which says where to sign in. The same
    /// for a token that is unknown, over, ended or for another address.
    SignIn(String),
    /// The person's level or the agent is closed now. Signing in again would not help.
    Paused,
    /// Seconds to wait.
    TooMany(u64),
    /// The app's own fault, already logged; its text is for people.
    Failed(ApiError),
}

impl From<anyhow::Error> for Refusal {
    fn from(error: anyhow::Error) -> Self {
        Self::Failed(error.into())
    }
}

impl Refusal {
    pub fn status(&self) -> StatusCode {
        match self {
            Self::Off => StatusCode::NOT_FOUND,
            Self::Origin | Self::Paused => StatusCode::FORBIDDEN,
            Self::SignIn(_) => StatusCode::UNAUTHORIZED,
            Self::TooMany(_) => StatusCode::TOO_MANY_REQUESTS,
            Self::Failed(error) => error.0,
        }
    }

    pub fn text(&self) -> String {
        match self {
            Self::Off => "Not found".into(),
            Self::Origin => "This origin is not allowed".into(),
            Self::SignIn(_) => "Sign in to use this agent".into(),
            Self::Paused => {
                "Outside access to this agent is switched off for you. Ask the agent's owner."
                    .into()
            }
            Self::TooMany(wait) => format!("Too many requests. Wait {wait} seconds."),
            Self::Failed(error) => error.1.clone(),
        }
    }

    /// `body` with the status and the headers of this refusal.
    pub fn answer(&self, body: Value) -> Response {
        let mut response = (self.status(), Json(body)).into_response();
        let headers = response.headers_mut();
        match self {
            Self::SignIn(challenge) => {
                if let Ok(challenge) = HeaderValue::from_str(challenge) {
                    headers.insert(header::WWW_AUTHENTICATE, challenge);
                }
            }
            Self::TooMany(wait) => {
                headers.insert(header::RETRY_AFTER, (*wait).into());
            }
            Self::Failed(ApiError(StatusCode::SERVICE_UNAVAILABLE, _)) => {
                headers.insert(header::RETRY_AFTER, HeaderValue::from_static("2"));
            }
            _ => {}
        }
        response
    }
}

fn time() -> i64 {
    i64::try_from(now()).unwrap_or(i64::MAX)
}

fn bearer(headers: &HeaderMap) -> Option<&str> {
    let (scheme, token) = headers
        .get(header::AUTHORIZATION)?
        .to_str()
        .ok()?
        .split_once(' ')?;
    scheme.eq_ignore_ascii_case("bearer").then(|| token.trim())
}

/// Programs send no origin. Assistants that run on a website send theirs, which is not limited
/// to known ones: without a cookie here, a page can do nothing its token does not allow.
fn origin_allowed(headers: &HeaderMap) -> bool {
    headers
        .get(header::ORIGIN)
        .is_none_or(|origin| origin.as_bytes().starts_with(b"https://"))
}

/// Where an app without a valid token signs in for the path of an address (RFC 9728). Its agent
/// need not exist: the answer does not tell.
fn challenge(origin: &str, path: &str, sent: bool) -> String {
    let document = format!("{origin}/.well-known/oauth-protected-resource/{path}");
    let error = if sent {
        ", error=\"invalid_token\""
    } else {
        ""
    };
    format!("Bearer resource_metadata=\"{document}\", scope=\"agent\"{error}")
}

/// Let in the request `parts` to `address`; none is a path that names no possible agent. `origin` is this
/// installation's public address (`webagent_push::public_origin`).
pub(crate) async fn caller(
    app: &App,
    origin: Option<&str>,
    parts: &Parts,
    address: Option<&Address>,
) -> Result<Caller, Refusal> {
    let settings = Settings::live(&app.store.read_access_policy()?);
    let (Some(origin), Some(address)) = (origin.filter(|_| settings.enabled), address) else {
        return Err(Refusal::Off);
    };
    if !origin_allowed(&parts.headers) {
        return Err(Refusal::Origin);
    }
    let sent = bearer(&parts.headers);
    let standing = match sent {
        Some(token) => check(&app.store, token, &address.url(origin), time()).await?,
        None => None,
    };
    let connection = match closed(standing, || {
        challenge(origin, &address.path(), sent.is_some())
    }) {
        Ok(connection) => connection,
        Err(refusal) => {
            // Only failures count against the address: hosted assistants share theirs.
            let peer = parts.extensions.get::<ConnectInfo<SocketAddr>>();
            let client = client_from(app, peer.map(|peer| peer.0), &parts.headers);
            return Err(match outside_refused(app, client).await {
                Some(wait) => Refusal::TooMany(wait),
                None => refusal,
            });
        }
    };
    count(app, "requests", &connection, settings.requests_per_minute)
        .await
        .map_err(Refusal::TooMany)?;

    let own = as_person(app, &connection)
        .await?
        .ok_or_else(|| Refusal::SignIn(challenge(origin, &address.path(), true)))?;
    Ok(Caller {
        app: own,
        connection,
        origin: origin.to_owned(),
        settings,
    })
}

/// The app as the person of `connection` sees it; `None` when the account is gone.
async fn as_person(app: &App, connection: &Connection) -> anyhow::Result<Option<App>> {
    let Some(account) = app.store.account_by_id(&connection.user_id).await? else {
        return Ok(None);
    };
    let principal = Principal::from_account(&account)?;
    webagent_issue_reporting::system::note_account(&connection.user_id, principal.administrator());
    let mut own = app.clone();
    own.store = app.store.for_user(&connection.user_id).await?;
    own.identity = Some(Arc::new(Identity {
        username: account["username"].as_str().unwrap_or_default().to_owned(),
        generation: connection.basis.generation.clone(),
        // Checked in full on every request.
        auth_epoch: None,
        kind: CredentialKind::OutsideAgent,
        credential_key: connection.id.clone(),
        credential_record: Vec::new(),
        agent_id: Some(connection.agent_id.clone()),
        principal,
    }));
    Ok(Some(own))
}

/// The open connection of `standing`, or why there is none.
fn closed(
    standing: Option<Standing>,
    challenge: impl FnOnce() -> String,
) -> Result<Connection, Refusal> {
    match standing {
        Some(Standing::Open(connection)) => Ok(*connection),
        Some(Standing::Paused(Pause::AppOff)) => Err(Refusal::Off),
        Some(Standing::Paused(_)) => Err(Refusal::Paused),
        Some(Standing::Ended(_)) | None => Err(Refusal::SignIn(challenge())),
    }
}

/// Count one event of `connection`; the seconds to wait when this minute's `cap` is used.
pub(crate) async fn count(
    app: &App,
    what: &str,
    connection: &Connection,
    cap: u32,
) -> Result<(), u64> {
    let key = format!("outside:{what}:{}", connection.id);
    let at = now();
    if app.login_attempts.hit(key.clone(), cap, 60, at).await {
        return Ok(());
    }
    Err(app.login_attempts.retry_after(&key, cap, at).await.max(1))
}

impl Caller {
    /// The caller behind stored connection `id`, for work the app does by itself. `None` when
    /// the connection or its account is gone. Says nothing about its rights: ask
    /// [`Self::still_open`].
    pub async fn stored(app: &App, origin: String, id: &str) -> anyhow::Result<Option<Self>> {
        let Some(connection) = connection(&app.store, id).await? else {
            return Ok(None);
        };
        let Some(own) = as_person(app, &connection).await? else {
            return Ok(None);
        };
        Ok(Some(Self {
            settings: Settings::live(&app.store.read_access_policy()?),
            app: own,
            connection,
            origin,
        }))
    }

    /// Count a message or a direct call, which start work; the seconds to wait when there were
    /// too many this minute. Reading and cancelling are not counted here.
    pub async fn admit_call(&self) -> Result<(), u64> {
        let cap = self.settings.calls_per_minute;
        count(&self.app, "calls", &self.connection, cap).await
    }

    /// A place for one more answer that waits; `None` when too many are open. Counted apart from
    /// the person's own pages, which a program must not crowd out.
    pub fn slot(&self) -> Option<StreamSlot> {
        stream_slot(&format!("outside:{}", self.connection.user_id))
    }

    /// Whether the connection is still open, for an answer that takes longer: ask every 3
    /// seconds and send nothing more once it is not.
    pub async fn still_open(&self) -> Result<(), Refusal> {
        let connection = &self.connection;
        let standing = still_open(&self.app.store, &connection.id, time()).await?;
        closed(Some(standing), || {
            let address = Address::of_resource(&connection.resource);
            let path = address.map(|address| address.path()).unwrap_or_default();
            challenge(&self.origin, &path, true)
        })
        .map(|_| ())
    }

    /// Tell the engine to look for work now, after a request started or ended some.
    pub async fn wake(&self) {
        webagent_engine::wake::notify(&self.app.control_dir).await;
    }
}

#[cfg(test)]
#[path = "caller_tests.rs"]
mod tests;
