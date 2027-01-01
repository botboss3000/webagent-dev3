//! A website's live connection (WebSocket). Where to, with which cookies and under which name
//! comes in an ordinary request, which gets a ticket for one use within 15 seconds; the person's
//! browser then connects with the ticket. After both handshakes the bytes only pass through. A
//! visitor's connection is checked again when it connects and while it is open.
use crate::hop::{own_hosts, MAX_HEADERS};
use crate::limiter::{shared, Counts, Place};
use crate::{address, admitted, available, on_website, person, refused, standing, visitors};
use crate::{Asker, Caller, Peer, Standing};
use axum::body::Body;
use axum::extract::{Extension, Query, Request};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use hyper_util::rt::TokioIo;
use serde::Deserialize;
use serde_json::json;
use std::collections::HashMap;
use std::future::Future;
use std::mem::size_of;
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio_util::sync::CancellationToken;
use webagent_app_state::{App, State};
use webagent_browser::visitors::Purpose;
use webagent_host_core::ApiError;
use webagent_store_host::Store;

const TICKET: Duration = Duration::from_secs(15);
const MAX_TICKETS: usize = 512;
const HANDSHAKE: Duration = Duration::from_secs(20);
/// A connection with nothing either way for this long is closed.
const IDLE: Duration = Duration::from_secs(600);
/// How often a visitor's open connection is checked again.
const RECHECK: Duration = Duration::from_secs(15);
/// The longest a visitor's connection stays open; the website's page then asks for a new one.
const LONGEST: Duration = Duration::from_secs(30 * 60);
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
    /// As in a request ([`crate::hop::Ask`]).
    #[serde(default)]
    chats: Vec<String>,
}

struct Ticket {
    asker: Asker,
    counts: Counts,
    /// For the chat on a website: only [`connect_from_website`] takes it.
    website: bool,
    url: reqwest::Url,
    wanted: Wanted,
    issued: Instant,
    place: Place,
}

impl Wanted {
    /// The bytes that go to the website, and those of the chats, which the ticket keeps too.
    fn size(&self) -> usize {
        let chats = self
            .chats
            .iter()
            .map(|chat| chat.len() + size_of::<String>());
        let sent = [&self.url, &self.origin, &self.cookie, &self.agent];
        sent.iter().map(|part| part.len()).sum::<usize>() + chats.sum::<usize>()
    }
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
    peer: Peer,
    headers: HeaderMap,
    Json(wanted): Json<Wanted>,
) -> Result<Response, ApiError> {
    let asker = admitted(&app, &headers).await?;
    let website = on_website(person(&app)?);
    let Some(url) =
        handshake_address(&wanted.url).filter(|url| address::allowed(url, &own_hosts()))
    else {
        // Not 403, which tells the page that the person may not browse here at all.
        return Ok(StatusCode::UNPROCESSABLE_ENTITY.into_response());
    };
    let (limiter, counts) = (shared(), asker.counts(&app, peer, &headers));
    let busy = StatusCode::TOO_MANY_REQUESTS;
    let host = url.host_str().unwrap_or("").to_owned();
    if limiter.ask(&counts, &host) != Some(Duration::ZERO) {
        return Ok(busy.into_response());
    }
    // What the handshake sends to the website counts like any other request.
    let size = wanted.size();
    if size > MAX_HEADERS {
        return Ok(StatusCode::UNPROCESSABLE_ENTITY.into_response());
    }
    limiter.spent(&counts, size);
    if !still_may(&app.store, &asker, &wanted.chats, &url).await {
        return Ok(StatusCode::UNPROCESSABLE_ENTITY.into_response());
    }
    let mut tickets = tickets();
    tickets.retain(|_, ticket| ticket.issued.elapsed() < TICKET);
    if tickets.len() >= MAX_TICKETS {
        return Ok(busy.into_response());
    }
    let Some(place) = limiter.place(&counts, true) else {
        return Ok(busy.into_response());
    };
    let id = uuid::Uuid::new_v4().simple().to_string();
    tickets.insert(
        id.clone(),
        Ticket {
            asker,
            counts,
            website,
            url,
            wanted,
            issued: Instant::now(),
            place,
        },
    );
    Ok(Json(json!({"ticket": id})).into_response())
}

/// Whether a visitor may have a connection to `url` now. Somebody with an account was admitted
/// when they asked and connects anywhere.
async fn still_may(store: &Store, asker: &Asker, chats: &[String], url: &reqwest::Url) -> bool {
    if !asker.visitor {
        return true;
    }
    let (user, agent) = (&asker.user, &asker.agent);
    // The same account can have become a person's own; its connection then ends all the same.
    let standing = standing(store, user, agent).await;
    if !matches!(standing, Ok((Standing::Visitor, _))) {
        return false;
    }
    let chats: Vec<&str> = chats.iter().map(String::as_str).collect();
    visitors::may_ask(store, user, agent, &chats, url.as_str(), Purpose::Part)
        .await
        .unwrap_or(false)
}

/// Ends when a visitor's open connection may not go on: the site or the browser was taken away,
/// they left the chat it was approved in, or it lasted [`LONGEST`], since a sign-in withdrawn on a
/// website is not seen here.
async fn revoked(store: Store, asker: Asker, chats: Vec<String>, url: reqwest::Url) {
    if !asker.visitor {
        std::future::pending::<()>().await;
    }
    let began = Instant::now();
    while began.elapsed() < LONGEST {
        tokio::time::sleep(RECHECK).await;
        if !still_may(&store, &asker, &chats, &url).await {
            return;
        }
    }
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
        .and_then(|id| redeem(id, |ticket| !ticket.website && ticket.asker.user == user))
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
        .and_then(|id| redeem(id, |ticket| ticket.website))
        .ok_or_else(refused)?;
    let (user, agent) = (&ticket.asker.user, &ticket.asker.agent);
    if !matches!(available(&app.store, user, agent).await, Ok(true)) {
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
    if !still_may(&app.store, &ticket.asker, &ticket.wanted.chats, &ticket.url).await {
        return Err(refused());
    }
    let Some(client) = address::client() else {
        return Ok(StatusCode::BAD_GATEWAY.into_response());
    };
    let revoked = revoked(
        app.store.clone(),
        ticket.asker.clone(),
        ticket.wanted.chats.clone(),
        ticket.url.clone(),
    );
    Ok(tunnel(client, ticket, request, app.stop.clone(), revoked).await)
}

/// Shakes hands with the website, then with the person's browser, and joins the two until either
/// ends, the app stops or `revoked` ends.
async fn tunnel(
    client: &reqwest::Client,
    ticket: Ticket,
    mut request: Request,
    stop: CancellationToken,
    revoked: impl Future<Output = ()> + Send + 'static,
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
                join(TokioIo::new(near), far, &ticket.counts).await;
            }
        };
        tokio::select! {
            () = stop.cancelled() => {}
            () = revoked => {}
            () = joined => {}
        }
        drop(ticket);
    });
    response
}

/// Passes bytes both ways until one side ends; the other then has two seconds for its last ones.
async fn join(
    near: impl AsyncRead + AsyncWrite + Unpin,
    far: impl AsyncRead + AsyncWrite + Unpin,
    counts: &Counts,
) {
    let (near_read, near_write) = tokio::io::split(near);
    let (far_read, far_write) = tokio::io::split(far);
    let up = pass(near_read, far_write, counts);
    let down = pass(far_read, near_write, counts);
    tokio::pin!(up, down);
    let last = Duration::from_secs(2);
    tokio::select! {
        () = &mut up => { let _ = tokio::time::timeout(last, down).await; }
        () = &mut down => { let _ = tokio::time::timeout(last, up).await; }
    }
}

async fn pass(mut from: impl AsyncRead + Unpin, mut to: impl AsyncWrite + Unpin, counts: &Counts) {
    let mut part = vec![0; 16 * 1024];
    while let Ok(Ok(read @ 1..)) = tokio::time::timeout(IDLE, from.read(&mut part)).await {
        shared().spent(counts, read);
        // Counted as it passes: at full speed a day's megabytes can be gone within seconds.
        if !shared().day_left(counts) {
            break;
        }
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
            chats: vec![],
        }
    }

    fn asker(user: &str) -> Asker {
        Asker {
            user: user.into(),
            agent: "one".into(),
            owner: "owner".into(),
            visitor: false,
        }
    }

    fn counts(user: &str) -> Counts {
        let limits = webagent_browser::limits::PageLimits {
            live_connections: 1,
            ..Default::default()
        };
        Counts::person(user, &limits)
    }

    #[test]
    fn everything_the_handshake_sends_is_measured() {
        let mut big = wanted("wss://site.example/");
        assert!(big.size() < 100);
        for field in [&mut big.cookie, &mut big.origin, &mut big.agent] {
            *field = "a".repeat(MAX_HEADERS / 3 + 1);
        }
        assert!(big.size() > MAX_HEADERS);
        let mut many = wanted("wss://site.example/");
        many.chats = vec![String::new(); MAX_HEADERS];
        assert!(many.size() > MAX_HEADERS);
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

    #[tokio::test]
    async fn a_connection_ends_as_soon_as_the_day_is_used_up() {
        let limits = webagent_browser::limits::PageLimits {
            bytes_per_day: 10_000,
            ..Default::default()
        };
        let counts = Counts::person("live-bytes", &limits);
        let from = vec![1_u8; 1_000_000];
        let mut to = Vec::new();
        pass(&from[..], &mut to, &counts).await;
        assert!(to.len() <= 10_000, "{}", to.len());
    }

    #[test]
    fn a_ticket_works_once_and_only_for_its_person() {
        let hers = |ticket: &Ticket| ticket.asker.user == "live-test";
        let issue = |id: &str, issued| {
            let place = shared().place(&counts("live-test"), true).unwrap();
            let ticket = Ticket {
                asker: asker("live-test"),
                counts: counts("live-test"),
                website: false,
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
        assert!(redeem("live-2", |ticket| ticket.asker.user == "somebody-else").is_none());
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
                    asker: asker("tunnel-test"),
                    counts: counts("tunnel-test"),
                    website: false,
                    url: format!("http://site.example:{}/live", to.port())
                        .parse()
                        .unwrap(),
                    wanted: wanted("ws://site.example/live"),
                    issued: Instant::now(),
                    place: shared().place(&counts("tunnel-test"), true).unwrap(),
                };
                tunnel(&client, ticket, request, stop, std::future::pending()).await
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
        assert!(shared().place(&counts("tunnel-test"), true).is_some());
        served.abort();
    }

    #[tokio::test]
    async fn bytes_pass_both_ways_and_the_last_ones_arrive() {
        let (mut person, near) = tokio::io::duplex(64);
        let (mut site, far) = tokio::io::duplex(64);
        let joined = tokio::spawn(async move { join(near, far, &counts("join-test")).await });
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
