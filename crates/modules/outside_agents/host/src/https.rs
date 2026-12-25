//! One https read at an address a stranger chose. The host is looked up once, every address
//! found must be public, and the connection goes to exactly those, so a name that changes its
//! answer cannot lead into this server's network. No proxy and no redirect. Errors never name
//! the address.
use anyhow::{anyhow, bail, Result};
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;
use webagent_platform::egress;

/// For the whole read, the look-up included.
const LIMIT: Duration = Duration::from_secs(5);

/// The body at `url`, at most `most` bytes; anything but a plain 200 is an error.
pub(crate) async fn read(url: &reqwest::Url, most: usize) -> Result<Vec<u8>> {
    tokio::time::timeout(LIMIT, async {
        let host = url.domain().ok_or_else(|| anyhow!("host name missing"))?;
        if url.scheme() != "https" {
            bail!("not an https address");
        }
        let port = url.port().unwrap_or(443);
        let addresses: Vec<SocketAddr> = tokio::net::lookup_host((host, port))
            .await
            .map_err(|_| anyhow!("host lookup failed"))?
            .collect();
        if !all_public(addresses.iter().map(SocketAddr::ip)) {
            bail!("address refused");
        }
        let client = client()
            .https_only(true)
            .resolve_to_addrs(host, &addresses)
            .build()
            .map_err(|_| anyhow!("client unavailable"))?;
        body(&client, url, most).await
    })
    .await
    .map_err(|_| anyhow!("no complete answer in time"))?
}

fn all_public(addresses: impl IntoIterator<Item = IpAddr>) -> bool {
    let mut addresses = addresses.into_iter().peekable();
    addresses.peek().is_some() && addresses.all(egress::public)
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

    #[tokio::test]
    async fn an_inner_address_is_never_contacted() {
        let read = |url: &str| {
            let url = url.parse().unwrap();
            async move { super::read(&url, 10).await.unwrap_err().to_string() }
        };
        assert_eq!(read("https://localhost/x").await, "address refused");
        assert_eq!(read("https://127.0.0.1/x").await, "host name missing");
        assert_eq!(read("http://localhost/x").await, "not an https address");
        let ip = |text: &str| text.parse::<IpAddr>().unwrap();
        assert!(all_public([ip("8.8.8.8")]));
        assert!(!all_public([ip("8.8.8.8"), ip("10.0.0.1")]));
        assert!(!all_public([]));
    }
}
