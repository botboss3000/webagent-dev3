//! A website's live connection (WebSocket). Where to, with which cookies and under which name
//! comes in an ordinary request, which gets a ticket for one use within 15 seconds; the person's
//! browser then connects with the ticket. After both handshakes the bytes only pass through.
use crate::hop::own_hosts;
use crate::limiter::{shared, Place};
use crate::{address, admitted, agent_of, available, on_website, person, refused, Caller};
use axum::body::Body;
use axum::extract::{Extension, Query, Request};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use hyper_util::rt::TokioIo;
use serde::Deserialize;
use serde_json::json;
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio_util::sync::CancellationToken;
use webagent_app_state::{App, State};
use webagent_browser::limits::Limits;
use webagent_host_core::ApiError;

const TICKET: Duration = Duration::from_secs(15);
const MAX_TICKETS: usize = 512;
const HANDSHAKE: Duration = Duration::from_secs(20);
/// A connection with nothing either way for this long is closed.
const IDLE: Duration = Duration::from_secs(600);
/// What the two sides agree between themselves.
const AGREED: [&str; 4] = [
    "sec-websocket-key",
    "sec-websocket-version",
    "sec-websocket-protocol",
    "sec-websocket-extensions",
];

#[derive(Deserialize)]
pub(crate) struct Wanted {
    url: String,
    #[serde(default)]
    origin: String,
    #[serde(default)]
    cookie: String,
    #[serde(default)]
    agent: String,
}

struct Ticket {
    user: String,
    /// The agent of a ticket for the chat on a website, which only [`connect_from_website`] takes.
    website: Option<String>,
    url: reqwest::Url,
    wanted: Wanted,
    issued: Instant,
    place: Place,
}

static TICKETS: LazyLock<Mutex<HashMap<String, Ticket>>> = LazyLock::new(Mutex::default);

fn tickets() -> std::sync::MutexGuard<'static, HashMap<String, Ticket>> {
    TICKETS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `wss://…` as the https address its handshake goes to; `None` for anything else.
fn handshake_address(url: &str) -> Option<reqwest::Url> {
    let rest = |scheme: &str| {
        url.get(..scheme.len())
            .filter(|start| start.eq_ignore_ascii_case(scheme))
            .map(|_| &url[scheme.len()..])
    };
    let address = if let Some(rest) = rest("wss://") {
        format!("https://{rest}")
    } else {
        format!("http://{}", rest("ws://")?)
    };
    address.parse().ok()
}

pub(crate) async fn ticket(
    Extension(app): Caller,
    headers: HeaderMap,
    Json(wanted): Json<Wanted>,
) -> Result<Response, ApiError> {
    let user = admitted(&app, &headers).await?;
    let website = if on_website(person(&app)?) {
        Some(agent_of(&headers)?.to_owned())
    } else {
        None
    };
    let Some(url) =
        handshake_address(&wanted.url).filter(|url| address::allowed(url, &own_hosts()))
    else {
        // Not 403, which tells the page that the person may not browse here at all.
        return Ok(StatusCode::UNPROCESSABLE_ENTITY.into_response());
    };
    let (limiter, limits) = (shared(), Limits::live().page);
    let busy = StatusCode::TOO_MANY_REQUESTS;
    let host = url.host_str().unwrap_or("").to_owned();
    if limiter.ask(&user, &host, &limits) != Some(Duration::ZERO) {
        return Ok(busy.into_response());
    }
    let mut tickets = tickets();
    tickets.retain(|_, ticket| ticket.issued.elapsed() < TICKET);
    if tickets.len() >= MAX_TICKETS {
        return Ok(busy.into_response());
    }
    let Some(place) = limiter.place(&user, Some(limits.live_connections as usize)) else {
        return Ok(busy.into_response());
    };
    let id = uuid::Uuid::new_v4().simple().to_string();
    tickets.insert(
        id.clone(),
        Ticket {
            user,
            website,
            url,
            wanted,
            issued: Instant::now(),
            place,
        },
    );
    Ok(Json(json!({"ticket": id})).into_response())
}

/// The ticket `id` when it is still good and `whose` is true of it; used up either way.
fn redeem(id: &str, whose: impl Fn(&Ticket) -> bool) -> Option<Ticket> {
    tickets()
        .remove(id)
        .filter(|ticket| ticket.issued.elapsed() < TICKET && whose(ticket))
}

/// The handshake as the website gets it.
fn asked(wanted: &Wanted, theirs: &HeaderMap) -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(header::CONNECTION, HeaderValue::from_static("Upgrade"));
    headers.insert(header::UPGRADE, HeaderValue::from_static("websocket"));
    for name in AGREED {
        if let Some(value) = theirs.get(name) {
            headers.insert(name, value.clone());
        }
    }
    for (name, value) in [
        (header::ORIGIN, &wanted.origin),
        (header::COOKIE, &wanted.cookie),
        (header::USER_AGENT, &wanted.agent),
    ] {
        if let (false, Ok(value)) = (value.is_empty(), HeaderValue::from_str(value)) {
            headers.insert(name, value);
        }
    }
    headers
}

fn text(headers: &HeaderMap, name: header::HeaderName) -> Option<&str> {
    headers.get(name).and_then(|value| value.to_str().ok())
}

pub(crate) async fn connect(
    Extension(app): Caller,
    Query(query): Query<HashMap<String, String>>,
    request: Request,
) -> Result<Response, ApiError> {
    let user = person(&app)?.user_id();
    if !from_the_app(&app, &request) {
        return Err(refused());
    }
    let ticket = query
        .get("ticket")
        .and_then(|id| redeem(id, |ticket| ticket.website.is_none() && ticket.user == user))
        .ok_or_else(refused)?;
    join_up(&app, ticket, request).await
}

/// The same from the chat on a website. The ticket was given to a page that proved who it is, at
/// most 15 seconds ago; whether that person still has the browser is read again.
pub(crate) async fn connect_from_website(
    State(app): State<App>,
    Query(query): Query<HashMap<String, String>>,
    request: Request,
) -> Result<Response, ApiError> {
    if !from_the_app(&app, &request) {
        return Err(refused());
    }
    let ticket = query
        .get("ticket")
        .and_then(|id| redeem(id, |ticket| ticket.website.is_some()))
        .ok_or_else(refused)?;
    let agent = ticket.website.as_deref().unwrap_or_default();
    if !matches!(available(&app.store, &ticket.user, agent).await, Ok(true)) {
        return Err(refused());
    }
    join_up(&app, ticket, request).await
}

/// Whether a page of this app asks, the chat's frame on a website included.
fn from_the_app(app: &App, request: &Request) -> bool {
    // Browsers send this header with every such connection and pages cannot change it, so another
    // website's page cannot use the person's sign-in here.
    let origin = text(request.headers(), header::ORIGIN);
    let host = text(request.headers(), header::HOST).unwrap_or("");
    origin.is_some() && webagent_accounts::valid_origin(origin, host, app.secure)
}

async fn join_up(app: &App, ticket: Ticket, request: Request) -> Result<Response, ApiError> {
    let Some(client) = address::client() else {
        return Ok(StatusCode::BAD_GATEWAY.into_response());
    };
    Ok(tunnel(client, ticket, request, app.stop.clone()).await)
}

/// Shakes hands with the website, then with the person's browser, and joins the two until either
/// ends or the app stops.
async fn tunnel(
    client: &reqwest::Client,
    ticket: Ticket,
    mut request: Request,
    stop: CancellationToken,
) -> Response {
    let failed = || StatusCode::BAD_GATEWAY.into_response();
    let Some(near) = request
        .extensions_mut()
        .remove::<hyper::upgrade::OnUpgrade>()
    else {
        return StatusCode::UPGRADE_REQUIRED.into_response();
    };
    let sent = client
        .get(ticket.url.clone())
        .headers(asked(&ticket.wanted, request.headers()))
        .send();
    let sent = tokio::time::timeout(HANDSHAKE, sent);
    let Some(Ok(Ok(answer))) = stop.run_until_cancelled(sent).await else {
        return failed();
    };
    if answer.status() != StatusCode::SWITCHING_PROTOCOLS {
        return failed();
    }
    let mut response = Response::new(Body::empty());
    *response.status_mut() = StatusCode::SWITCHING_PROTOCOLS;
    let headers = response.headers_mut();
    headers.insert(header::CONNECTION, HeaderValue::from_static("Upgrade"));
    headers.insert(header::UPGRADE, HeaderValue::from_static("websocket"));
    for name in [
        "sec-websocket-accept",
        "sec-websocket-protocol",
        "sec-websocket-extensions",
    ] {
        if let Some(value) = answer.headers().get(name) {
            headers.insert(name, value.clone());
        }
    }
    let Ok(far) = answer.upgrade().await else {
        return failed();
    };
    tokio::spawn(async move {
        let joined = async {
            if let Ok(Ok(near)) = tokio::time::timeout(HANDSHAKE, near).await {
                join(TokioIo::new(near), far, &ticket.user).await;
            }
        };
        let _ = stop.run_until_cancelled(joined).await;
        drop(ticket);
    });
    response
}

/// Passes bytes both ways until one side ends; the other then has two seconds for its last ones.
async fn join(
    near: impl AsyncRead + AsyncWrite + Unpin,
    far: impl AsyncRead + AsyncWrite + Unpin,
    user: &str,
) {
    let (near_read, near_write) = tokio::io::split(near);
    let (far_read, far_write) = tokio::io::split(far);
    let up = pass(near_read, far_write, user);
    let down = pass(far_read, near_write, user);
    tokio::pin!(up, down);
    let last = Duration::from_secs(2);
    tokio::select! {
        () = &mut up => { let _ = tokio::time::timeout(last, down).await; }
        () = &mut down => { let _ = tokio::time::timeout(last, up).await; }
    }
}

async fn pass(mut from: impl AsyncRead + Unpin, mut to: impl AsyncWrite + Unpin, user: &str) {
    let mut part = vec![0; 16 * 1024];
    while let Ok(Ok(read @ 1..)) = tokio::time::timeout(IDLE, from.read(&mut part)).await {
        shared().spent(user, read);
        if to.write_all(&part[..read]).await.is_err() || to.flush().await.is_err() {
            break;
        }
    }
    let _ = to.shutdown().await;
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn wanted(url: &str) -> Wanted {
        Wanted {
            url: url.into(),
            origin: "https://site.example".into(),
            cookie: "a=1".into(),
            agent: String::new(),
        }
    }

    #[test]
    fn only_live_addresses_are_taken() {
        let to = |url| handshake_address(url).map(|url| url.to_string());
        assert_eq!(
            to("wss://site.example/a?b").as_deref(),
            Some("https://site.example/a?b")
        );
        assert_eq!(
            to("WS://site.example").as_deref(),
            Some("http://site.example/")
        );
        for url in ["https://site.example", "wss:", "ws", "é"] {
            assert_eq!(to(url), None, "{url}");
        }
    }

    #[test]
    fn a_ticket_works_once_and_only_for_its_person() {
        let hers = |ticket: &Ticket| ticket.user == "live-test";
        let issue = |id: &str, issued| {
            let place = shared().place("live-test", Some(9)).unwrap();
            let ticket = Ticket {
                user: "live-test".into(),
                website: None,
                url: "https://site.example/".parse().unwrap(),
                wanted: wanted("wss://site.example/"),
                issued,
                place,
            };
            tickets().insert(id.into(), ticket);
        };
        issue("live-1", Instant::now());
        assert!(redeem("live-1", hers).is_some());
        assert!(redeem("live-1", hers).is_none());
        issue("live-2", Instant::now());
        assert!(redeem("live-2", |ticket| ticket.user == "somebody-else").is_none());
        assert!(redeem("live-2", hers).is_none());
        if let Some(earlier) = Instant::now().checked_sub(TICKET) {
            issue("live-3", earlier);
            assert!(redeem("live-3", hers).is_none());
        }
    }

    #[test]
    fn the_website_gets_its_own_cookies_and_never_the_apps() {
        let mut theirs = HeaderMap::new();
        theirs.insert("cookie", "v3_session=secret".parse().unwrap());
        theirs.insert("origin", "https://app.example".parse().unwrap());
        theirs.insert("sec-websocket-key", "k".parse().unwrap());
        let sent = asked(&wanted("wss://site.example/"), &theirs);
        assert_eq!(sent["cookie"], "a=1");
        assert_eq!(sent["origin"], "https://site.example");
        assert_eq!(sent["sec-websocket-key"], "k");
        assert!(!sent.contains_key("user-agent"));
    }

    /// Reads one message head.
    async fn head(stream: &mut (impl AsyncRead + Unpin)) -> String {
        let mut got = Vec::new();
        while !got.ends_with(b"\r\n\r\n") {
            got.push(stream.read_u8().await.unwrap());
        }
        String::from_utf8(got).unwrap()
    }

    #[tokio::test]
    async fn a_live_connection_is_agreed_with_both_sides_and_ends_with_the_app() {
        let site = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let to = site.local_addr().unwrap();
        let app = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = app.local_addr().unwrap();
        let stop = tokio_util::sync::CancellationToken::new();
        let stopping = stop.clone();
        let handler = move |request: Request| {
            let stop = stopping.clone();
            async move {
                let client = address::builder()
                    .resolve("site.example", to)
                    .build()
                    .unwrap();
                let ticket = Ticket {
                    user: "tunnel-test".into(),
                    website: None,
                    url: format!("http://site.example:{}/live", to.port())
                        .parse()
                        .unwrap(),
                    wanted: wanted("ws://site.example/live"),
                    issued: Instant::now(),
                    place: shared().place("tunnel-test", Some(1)).unwrap(),
                };
                tunnel(&client, ticket, request, stop).await
            }
        };
        let router = axum::Router::new().route("/", axum::routing::get(handler));
        let served = tokio::spawn(async move { axum::serve(app, router).await });
        let mut person = tokio::net::TcpStream::connect(at).await.unwrap();
        person
            .write_all(b"GET / HTTP/1.1\r\nhost: app\r\nconnection: Upgrade\r\nupgrade: websocket\r\nsec-websocket-key: k\r\nsec-websocket-version: 13\r\ncookie: v3_session=secret\r\n\r\n")
            .await
            .unwrap();
        let (mut site, _) = site.accept().await.unwrap();
        let asked = head(&mut site).await.to_ascii_lowercase();
        assert!(asked.starts_with("get /live "), "{asked}");
        assert!(asked.contains("sec-websocket-key: k") && asked.contains("cookie: a=1"));
        assert!(!asked.contains("secret"), "{asked}");
        site.write_all(b"HTTP/1.1 101 Switching Protocols\r\nconnection: Upgrade\r\nupgrade: websocket\r\nsec-websocket-accept: yes\r\n\r\nhi")
            .await
            .unwrap();
        let answer = head(&mut person).await.to_ascii_lowercase();
        assert!(
            answer.starts_with("http/1.1 101 ") && answer.contains("sec-websocket-accept: yes")
        );
        let mut two = [0; 2];
        person.read_exact(&mut two).await.unwrap();
        assert_eq!(&two, b"hi");
        person.write_all(b"yo").await.unwrap();
        site.read_exact(&mut two).await.unwrap();
        assert_eq!(&two, b"yo");
        // The app stops: both sides end at once, and the person's place is free again.
        stop.cancel();
        let ended = tokio::time::timeout(Duration::from_secs(5), site.read(&mut two));
        assert_eq!(ended.await.unwrap().unwrap_or(0), 0);
        assert!(shared().place("tunnel-test", Some(1)).is_some());
        served.abort();
    }

    #[tokio::test]
    async fn bytes_pass_both_ways_and_the_last_ones_arrive() {
        let (mut person, near) = tokio::io::duplex(64);
        let (mut site, far) = tokio::io::duplex(64);
        let joined = tokio::spawn(async move { join(near, far, "join-test").await });
        person.write_all(b"hello").await.unwrap();
        let mut five = [0; 5];
        site.read_exact(&mut five).await.unwrap();
        assert_eq!(&five, b"hello");
        site.write_all(b"bye").await.unwrap();
        drop(site);
        let mut rest = Vec::new();
        person.read_to_end(&mut rest).await.unwrap();
        assert_eq!(rest, b"bye");
        joined.await.unwrap();
    }
}
