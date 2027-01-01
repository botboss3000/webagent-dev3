//! Which addresses a website may have. The name is looked up for the connection itself and only
//! public addresses are handed on, so a name cannot pass a check and then lead elsewhere.
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use std::net::SocketAddr;
use std::sync::{Arc, LazyLock};
use std::time::Duration;
use webagent_platform::egress;

const CONNECT: Duration = Duration::from_secs(10);

/// Why a name was not used.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum NoAddress {
    /// It leads to an address that is not public.
    Private,
    Unknown,
}

impl std::fmt::Display for NoAddress {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Private => "not a public address",
            Self::Unknown => "unknown host",
        })
    }
}

impl std::error::Error for NoAddress {}

/// The addresses of `found` a website is reached at. IPv6 is never used: devices in the server's
/// own network have ordinary public IPv6 addresses. One private address refuses the name.
fn usable(found: impl IntoIterator<Item = SocketAddr>) -> Result<Vec<SocketAddr>, NoAddress> {
    let addresses: Vec<_> = found.into_iter().filter(SocketAddr::is_ipv4).collect();
    if addresses.is_empty() {
        return Err(NoAddress::Unknown);
    }
    if addresses.iter().all(|each| egress::public(each.ip())) {
        Ok(addresses)
    } else {
        Err(NoAddress::Private)
    }
}

struct PublicOnly;

impl Resolve for PublicOnly {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move {
            let found = tokio::net::lookup_host((name.as_str(), 0))
                .await
                .map_err(|_| NoAddress::Unknown)?;
            Ok(Box::new(usable(found)?.into_iter()) as Addrs)
        })
    }
}

/// Settings both the real client and the tests' use: no redirect is followed, no cookie kept and
/// no body unpacked, since the person's browser does all three.
pub(crate) fn builder() -> reqwest::ClientBuilder {
    reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .http1_only()
        .no_gzip()
        .no_brotli()
        .no_deflate()
        .no_zstd()
        .connect_timeout(CONNECT)
        .pool_max_idle_per_host(6)
        .pool_idle_timeout(Duration::from_secs(30))
}

/// The client this app itself is asked with, on this computer ([`crate::draft`]).
pub(crate) fn app_client() -> Option<&'static reqwest::Client> {
    static CLIENT: LazyLock<Option<reqwest::Client>> = LazyLock::new(|| builder().build().ok());
    CLIENT.as_ref()
}

/// The client every website is reached with; `None` when it could not be made.
pub(crate) fn client() -> Option<&'static reqwest::Client> {
    static CLIENT: LazyLock<Option<reqwest::Client>> =
        LazyLock::new(|| builder().dns_resolver(Arc::new(PublicOnly)).build().ok());
    CLIENT.as_ref()
}

/// The longest name a website can have.
const MAX_NAME: usize = 253;

/// Whether `url` may be asked for at all: http or https on its usual port, by name or by a public
/// IPv4 address, and never this app (`own`, its hosts). A name's addresses are checked when it is
/// looked up; an address written as numbers is never looked up, so it is checked here.
pub(crate) fn allowed(url: &reqwest::Url, own: &[String]) -> bool {
    if !matches!(url.scheme(), "http" | "https") || !matches!(url.port(), None | Some(80 | 443)) {
        return false;
    }
    let Some(host) = url.host_str() else {
        return false;
    };
    if let Ok(address) = host.parse::<std::net::Ipv4Addr>() {
        return egress::public(address.into());
    }
    // Measured as the limiter keeps it: only the one dot a full name may end with is left out.
    if host.strip_suffix('.').unwrap_or(host).len() > MAX_NAME {
        return false;
    }
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    !host.starts_with('[') && !own.contains(&host)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn only_public_websites_are_allowed() {
        let own = ["app.example".to_owned()];
        let ok = |url: &str| allowed(&url.parse().unwrap(), &own);
        for url in [
            "https://example.com/a?b",
            "http://example.com:80/",
            "https://8.8.8.8/",
            "https://sub.app.example/",
        ] {
            assert!(ok(url), "{url}");
        }
        for url in [
            "https://app.example/",
            "https://APP.example./x",
            "https://example.com:8443/",
            "http://127.0.0.1/",
            "http://2130706433/",
            "http://0x7f.1/",
            "http://192.168.1.1/",
            "http://100.87.9.65/",
            "http://169.254.169.254/latest",
            "http://[::1]/",
            "http://[2606:4700:4700::1111]/",
            "ftp://example.com/",
            "file:///etc/passwd",
        ] {
            assert!(!ok(url), "{url}");
        }
    }

    #[test]
    fn a_name_longer_than_any_website_has_is_refused() {
        let ok = |name: String| allowed(&format!("https://{name}/").parse().unwrap(), &[]);
        let long = "a.".repeat(126) + "b";
        assert_eq!(long.len(), 253);
        assert!(ok(long.clone()) && ok(long.clone() + "."));
        assert!(!ok(long + "b"));
        assert!(!ok("a.".repeat(100_000) + "b"));
        assert!(!ok("x".to_owned() + &".".repeat(100_000)));
    }

    #[test]
    fn a_name_with_one_private_address_is_refused() {
        let all = |texts: &[&str]| -> Vec<SocketAddr> {
            texts.iter().map(|text| text.parse().unwrap()).collect()
        };
        assert_eq!(
            usable(all(&["8.8.8.8:0", "[2606:4700:4700::1111]:0"])),
            Ok(all(&["8.8.8.8:0"]))
        );
        assert_eq!(
            usable(all(&["8.8.8.8:0", "10.0.0.1:0"])),
            Err(NoAddress::Private)
        );
        assert_eq!(usable(all(&["[::1]:0"])), Err(NoAddress::Unknown));
    }

    #[tokio::test]
    async fn the_client_never_connects_to_this_computer() {
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://localhost:{}/", server.local_addr().unwrap().port());
        let error = client().unwrap().get(url).send().await.unwrap_err();
        assert_eq!(crate::hop::problem(&error), "blocked");
    }
}
