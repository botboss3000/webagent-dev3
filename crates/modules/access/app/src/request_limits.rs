//! Request limits from the access policy's `request_limits` section. Signed-in work is
//! limited per user and messaging calls per token, so it needs no client address; every
//! `/api/` request, and every sign-in request of an outside agent's app, is also limited per
//! address when a trusted front names the client.
use crate::*;
use axum::extract::ConnectInfo;
use std::sync::Mutex as SyncMutex;
use std::time::{Duration, Instant};
use webagent_access_host_storage::AccessRepositoryStore;

/// Policy and settings as read at most every few seconds: the per-address check runs on
/// every API request, and both files are live configuration. The entry belongs to the store
/// root it was read from and serves only that root: an installation has one root, so a
/// request costs one path comparison; tests running side by side each read their own.
struct Cached {
    at: Instant,
    root: std::path::PathBuf,
    limits: webagent_accounts::RequestLimits,
    settings: Value,
}
static CACHE: SyncMutex<Option<Cached>> = SyncMutex::new(None);
const FRESH: Duration = Duration::from_secs(5);

/// The current limits and proxy trust settings; an unreadable policy keeps the defaults rather
/// than turning limits off.
fn current(app: &App) -> (webagent_accounts::RequestLimits, Value) {
    let mut cache = CACHE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(cached) = cache
        .as_ref()
        .filter(|c| c.root == app.store.root && c.at.elapsed() < FRESH)
    {
        return (cached.limits, cached.settings.clone());
    }
    let limits = app
        .store
        .read_access_policy()
        .ok()
        .and_then(|policy| webagent_accounts::RequestLimits::from_policy(&policy).ok())
        .unwrap_or_default();
    let settings = webagent_accounts::trust_settings(&app.store.root).unwrap_or_else(|_| json!({}));
    *cache = Some(Cached {
        at: Instant::now(),
        root: app.store.root.clone(),
        limits,
        settings: settings.clone(),
    });
    (limits, settings)
}

/// A 429 that says when to retry.
fn too_many(retry_after: u64, what: &str) -> Response {
    let mut response = (
        StatusCode::TOO_MANY_REQUESTS,
        Json(json!({
            "error": format!("Too many {what}. Try again in {retry_after} seconds."),
            "retry_after": retry_after,
        })),
    )
        .into_response();
    response
        .headers_mut()
        .insert("retry-after", retry_after.into());
    response
}

/// Count one event; the seconds to wait when its per-minute cap is already used.
async fn over_cap(app: &App, key: String, cap: u32) -> Option<u64> {
    let at = now();
    if app.login_attempts.hit(key.clone(), cap, 60, at).await {
        return None;
    }
    let wait = app.login_attempts.retry_after(&key, cap, at).await.max(1);
    webagent_notifications_host_storage::alert(&app.store.app_pool, "rate_limited");
    Some(wait)
}

/// Count one event; the 429 to return when its per-minute cap is already used.
async fn count(app: &App, key: String, cap: u32, what: &str) -> Option<Response> {
    let wait = over_cap(app, key, cap).await?;
    Some(too_many(wait, what))
}

/// The per-user cap a signed-in request falls under: chat sends, messages to the people of a chat,
/// requests for help and uploads.
pub fn user_lane(method: &axum::http::Method, path: &str) -> Option<&'static str> {
    if method != axum::http::Method::POST {
        return None;
    }
    let parts: Vec<&str> = path.trim_matches('/').split('/').collect();
    match parts.as_slice() {
        ["messages"] | ["sessions", _, "messages"] => Some("chat_send"),
        ["sessions", _, "people-messages"] => Some("people_send"),
        ["sessions", _, "help"] => Some("help"),
        ["sessions", _, "attachments"] | ["sessions", _, "attachments", _, "describe"] => {
            Some("upload")
        }
        _ => None,
    }
}

/// Called by `auth` once the user is known; `path` is relative to `/api/v3`.
pub async fn signed_in(
    app: &App,
    user_id: &str,
    method: &axum::http::Method,
    path: &str,
) -> Option<Response> {
    let lane = user_lane(method, path.strip_prefix("/api/v3").unwrap_or(path))?;
    let (limits, _) = current(app);
    let user = limits.per_user_per_minute;
    let (cap, what) = match lane {
        "chat_send" => (user.chat_send, "messages"),
        "people_send" => (user.people_send, "messages"),
        "help" => (user.help, "requests for help"),
        _ => (user.upload, "uploads"),
    };
    count(app, format!("user:{lane}:{user_id}"), cap, what).await
}

/// Messaging API calls per bearer token; runs after the token is verified.
pub async fn messaging(State(app): State<App>, request: Request, next: Next) -> Response {
    let token = request
        .headers()
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        .unwrap_or("");
    let key = format!("messaging:{:x}", sha2::Sha256::digest(token.as_bytes()));
    let (limits, _) = current(&app);
    if let Some(refused) = count(
        &app,
        key,
        limits.per_user_per_minute.messaging_api,
        "messaging API calls",
    )
    .await
    {
        return refused;
    }
    next.run(request).await
}

/// The client's address: a direct (untrusted) peer, or one a trusted front proves.
/// `None` for unknown clients, such as a trusted proxy's request without the edge's proof.
pub fn proven_client(app: &App, request: &Request) -> Option<std::net::IpAddr> {
    let peer = request
        .extensions()
        .get::<ConnectInfo<std::net::SocketAddr>>()
        .map(|info| info.0);
    client_from(app, peer, request.headers())
}

/// `proven_client` for handlers that extract the peer and headers themselves.
pub fn client_from(
    app: &App,
    peer: Option<std::net::SocketAddr>,
    headers: &axum::http::HeaderMap,
) -> Option<std::net::IpAddr> {
    let (_, settings) = current(app);
    webagent_accounts::client_ip(peer, headers, &settings)
        .ok()
        .filter(|ip| !ip.is_unspecified())
}

/// Whether requests to `path` count against their address: the API, and what works without an
/// account: the sign-in of outside agents' apps and the public card of an agent.
pub fn counted_by_address(path: &str) -> bool {
    ["/api/", "/oauth/", "/.well-known/"]
        .iter()
        .any(|start| path.starts_with(start))
        || (path.starts_with("/agent/") && path.ends_with("/.well-known/agent-card.json"))
}

/// Which count of its address a request belongs to, and how many times the API's cap that count
/// has. One website opened on the Browser page asks for its many files here, so those must not use
/// up what the rest of the app needs; the page has its own limits per person (docs/browser-page.md).
pub fn address_lane(path: &str) -> (&'static str, u32) {
    if path.starts_with("/api/v3/browser/page/") {
        ("browser-page", 10)
    } else {
        ("api", 1)
    }
}

/// Every counted request from an address a trusted front names, and its pairing attempts.
pub async fn per_address(State(app): State<App>, request: Request, next: Next) -> Response {
    if counted_by_address(request.uri().path()) {
        if let Some(client) = proven_client(&app, &request) {
            let group = webagent_accounts::client_group(client);
            let (limits, _) = current(&app);
            if request.uri().path() == "/api/v3/harness-bridge/pair" {
                if let Some(refused) = count(
                    &app,
                    format!("address:pairing:{group}"),
                    limits.per_address_per_minute.pairing,
                    "pairing attempts",
                )
                .await
                {
                    return refused;
                }
            }
            let (lane, factor) = address_lane(request.uri().path());
            if let Some(refused) = count(
                &app,
                format!("address:{lane}:{group}"),
                limits.per_address_per_minute.api.saturating_mul(factor),
                "requests",
            )
            .await
            {
                return refused;
            }
        }
    }
    next.run(request).await
}

/// Count one request to an outside agent's address (`/agent/`) that brought no valid token; the
/// seconds to wait once the address used its cap. Only these count there, because hosted
/// assistants share their addresses, and apart from the address's other requests.
pub async fn outside_refused(app: &App, client: Option<std::net::IpAddr>) -> Option<u64> {
    let group = webagent_accounts::client_group(client?);
    let (limits, _) = current(app);
    let cap = limits.per_address_per_minute.api;
    over_cap(app, format!("address:outside:{group}"), cap).await
}

/// Wrong pairing codes are capped per client address, and all clients together get ten
/// times that, so one sender cannot lock pairing for everyone. Unknown clients share one key.
const PAIRING_GLOBAL_FACTOR: u32 = 10;
fn pairing_keys(client: Option<std::net::IpAddr>) -> [String; 2] {
    let client = client.map_or_else(
        || "unknown".to_owned(),
        |ip| webagent_accounts::client_group(ip).to_string(),
    );
    [
        format!("pairing:failures:{client}"),
        "pairing:failures".to_owned(),
    ]
}

/// Seconds to wait while this client's, or everyone's, wrong pairing codes used their cap.
pub async fn pairing_wait(app: &App, client: Option<std::net::IpAddr>) -> u64 {
    let (limits, _) = current(app);
    let cap = limits.pairing_failures_per_minute;
    let [own, all] = pairing_keys(client);
    let now = now();
    let own = app.login_attempts.retry_after(&own, cap, now).await;
    let all = app
        .login_attempts
        .retry_after(&all, cap.saturating_mul(PAIRING_GLOBAL_FACTOR), now)
        .await;
    own.max(all)
}

/// Count one new account against the shared daily cap; false once today's cap is used.
#[cfg(any(test, feature = "test-support"))]
pub async fn new_account_admitted(app: &App) -> bool {
    let (limits, _) = current(app);
    app.login_attempts
        .hit_shared(
            "new_accounts".into(),
            limits.new_accounts_per_day,
            86_400,
            now(),
        )
        .await
}

/// The current request limits (cached for a few seconds, defaults when unreadable).
pub fn limits(app: &App) -> webagent_accounts::RequestLimits {
    current(app).0
}

/// Record one wrong pairing code against the client's cap and the shared ceiling.
pub async fn pairing_failed(app: &App, client: Option<std::net::IpAddr>) {
    let (limits, _) = current(app);
    let cap = limits.pairing_failures_per_minute;
    let [own, all] = pairing_keys(client);
    let now = now();
    app.login_attempts.hit(own, cap, 60, now).await;
    app.login_attempts
        .hit_shared(all, cap.saturating_mul(PAIRING_GLOBAL_FACTOR), 60, now)
        .await;
}

/// Open live-update streams one user may hold at once: each polls the database several times
/// a second, so the count is what bounds a user's background load.
pub const STREAMS_PER_USER: usize = 32;
static STREAMS: SyncMutex<Option<std::collections::HashMap<String, usize>>> = SyncMutex::new(None);

/// One open stream; dropping it (the stream ends or the client goes away) frees the slot.
pub struct StreamSlot(String);
impl Drop for StreamSlot {
    fn drop(&mut self) {
        let mut streams = STREAMS.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(map) = streams.as_mut() {
            if let Some(count) = map.get_mut(&self.0) {
                *count -= 1;
                if *count == 0 {
                    map.remove(&self.0);
                }
            }
        }
    }
}

/// A slot for one more open stream, or `None` once the user holds `STREAMS_PER_USER`.
pub fn stream_slot(user: &str) -> Option<StreamSlot> {
    let mut streams = STREAMS.lock().unwrap_or_else(|p| p.into_inner());
    let count = streams
        .get_or_insert_with(Default::default)
        .entry(user.to_owned())
        .or_insert(0);
    if *count >= STREAMS_PER_USER {
        return None;
    }
    *count += 1;
    Some(StreamSlot(user.to_owned()))
}
