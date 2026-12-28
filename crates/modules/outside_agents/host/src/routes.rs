//! The addresses an outside agent's app uses to introduce itself and to get, renew and give up
//! its tokens (RFC 6749, 7009, 7591, 8414 and 9728). Nobody is signed in here: a code with its
//! secret, or a token, is the proof. While the app-wide switch is off, or this installation has
//! no public https address, the documents and the registration do not exist and no tokens are
//! given; giving a connection up always works.
use crate::clients::{admit_setup, register};
use crate::tokens::{exchange, refresh, revoke, Exchange, Refresh, Refusal};
use crate::{connections, consent, fixed};
use anyhow::Result;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use serde_json::{json, Value};
use std::collections::HashMap;
use webagent_access::outside_access::Settings;
use webagent_access_host_storage::AccessRepositoryStore;
use webagent_accounts::LoginAttempts;
use webagent_app_state::{App, State};
use webagent_outside_agents::{Address, Registration, RegistrationFault};
use webagent_store_host::Store;

const MAX_BODY: usize = 16 * 1024;
/// Seconds an app is asked to wait when no answer can be given now.
const LATER: u64 = 60;

/// What the addresses work with.
pub(crate) struct Door<'a> {
    pub store: &'a Store,
    pub attempts: &'a LoginAttempts,
    /// `https://host`, never a default: a wrong one would name another server's tokens.
    pub origin: Option<String>,
    pub now: u64,
}

impl<'a> Door<'a> {
    pub(crate) fn live(app: &'a App) -> Self {
        Self {
            store: &app.store,
            attempts: &app.login_attempts,
            origin: webagent_push::public_origin(),
            now: webagent_host_core::now(),
        }
    }

    /// The settings and the public address while outside agents may connect at all.
    pub(crate) fn open(&self) -> Result<Option<(Settings, &str)>> {
        let settings = Settings::live(&self.store.read_access_policy()?);
        Ok(self
            .origin
            .as_deref()
            .filter(|_| settings.enabled)
            .map(|origin| (settings, origin)))
    }

    pub(crate) fn time(&self) -> i64 {
        i64::try_from(self.now).unwrap_or(i64::MAX)
    }

    /// What an app reads first: which sign-in an address uses. The same for every well-formed
    /// agent name, so it does not tell which agents exist.
    pub fn resource_document(&self, path: &str) -> Result<Response> {
        let (Some((_, origin)), Some(address)) = (self.open()?, Address::of_path(path)) else {
            return Ok(not_found());
        };
        Ok(Json(json!({
            "resource": address.url(origin),
            "authorization_servers": [origin],
            "scopes_supported": ["agent"],
            "bearer_methods_supported": ["header"],
        }))
        .into_response())
    }

    /// How to sign in here.
    pub fn server_document(&self) -> Result<Response> {
        let Some((_, origin)) = self.open()? else {
            return Ok(not_found());
        };
        Ok(Json(json!({
            "issuer": origin,
            "authorization_endpoint": format!("{origin}/oauth/authorize"),
            "token_endpoint": format!("{origin}/oauth/token"),
            "registration_endpoint": format!("{origin}/oauth/register"),
            "revocation_endpoint": format!("{origin}/oauth/revoke"),
            "response_types_supported": ["code"],
            "response_modes_supported": ["query"],
            "grant_types_supported": ["authorization_code", "refresh_token"],
            "code_challenge_methods_supported": ["S256"],
            "token_endpoint_auth_methods_supported": ["none"],
            "revocation_endpoint_auth_methods_supported": ["none"],
            "client_id_metadata_document_supported": true,
            "authorization_response_iss_parameter_supported": true,
            "scopes_supported": ["agent", "offline_access"],
        }))
        .into_response())
    }

    pub async fn register(&self, body: &[u8]) -> Result<Response> {
        let Some((settings, _)) = self.open()? else {
            return Ok(not_found());
        };
        if let Err(wait) = admit_setup(self.attempts, settings.setups_per_minute, self.now).await {
            let status = StatusCode::TOO_MANY_REQUESTS;
            return Ok(later(status, "temporarily_unavailable", wait));
        }
        let sent = serde_json::from_slice(body).unwrap_or(Value::Null);
        let registration = match Registration::read(&sent) {
            Ok(registration) => registration,
            Err(fault) => {
                // Says why without the app's own words. The cap above bounds these lines.
                tracing::warn!(
                    ?fault,
                    "The registration of an outside agent's app was refused"
                );
                let (error, text) = match fault {
                    RegistrationFault::Metadata => (
                        "invalid_client_metadata",
                        "Send a JSON object; client_name is a text",
                    ),
                    RegistrationFault::NoAddresses => (
                        "invalid_redirect_uri",
                        "redirect_uris is missing or not a list of addresses",
                    ),
                    RegistrationFault::TooManyAddresses(_) => (
                        "invalid_redirect_uri",
                        "redirect_uris takes at most 20 addresses, 3072 bytes together",
                    ),
                    RegistrationFault::NoUsableAddress(_) => (
                        "invalid_redirect_uri",
                        "No address in redirect_uris can be used: send https with a host name, \
                         or http on localhost, 127.0.0.1 or [::1]",
                    ),
                };
                return Ok(refused(error, text));
            }
        };
        let answer = json!({
            "client_id": register(self.store, &registration)?,
            "client_name": registration.name,
            "redirect_uris": registration.return_addresses,
            "token_endpoint_auth_method": "none",
            "grant_types": ["authorization_code", "refresh_token"],
            "response_types": ["code"],
        });
        Ok(uncached(
            (StatusCode::CREATED, Json(answer)).into_response(),
        ))
    }

    pub async fn token(&self, body: &[u8]) -> Result<Response> {
        if self.open()?.is_none() {
            return Ok(unavailable());
        }
        let Some(form) = Form::read(body) else {
            return Ok(refused("invalid_request", "A field is sent twice"));
        };
        let missing = |name: &str| refused("invalid_request", &format!("{name} is missing"));
        macro_rules! field {
            ($name:literal) => {
                match form.get($name) {
                    Some(value) => value,
                    None => return Ok(missing($name)),
                }
            };
        }
        let result = match field!("grant_type") {
            "authorization_code" => {
                let sent = Exchange {
                    code: field!("code"),
                    client_id: field!("client_id"),
                    redirect_uri: field!("redirect_uri"),
                    verifier: field!("code_verifier"),
                    resource: field!("resource"),
                };
                exchange(self.store, &sent, self.time()).await?
            }
            "refresh_token" => {
                let sent = Refresh {
                    token: field!("refresh_token"),
                    client_id: field!("client_id"),
                    resource: form.get("resource"),
                };
                refresh(self.store, &sent, self.time()).await?
            }
            _ => {
                let text = "grant_type is authorization_code or refresh_token";
                return Ok(refused("unsupported_grant_type", text));
            }
        };
        Ok(match result {
            Ok(tokens) => uncached(
                Json(json!({
                    "access_token": tokens.access,
                    "token_type": "Bearer",
                    "expires_in": tokens.expires_in,
                    "refresh_token": tokens.refresh,
                    "scope": "agent",
                }))
                .into_response(),
            ),
            Err(Refusal::InvalidGrant) => refused(
                "invalid_grant",
                "The code or token is not valid any more, or not for this app. Connect again.",
            ),
            Err(Refusal::InvalidTarget) => refused(
                "invalid_target",
                "It was given for another agent or another way to use it",
            ),
            Err(Refusal::TooMany(most)) => refused(
                "invalid_grant",
                &format!(
                    "This account already has {most} connections. Cancel one under \
                     Manage account, Connected agents."
                ),
            ),
            Err(Refusal::Unavailable) => unavailable(),
        })
    }

    pub async fn revoke(&self, body: &[u8]) -> Result<Response> {
        let Some(token) = Form::read(body).and_then(|mut form| form.0.remove("token")) else {
            return Ok(refused("invalid_request", "Send one token"));
        };
        revoke(self.store, &token, self.time()).await?;
        Ok(uncached(StatusCode::OK.into_response()))
    }
}

/// The fields of a form-encoded body; none when one is sent twice (RFC 6749, 3.2). An empty
/// field counts as not sent.
struct Form(HashMap<String, String>);

impl Form {
    fn read(body: &[u8]) -> Option<Self> {
        let mut fields = HashMap::new();
        for (name, value) in url::form_urlencoded::parse(body) {
            if fields
                .insert(name.into_owned(), value.into_owned())
                .is_some()
            {
                return None;
            }
        }
        fields.retain(|_, value| !value.is_empty());
        Some(Self(fields))
    }

    fn get(&self, name: &str) -> Option<&str> {
        self.0.get(name).map(String::as_str)
    }
}

pub(crate) fn uncached(mut response: Response) -> Response {
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

pub(crate) fn not_found() -> Response {
    (StatusCode::NOT_FOUND, Json(json!({"error": "Not found"}))).into_response()
}

fn refused(error: &str, description: &str) -> Response {
    let body = json!({"error": error, "error_description": description});
    uncached((StatusCode::BAD_REQUEST, Json(body)).into_response())
}

fn later(status: StatusCode, error: &str, wait: u64) -> Response {
    let mut response = uncached((status, Json(json!({"error": error}))).into_response());
    let headers = response.headers_mut();
    headers.insert(header::RETRY_AFTER, HeaderValue::from(wait));
    response
}

/// For everything that may pass by itself. Never `invalid_grant`: an app that reads that throws
/// its connection away.
fn unavailable() -> Response {
    let status = StatusCode::SERVICE_UNAVAILABLE;
    later(status, "temporarily_unavailable", LATER)
}

fn answer(result: Result<Response>) -> Response {
    result.unwrap_or_else(|error| failed(&error))
}

pub(crate) fn failed(error: &anyhow::Error) -> Response {
    tracing::warn!(%error, "An outside agent's sign-in request failed");
    unavailable()
}

async fn resource_document(State(app): State<App>, Path(path): Path<String>) -> Response {
    answer(Door::live(&app).resource_document(&path))
}

async fn server_document(State(app): State<App>) -> Response {
    answer(Door::live(&app).server_document())
}

async fn register_app(State(app): State<App>, body: Bytes) -> Response {
    answer(Door::live(&app).register(&body).await)
}

async fn token(State(app): State<App>, body: Bytes) -> Response {
    answer(Door::live(&app).token(&body).await)
}

async fn revoke_token(State(app): State<App>, body: Bytes) -> Response {
    answer(Door::live(&app).revoke(&body).await)
}

/// The routes that need no sign-in, at the root of the public address.
pub fn public_router() -> Router<App> {
    Router::new()
        .route(
            "/.well-known/oauth-protected-resource/{*path}",
            get(resource_document),
        )
        .route(
            "/.well-known/oauth-authorization-server",
            get(server_document),
        )
        .route("/oauth/register", post(register_app))
        .route("/oauth/token", post(token))
        .route("/oauth/revoke", post(revoke_token))
        .route("/oauth/authorize", get(consent::page))
        .route("/api/v3/oauth/consent/preview", post(consent::preview))
        .route("/api/v3/oauth/consent/agents", post(crate::find::agents))
        .route("/api/v3/oauth/consent/icon", post(crate::icon::icon))
        .route(
            "/api/v3/agent-names/{name}",
            get(crate::find::agent_of_link),
        )
        .route(
            "/api/v3/oauth/consent/visitor",
            post(crate::visitor::visitor),
        )
        .layer(DefaultBodyLimit::max(MAX_BODY))
        .merge(crate::handover::router())
}

/// The routes behind the ordinary sign-in: the person's Allow, their fixed tokens, the lists with Cancel, and "Let it
/// continue" after a Stop and the asking app's picture, which the page a link opened for a visitor
/// may use too.
pub fn signed_in_router() -> Router<App> {
    Router::new()
        .route("/oauth/consent/approve", post(consent::approve))
        .route("/outside-connections", get(connections::list))
        .route("/outside-connections/{id}", delete(connections::cancel))
        .route("/outside-tokens", post(fixed::create))
        .route("/outside-tokens/ways/{agent}", get(fixed::ways))
        .route("/outside-tokens/{id}/replace", post(fixed::replace))
        .route(
            "/outside-agents/agents/{agent}/connections",
            get(connections::list_of),
        )
        .route(
            "/outside-agents/agents/{agent}/connections/{id}",
            delete(connections::cancel_of),
        )
        .route(
            "/outside-agents/chats/{sid}/continue",
            post(crate::hold::continue_client),
        )
        .route(
            "/outside-agents/chats/{sid}/icon",
            get(crate::icon::chat_icon),
        )
        .layer(DefaultBodyLimit::max(MAX_BODY))
}
