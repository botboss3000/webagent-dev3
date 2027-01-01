//! One request to a website. The browser sends a 4-byte length, a JSON description and the body;
//! it gets back a 4-byte length, a JSON description (the status and headers, or why it failed) and
//! the body as the website sent it, still packed.
use crate::limiter::{shared, Counts, Limiter, Place};
use crate::{address, admitted, draft, sites, Caller, Peer};
use axum::body::{Body, Bytes};
use axum::extract::Extension;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use reqwest::header::{HeaderName, HeaderValue};
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

/// The most the headers of one request may hold together.
pub(crate) const MAX_HEADERS: usize = 64 * 1024;
/// The largest answer passed on, the wait for its first part, and the time for all of it.
const MAX_ANSWER: usize = 24 * 1024 * 1024;
const FIRST: Duration = Duration::from_secs(20);
const TOTAL: Duration = Duration::from_secs(60);

/// Request headers that belong to one connection, or that are set here.
const NOT_SENT: [&str; 12] = [
    "host",
    "connection",
    "content-length",
    "transfer-encoding",
    "keep-alive",
    "upgrade",
    "accept-encoding",
    "te",
    "trailer",
    "expect",
    "proxy-authorization",
    "proxy-connection",
];
/// Answer headers that belong to one connection.
const NOT_PASSED: [&str; 7] = [
    "connection",
    "keep-alive",
    "transfer-encoding",
    "content-length",
    "proxy-authenticate",
    "upgrade",
    "trailer",
];

#[derive(Deserialize)]
pub(crate) struct Ask {
    pub(crate) method: String,
    pub(crate) url: String,
    #[serde(default)]
    pub(crate) headers: Vec<(String, String)>,
    /// The packings the person's browser can undo.
    #[serde(default)]
    pub(crate) encodings: String,
    /// The chats whose sites count besides the agent's: those with a tab, and the open one. Only a
    /// claim: a visitor's are checked.
    #[serde(default)]
    pub(crate) chats: Vec<String>,
    /// Whether a visit is for a part of a page rather than the page itself.
    #[serde(default)]
    pub(crate) frame: bool,
}

/// The description and the body of a request; `None` when it is not one.
fn unwrap(packet: &Bytes) -> Option<(Ask, Bytes)> {
    let length: [u8; 4] = packet.get(..4)?.try_into().ok()?;
    let end = usize::try_from(u32::from_be_bytes(length))
        .ok()?
        .checked_add(4)?;
    let ask = serde_json::from_slice(packet.get(4..end)?).ok()?;
    Some((ask, packet.slice(end..)))
}

/// `about` with its length in front.
pub(crate) fn frame(about: &Value) -> Vec<u8> {
    let text = about.to_string();
    let length = u32::try_from(text.len()).unwrap_or(u32::MAX);
    let mut packet = length.to_be_bytes().to_vec();
    packet.extend_from_slice(text.as_bytes());
    packet
}

fn packet(body: Body) -> Response {
    ([(header::CONTENT_TYPE, "application/octet-stream")], body).into_response()
}

fn failed(why: &str) -> Response {
    packet(Body::from(frame(&json!({"error": why}))))
}

/// The kind of `error` in one word; its own text names the address.
pub(crate) fn problem(error: &reqwest::Error) -> &'static str {
    let mut source = std::error::Error::source(error);
    let mut connection = false;
    while let Some(cause) = source {
        match cause.downcast_ref::<address::NoAddress>() {
            Some(address::NoAddress::Private) => return "blocked",
            Some(address::NoAddress::Unknown) => return "dns",
            None => {}
        }
        connection |= cause
            .downcast_ref::<std::io::Error>()
            .is_some_and(|cause| cause.raw_os_error().is_some());
        source = cause.source();
    }
    if error.is_timeout() {
        "timeout"
    } else if error.is_connect() && !connection {
        "tls"
    } else {
        "connect"
    }
}

/// The app's own hosts, which this browser does not open: a page of the app here would be the app
/// inside itself. The one exception is an agent that checks its own draft ([`draft`]).
pub(crate) fn own_hosts() -> Vec<String> {
    webagent_browser::blocked_hosts(&webagent_configuration::brand::public_origin())
}

/// The headers of `ask` that are sent on; a malformed one is left out.
fn sent(ask: &Ask, empty: bool) -> HeaderMap {
    let mut headers = HeaderMap::new();
    for (name, value) in &ask.headers {
        let (Ok(name), Ok(value)) = (
            HeaderName::from_bytes(name.as_bytes()),
            HeaderValue::from_str(value),
        ) else {
            continue;
        };
        if !NOT_SENT.contains(&name.as_str()) {
            headers.append(name, value);
        }
    }
    let packings: Vec<&str> = ask
        .encodings
        .split(',')
        .map(str::trim)
        .filter(|name| matches!(*name, "gzip" | "deflate" | "br"))
        .collect();
    let packings = if packings.is_empty() {
        "identity".to_owned()
    } else {
        packings.join(", ")
    };
    if let Ok(value) = HeaderValue::from_str(&packings) {
        headers.insert(header::ACCEPT_ENCODING, value);
    }
    if empty && matches!(ask.method.as_str(), "POST" | "PUT" | "PATCH") {
        headers.insert(header::CONTENT_LENGTH, HeaderValue::from_static("0"));
    }
    headers
}

/// The answer's headers as pairs of text, each byte one letter, as browsers read them.
fn passed(headers: &HeaderMap) -> Vec<(String, String)> {
    headers
        .iter()
        .filter(|(name, _)| !NOT_PASSED.contains(&name.as_str()))
        .map(|(name, value)| {
            let value = value.as_bytes().iter().map(|byte| char::from(*byte));
            (name.to_string(), value.collect())
        })
        .collect()
}

pub(crate) async fn hop(
    Extension(app): Caller,
    peer: Peer,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, webagent_host_core::ApiError> {
    let asker = admitted(&app, &headers).await?;
    let counts = asker.counts(&app, peer, &headers);
    let stop = app.stop.clone();
    let limiter = shared();
    let Some(place) = limiter.place(&counts, false) else {
        return Ok(StatusCode::TOO_MANY_REQUESTS.into_response());
    };
    let size = body.len();
    let Some((mut ask, body)) = unwrap(&body) else {
        return Ok(StatusCode::BAD_REQUEST.into_response());
    };
    ask.method.make_ascii_uppercase();
    let Ok(url) = ask.url.parse::<reqwest::Url>() else {
        return Ok(failed("blocked"));
    };
    let own = own_hosts();
    let checking = if draft::is_app(&url, &own) && draft::from_app(&ask, &own) {
        draft::sign_in(&app, app.identity.as_deref(), &asker).await?
    } else {
        None
    };
    if checking.is_none() && !address::allowed(&url, &own) {
        return Ok(failed("blocked"));
    }
    let written = ask
        .headers
        .iter()
        .map(|(name, value)| name.len() + value.len());
    if written.sum::<usize>() > MAX_HEADERS {
        return Ok(failed("limit"));
    }
    // Before the lists are read, so that refused addresses have the same pace.
    let wait = if checking.is_some() {
        limiter.ask_app(&counts)
    } else {
        limiter.ask(&counts, url.host_str().unwrap_or(""))
    };
    let Some(wait) = wait else {
        return Ok(failed("limit"));
    };
    if checking.is_none() && !sites::may_ask(&app, &asker, &ask).await? {
        return Ok(failed("not_allowed"));
    }
    if !wait.is_zero()
        && stop
            .run_until_cancelled(tokio::time::sleep(wait))
            .await
            .is_none()
    {
        return Ok(failed("connect"));
    }
    let (client, url, ask) = match &checking {
        None => (address::client(), url, ask),
        Some(token) => {
            let Some(ask) = draft::asked(ask, token) else {
                // As the app itself answers this sign-in, without asking it.
                let about =
                    json!({"status": 403, "headers": [["content-type", "application/json"]]});
                let mut answer = frame(&about);
                answer.extend_from_slice(br#"{"error":"This sign-in is read-only"}"#);
                return Ok(packet(Body::from(answer)));
            };
            let listen = std::env::var("V3_LISTEN").ok();
            let Some(url) = draft::here(&url, listen.as_deref()) else {
                return Ok(failed("connect"));
            };
            (address::app_client(), url, ask)
        }
    };
    let Some(client) = client else {
        return Ok(failed("connect"));
    };
    limiter.spent(&counts, size);
    let hold = Hold {
        limiter: limiter.clone(),
        counts,
        _place: place,
        stop,
        cookies: checking.is_none(),
    };
    Ok(exchange(client, url, &ask, body, hold).await)
}

/// What one request keeps until its answer ended: the person's place among the requests going, and
/// the app's stop signal, so that a restart does not wait for a slow website.
pub(crate) struct Hold {
    limiter: Limiter,
    counts: Counts,
    _place: Place,
    stop: CancellationToken,
    /// Whether the answer's cookies are passed on: not those of this app.
    cookies: bool,
}

/// Sends the request and passes the answer on as it arrives. The person's place is held, and the
/// website's connection kept, until the answer ended, the person's browser went away or the app
/// stops.
pub(crate) async fn exchange(
    client: &reqwest::Client,
    url: reqwest::Url,
    ask: &Ask,
    body: Bytes,
    hold: Hold,
) -> Response {
    let method = match ask.method.as_str() {
        "GET" | "HEAD" | "POST" | "PUT" | "DELETE" | "PATCH" | "OPTIONS" => {
            reqwest::Method::from_bytes(ask.method.as_bytes())
        }
        _ => return failed("blocked"),
    };
    let Ok(method) = method else {
        return failed("blocked");
    };
    let end = Instant::now() + TOTAL;
    let mut request = client
        .request(method, url)
        .headers(sent(ask, body.is_empty()));
    if !body.is_empty() {
        request = request.body(body);
    }
    let sent = tokio::time::timeout(FIRST, request.send());
    let answer = match hold.stop.run_until_cancelled(sent).await {
        None => return failed("connect"),
        Some(Err(_)) => return failed("timeout"),
        Some(Ok(Err(error))) => return failed(problem(&error)),
        Some(Ok(Ok(answer))) => answer,
    };
    if answer
        .content_length()
        .is_some_and(|length| length > MAX_ANSWER as u64)
    {
        return failed("limit");
    }
    let mut headers = passed(answer.headers());
    if !hold.cookies {
        headers.retain(|(name, _)| name != "set-cookie");
    }
    let about = json!({"status": answer.status().as_u16(), "headers": headers});
    let (parts, taken) = tokio::sync::mpsc::channel(2);
    tokio::spawn(pump(answer, Bytes::from(frame(&about)), hold, end, parts));
    // The parts end with an empty one. Without it the answer is not whole, which the browser must
    // hear.
    packet(Body::from_stream(futures_util::stream::try_unfold(
        taken,
        |mut taken| async move {
            match taken.recv().await {
                Some(part) if part.is_empty() => Ok(None),
                Some(part) => Ok(Some((part, taken))),
                None => Err(std::io::Error::other("no complete answer")),
            }
        },
    )))
}

/// Passes the answer to the person's browser until `end` at the latest. It runs by itself, so a
/// browser that stops reading keeps neither its place nor the website's connection any longer.
async fn pump(
    mut answer: reqwest::Response,
    first: Bytes,
    hold: Hold,
    end: Instant,
    parts: tokio::sync::mpsc::Sender<Bytes>,
) {
    let all = async {
        hold.limiter.spent(&hold.counts, first.len());
        if parts.send(first).await.is_err() {
            return;
        }
        let mut got = 0_usize;
        while let Ok(next) = answer.chunk().await {
            let Some(part) = next else {
                let _ = parts.send(Bytes::new()).await;
                return;
            };
            hold.limiter.spent(&hold.counts, part.len());
            got += part.len();
            if got > MAX_ANSWER || (!part.is_empty() && parts.send(part).await.is_err()) {
                return;
            }
        }
    };
    tokio::select! {
        () = hold.stop.cancelled() => {}
        // The person's browser went away.
        () = parts.closed() => {}
        _ = tokio::time::timeout_at(end, all) => {}
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use webagent_browser::limits::Limits;

    fn wrap(ask: &Value, body: &[u8]) -> Bytes {
        let mut packet = frame(ask);
        packet.extend_from_slice(body);
        packet.into()
    }

    fn hold(stop: &CancellationToken) -> Hold {
        let limiter = Limiter::default();
        let counts = Counts::person("a", &Limits::default().page);
        Hold {
            _place: limiter.place(&counts, false).unwrap(),
            limiter,
            counts,
            stop: stop.clone(),
            cookies: true,
        }
    }

    #[tokio::test]
    async fn a_browser_that_stops_reading_keeps_its_place_only_until_the_end() {
        let hold = hold(&CancellationToken::new());
        let (limiter, counts) = (hold.limiter.clone(), hold.counts.clone());
        let answer = reqwest::Response::from(axum::http::Response::new(vec![7_u8; 100]));
        let (parts, mut taken) = tokio::sync::mpsc::channel(1);
        let end = Instant::now() + Duration::from_millis(50);
        // The first part fills the channel, and nobody takes it.
        pump(answer, Bytes::from_static(b"about"), hold, end, parts).await;
        assert!(Instant::now() >= end);
        assert_eq!(taken.recv().await.as_deref(), Some(&b"about"[..]));
        assert_eq!(taken.recv().await, None, "not marked as whole");
        let places = (0..48).map(|_| limiter.place(&counts, false));
        assert!(places.collect::<Vec<_>>().iter().all(Option::is_some));
    }

    /// Sends `ask` to a website on this computer that answers `answer`; gives back what the
    /// website saw and what the person's browser gets.
    async fn exchanged(ask: Value, body: &[u8], answer: &'static [u8]) -> (String, Value, Vec<u8>) {
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let to = server.local_addr().unwrap();
        let seen = tokio::spawn(async move {
            let (mut stream, _) = server.accept().await.unwrap();
            let mut request = vec![0; 4096];
            let read = stream.read(&mut request).await.unwrap();
            stream.write_all(answer).await.unwrap();
            String::from_utf8_lossy(&request[..read]).into_owned()
        });
        let client = address::builder()
            .resolve("site.example", to)
            .build()
            .unwrap();
        let (ask, body) = unwrap(&wrap(&ask, body)).unwrap();
        let url = format!("http://site.example:{}/x", to.port());
        let response = exchange(
            &client,
            url.parse().unwrap(),
            &ask,
            body,
            hold(&CancellationToken::new()),
        )
        .await;
        let got = axum::body::to_bytes(response.into_body(), 10_000)
            .await
            .unwrap();
        let length = u32::from_be_bytes(got[..4].try_into().unwrap()) as usize;
        let about = serde_json::from_slice(&got[4..4 + length]).unwrap();
        (seen.await.unwrap(), about, got[4 + length..].to_vec())
    }

    #[tokio::test]
    async fn a_request_goes_on_and_the_answer_comes_back_as_sent() {
        let ask = json!({"method":"GET","url":"","encodings":"gzip, br, evil\r\nx: y","headers":[
            ["user-agent","tinybrowser"],["cookie","a=1"],["host","other"],["connection","close"],
            ["bad name","x"],["x-split","a\r\nb: c"]]});
        let (seen, about, body) = exchanged(
            ask,
            b"",
            b"HTTP/1.1 302 Found\r\nlocation: /next\r\nset-cookie: a=1\r\nset-cookie: b=2\r\ncontent-encoding: gzip\r\ncontent-length: 3\r\n\r\n\x1f\x8b\x00",
        )
        .await;
        assert!(seen.starts_with("GET /x HTTP/1.1\r\n"), "{seen}");
        for line in [
            "user-agent: tinybrowser\r\n",
            "cookie: a=1\r\n",
            "accept-encoding: gzip, br\r\n",
            "host: site.example:",
        ] {
            assert!(seen.contains(line), "{line} in {seen}");
        }
        assert!(!seen.contains("other") && !seen.contains("x-split") && !seen.contains("evil"));
        assert_eq!(about["status"], 302);
        let headers = about["headers"].as_array().unwrap();
        assert!(headers.contains(&json!(["set-cookie", "a=1"])));
        assert!(headers.contains(&json!(["set-cookie", "b=2"])));
        assert!(headers.contains(&json!(["content-encoding", "gzip"])));
        assert_eq!(body, b"\x1f\x8b\x00");
    }

    #[tokio::test]
    async fn a_form_is_sent_with_its_body() {
        let ask = json!({"method":"POST","url":"","headers":[["content-type","text/plain"]]});
        let (seen, about, body) = exchanged(
            ask,
            b"hello",
            b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n",
        )
        .await;
        assert!(seen.contains("content-length: 5") && seen.ends_with("hello"));
        assert_eq!((about["status"].as_u64(), body.len()), (Some(200), 0));
    }

    #[tokio::test]
    async fn a_stopping_app_does_not_wait_for_a_website() {
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let to = server.local_addr().unwrap();
        let client = address::builder()
            .resolve("site.example", to)
            .build()
            .unwrap();
        let url: reqwest::Url = format!("http://site.example:{}/x", to.port())
            .parse()
            .unwrap();
        // One website never answers, the other stops in the middle of its answer.
        for answer in [
            &b""[..],
            b"HTTP/1.1 200 OK\r\ncontent-length: 9\r\n\r\nhalf",
        ] {
            let stop = CancellationToken::new();
            let (ask, body) =
                unwrap(&wrap(&json!({"method":"GET","url":"","headers":[]}), b"")).unwrap();
            let site = async {
                let (mut stream, _) = server.accept().await.unwrap();
                let read = stream.read(&mut [0; 4096]).await.unwrap();
                assert!(read > 0);
                stream.write_all(answer).await.unwrap();
                tokio::time::sleep(Duration::from_millis(100)).await;
                stop.cancel();
                stream
            };
            let person = async {
                let response = exchange(&client, url.clone(), &ask, body, hold(&stop)).await;
                axum::body::to_bytes(response.into_body(), 10_000).await
            };
            let (_stream, got) =
                tokio::time::timeout(Duration::from_secs(5), async { tokio::join!(site, person) })
                    .await
                    .unwrap();
            assert_eq!(got.is_ok(), answer.is_empty());
        }
    }

    #[test]
    fn a_broken_packet_is_not_a_request() {
        for packet in [
            &b""[..],
            b"\0\0",
            b"\0\0\0\x09{}",
            b"\xff\xff\xff\xff{}",
            b"\0\0\0\x02{}",
        ] {
            assert!(unwrap(&Bytes::from_static(packet)).is_none());
        }
    }
}
