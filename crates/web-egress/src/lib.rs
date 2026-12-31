//! One https request, read, get or post, to an address someone else chose (an outside agent, a
//! shop's owner). The host is looked up once, every IPv4 address
//! found must be public, and the connection goes to exactly those, so a name that changes its
//! answer cannot lead into this server's network. IPv6 is never used: the server and the devices
//! in its own network have ordinary public IPv6 addresses, which no list of ranges can tell apart.
//! No proxy and no redirect. Errors never name the address. [`public_only`] gives the same guarantees
//! to a caller that needs a client of its own, for example to read a long reply as it arrives.
use anyhow::{anyhow, bail, Result};
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
pub use reqwest::header::HeaderMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use webagent_platform::egress;

/// For the whole read, the look-up included.
const LIMIT: Duration = Duration::from_secs(5);
/// For the look-up and for the connection of a request, each.
const CONNECT: Duration = Duration::from_secs(3);

/// The body at `url`, at most `most` bytes; anything but a plain 200 is an error.
pub async fn read(url: &reqwest::Url, most: usize) -> Result<Vec<u8>> {
    tokio::time::timeout(LIMIT, async { body(&pinned(url).await?, url, most).await })
        .await
        .map_err(|_| Failure::Timeout)?
}

/// Why a request got no answer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Failure {
    /// The host leads to an address that is not public, or has no IPv4 address.
    Address,
    /// The host is not known, or nothing answers there.
    Connection,
    Timeout,
    /// No secure connection came about, for example because of a wrong certificate.
    Tls,
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Address => "address refused",
            Self::Connection => "not reachable",
            Self::Timeout => "no complete answer in time",
            Self::Tls => "no secure connection",
        })
    }
}

impl std::error::Error for Failure {}

/// What an address answered to a get or a post, whatever the status: a redirect is not followed.
#[derive(Clone, Debug)]
pub struct Answer {
    pub status: u16,
    /// The start of the body, as much as was asked for.
    pub body: Vec<u8>,
}

/// Post `body` to `url` and read at most `most` bytes of the answer, all within `limit`.
pub async fn post(
    url: &reqwest::Url,
    headers: HeaderMap,
    body: Vec<u8>,
    limit: Duration,
    most: usize,
) -> Result<Answer, Failure> {
    let sent = async {
        let client = pinned(url)
            .await
            .map_err(|error| error.downcast().unwrap_or(Failure::Connection))?;
        send(&client, url, headers, body, most).await
    };
    tokio::time::timeout(limit, sent)
        .await
        .map_err(|_| Failure::Timeout)?
}

/// Get `url` with `headers` (a caller's signature or key goes there) and read at most `most`
/// bytes of the answer, all within `limit`; like [`post`], any status is an answer.
pub async fn get(
    url: &reqwest::Url,
    headers: HeaderMap,
    limit: Duration,
    most: usize,
) -> Result<Answer, Failure> {
    let sent = async {
        let client = pinned(url)
            .await
            .map_err(|error| error.downcast().unwrap_or(Failure::Connection))?;
        exchange(client.get(url.clone()).headers(headers), most).await
    };
    tokio::time::timeout(limit, sent)
        .await
        .map_err(|_| Failure::Timeout)?
}

async fn send(
    client: &reqwest::Client,
    url: &reqwest::Url,
    headers: HeaderMap,
    body: Vec<u8>,
    most: usize,
) -> Result<Answer, Failure> {
    exchange(client.post(url.clone()).headers(headers).body(body), most).await
}

/// [`get`] or [`post`] (with `body`), also giving back the answer's headers.
pub async fn send_keeping_headers(
    url: &reqwest::Url,
    headers: HeaderMap,
    body: Option<Vec<u8>>,
    limit: Duration,
    most: usize,
) -> Result<(Answer, HeaderMap), Failure> {
    let sent = async {
        let client = pinned(url)
            .await
            .map_err(|error| error.downcast().unwrap_or(Failure::Connection))?;
        let request = match body {
            Some(body) => client.post(url.clone()).body(body),
            None => client.get(url.clone()),
        };
        exchange_keeping_headers(request.headers(headers), most).await
    };
    tokio::time::timeout(limit, sent)
        .await
        .map_err(|_| Failure::Timeout)?
}

/// Send `request` and keep the status and the first `most` bytes of the body.
async fn exchange(request: reqwest::RequestBuilder, most: usize) -> Result<Answer, Failure> {
    exchange_keeping_headers(request, most)
        .await
        .map(|(answer, _)| answer)
}

/// [`exchange`], also giving back the answer's headers.
async fn exchange_keeping_headers(
    request: reqwest::RequestBuilder,
    most: usize,
) -> Result<(Answer, HeaderMap), Failure> {
    let mut answer = request.send().await.map_err(|error| failure(&error))?;
    let status = answer.status().as_u16();
    let headers = answer.headers().clone();
    let mut body = Vec::new();
    while let Some(part) = answer.chunk().await.map_err(|error| failure(&error))? {
        let room = most - body.len();
        body.extend_from_slice(&part[..part.len().min(room)]);
        if body.len() == most {
            break;
        }
    }
    Ok((Answer { status, body }, headers))
}

/// The kind of `error`; its own text names the address.
fn failure(error: &reqwest::Error) -> Failure {
    if error.is_timeout() {
        return Failure::Timeout;
    }
    // A connection the system could not make carries the system's own error number; one that
    // failed later, while both sides agreed on the encryption, does not.
    let mut source = std::error::Error::source(error);
    while let Some(cause) = source {
        let system = cause.downcast_ref::<std::io::Error>();
        if system.is_some_and(|cause| cause.raw_os_error().is_some()) {
            return Failure::Connection;
        }
        source = cause.source();
    }
    if error.is_connect() {
        Failure::Tls
    } else {
        Failure::Connection
    }
}

/// A client that reaches the host of `url` at its present public IPv4 addresses and nowhere else.
async fn pinned(url: &reqwest::Url) -> Result<reqwest::Client> {
    let host = url.domain().ok_or_else(|| anyhow!("host name missing"))?;
    if url.scheme() != "https" {
        bail!("not an https address");
    }
    let port = url.port().unwrap_or(443);
    let found = tokio::time::timeout(CONNECT, tokio::net::lookup_host((host, port)))
        .await
        .map_err(|_| Failure::Timeout)?
        .map_err(|_| anyhow!("host lookup failed"))?;
    let addresses = usable(found).ok_or(Failure::Address)?;
    client()
        .https_only(true)
        .connect_timeout(CONNECT)
        .resolve_to_addrs(host, &addresses)
        .build()
        .map_err(|_| anyhow!("client unavailable"))
}

/// The IPv4 addresses among `found`; none if there are none or one of them is not public.
fn usable(found: impl IntoIterator<Item = SocketAddr>) -> Option<Vec<SocketAddr>> {
    let addresses: Vec<_> = found.into_iter().filter(SocketAddr::is_ipv4).collect();
    let public = addresses.iter().all(|each| egress::public(each.ip()));
    (public && !addresses.is_empty()).then_some(addresses)
}

/// The look-up of [`public_only`]: every new connection goes only to addresses checked here.
struct PublicOnly;

impl Resolve for PublicOnly {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move {
            let found = tokio::net::lookup_host((name.as_str(), 0)).await?;
            let addresses = usable(found).ok_or(Failure::Address)?;
            Ok(Box::new(addresses.into_iter()) as Addrs)
        })
    }
}

/// A builder of clients that reach named hosts at public IPv4 addresses only, over https, with no
/// proxy and no redirect. An address written as numbers is never looked up, so the caller must
/// refuse one.
#[must_use]
pub fn public_only() -> reqwest::ClientBuilder {
    client().https_only(true).dns_resolver(Arc::new(PublicOnly))
}

/// Whether a client of [`public_only`] refused the address the host leads to.
#[must_use]
pub fn refused(error: &reqwest::Error) -> bool {
    let mut source = std::error::Error::source(error);
    while let Some(cause) = source {
        if cause.downcast_ref::<Failure>() == Some(&Failure::Address) {
            return true;
        }
        source = cause.source();
    }
    false
}

fn client() -> reqwest::ClientBuilder {
    reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
}

async fn body(client: &reqwest::Client, url: &reqwest::Url, most: usize) -> Result<Vec<u8>> {
    let mut answer = client
        .get(url.clone())
        .header("accept", "application/json")
        .send()
        .await
        .map_err(|_| anyhow!("not reachable"))?;
    if answer.status() != reqwest::StatusCode::OK {
        bail!("answered {}", answer.status().as_u16());
    }
    let mut body = Vec::new();
    while let Some(part) = answer
        .chunk()
        .await
        .map_err(|_| anyhow!("answer broke off"))?
    {
        if body.len() + part.len() > most {
            bail!("answer too long");
        }
        body.extend_from_slice(&part);
    }
    Ok(body)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// What `body` makes of one fixed answer of a server on this computer.
    async fn answered(answer: &'static str) -> Result<Vec<u8>> {
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/client.json", server.local_addr().unwrap());
        tokio::spawn(async move {
            // A second connection would be a followed redirect: it gets a good answer.
            let mut answer = answer;
            while let Ok((mut stream, _)) = server.accept().await {
                let _ = stream.read(&mut [0; 2048]).await;
                let _ = stream.write_all(answer.as_bytes()).await;
                answer = "HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\n{}";
            }
        });
        body(&client().build().unwrap(), &url.parse().unwrap(), 10).await
    }

    #[tokio::test]
    async fn only_a_plain_short_answer_is_read() {
        let whole = answered("HTTP/1.1 200 OK\r\ncontent-length: 10\r\n\r\n0123456789").await;
        assert_eq!(whole.unwrap(), b"0123456789");
        for (answer, problem) in [
            (
                "HTTP/1.1 200 OK\r\ncontent-length: 11\r\n\r\n0123456789a",
                "answer too long",
            ),
            (
                "HTTP/1.1 302 Found\r\nlocation: /other\r\ncontent-length: 0\r\n\r\n",
                "answered 302",
            ),
            (
                "HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\n\r\n",
                "answered 404",
            ),
        ] {
            assert_eq!(answered(answer).await.unwrap_err().to_string(), problem);
        }
    }

    /// What a post to a server on this computer that answers `answer` comes to.
    async fn posted(answer: &'static str) -> Result<Answer, Failure> {
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/hook", server.local_addr().unwrap());
        tokio::spawn(async move {
            let (mut stream, _) = server.accept().await.unwrap();
            let _ = stream.read(&mut [0; 2048]).await;
            let _ = stream.write_all(answer.as_bytes()).await;
        });
        let (url, headers) = (url.parse().unwrap(), HeaderMap::new());
        send(&client().build().unwrap(), &url, headers, b"{}".to_vec(), 4).await
    }

    #[tokio::test]
    async fn a_post_follows_no_redirect_and_reads_only_the_start_of_the_answer() {
        let moved = "HTTP/1.1 302 Found\r\nlocation: /other\r\ncontent-length: 6\r\n\r\n012345";
        let answer = posted(moved).await.unwrap();
        assert_eq!((answer.status, answer.body.as_slice()), (302, &b"0123"[..]));
        // Nothing listens at a port that was just given back.
        let free = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/", free.local_addr().unwrap());
        drop(free);
        let client = client().build().unwrap();
        let nobody = send(&client, &url.parse().unwrap(), HeaderMap::new(), vec![], 4).await;
        assert_eq!(nobody.unwrap_err(), Failure::Connection);
    }

    #[tokio::test]
    async fn a_get_sends_its_headers_and_follows_no_redirect() {
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/orders", server.local_addr().unwrap());
        let seen = tokio::spawn(async move {
            let (mut stream, _) = server.accept().await.unwrap();
            let mut request = vec![0; 2048];
            let read = stream.read(&mut request).await.unwrap();
            let moved = "HTTP/1.1 301 Moved\r\nlocation: /x\r\ncontent-length: 6\r\n\r\n012345";
            let _ = stream.write_all(moved.as_bytes()).await;
            String::from_utf8_lossy(&request[..read]).into_owned()
        });
        let mut headers = HeaderMap::new();
        headers.insert("x-signature", "abc".parse().unwrap());
        let client = client().build().unwrap();
        let request = client
            .get(url.parse::<reqwest::Url>().unwrap())
            .headers(headers);
        let (answer, kept) = exchange_keeping_headers(request, 4).await.unwrap();
        assert_eq!((answer.status, answer.body.as_slice()), (301, &b"0123"[..]));
        assert_eq!(kept.get("location").unwrap(), "/x");
        let request = seen.await.unwrap();
        assert!(request.starts_with("GET /orders "));
        assert!(request.contains("x-signature: abc"));
    }

    #[tokio::test]
    async fn an_answer_that_is_not_encrypted_is_told_apart() {
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("https://localhost:{}/", server.local_addr().unwrap().port());
        tokio::spawn(async move {
            let (mut stream, _) = server.accept().await.unwrap();
            let _ = stream.read(&mut [0; 2048]).await;
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await;
            // Left open: a reset would look like a connection that broke.
            std::future::pending::<()>().await;
        });
        let to = [SocketAddr::from(([127, 0, 0, 1], 0))];
        let client = client().resolve_to_addrs("localhost", &to).build().unwrap();
        let sent = send(&client, &url.parse().unwrap(), HeaderMap::new(), vec![], 4).await;
        assert_eq!(sent.unwrap_err(), Failure::Tls);
    }

    #[tokio::test]
    async fn an_inner_address_is_never_contacted() {
        let inner = "https://localhost/x".parse().unwrap();
        let sent = post(&inner, HeaderMap::new(), vec![], LIMIT, 4).await;
        assert_eq!(sent.unwrap_err(), Failure::Address);
        let read = |url: &str| {
            let url = url.parse().unwrap();
            async move { super::read(&url, 10).await.unwrap_err().to_string() }
        };
        assert_eq!(read("https://localhost/x").await, "address refused");
        assert_eq!(read("https://127.0.0.1/x").await, "host name missing");
        assert_eq!(read("http://localhost/x").await, "not an https address");
        let got = get(
            &"https://localhost/x".parse().unwrap(),
            HeaderMap::new(),
            LIMIT,
            4,
        )
        .await;
        assert_eq!(got.unwrap_err(), Failure::Address);
        let url = "https://localhost/x".parse().unwrap();
        let kept = send_keeping_headers(&url, HeaderMap::new(), Some(vec![]), LIMIT, 4).await;
        assert_eq!(kept.unwrap_err(), Failure::Address);
    }

    #[tokio::test]
    async fn a_client_of_the_callers_own_never_reaches_this_computer() {
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("https://localhost:{}/", server.local_addr().unwrap().port());
        let client = public_only().build().unwrap();
        assert!(refused(&client.get(url).send().await.unwrap_err()));
        let plain = client.get("http://example.com/").send().await.unwrap_err();
        assert!(!refused(&plain), "plain http is refused for another reason");
    }

    #[test]
    fn only_public_ipv4_addresses_are_used() {
        let all = |texts: &[&str]| -> Vec<SocketAddr> {
            texts.iter().map(|text| text.parse().unwrap()).collect()
        };
        let (one, two) = ("8.8.8.8:443", "1.1.1.1:443");
        assert_eq!(usable(all(&[one, two])), Some(all(&[one, two])));
        // An ordinary public IPv6 address may be a device in this server's own network.
        let six = "[2606:4700:4700::1111]:443";
        assert_eq!(usable(all(&[six, one])), Some(all(&[one])));
        for refused in [
            &[six][..],
            &[],
            &["[::ffff:8.8.8.8]:443"],
            &[one, "10.0.0.1:443"],
            &[six, "127.0.0.1:443"],
        ] {
            assert_eq!(usable(all(refused)), None, "{refused:?}");
        }
    }
}
