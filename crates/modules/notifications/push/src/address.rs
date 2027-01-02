//! Push addresses: which push services are allowed and the rules every address and browser
//! key must meet, checked when a device is saved and again before every send.
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use reqwest::Url;
use serde_json::Value;

/// Longest push address accepted.
const MAX_ADDRESS: usize = 2048;
/// The refusal for a host outside the fixed list.
pub const UNSUPPORTED: &str = "This browser's push service is not supported yet";
/// The refusal for anything else wrong with a subscription.
pub const INVALID: &str = "Invalid notification subscription";

/// The push service a host belongs to, from a list fixed in code (never a setting): exactly
/// Google's two hosts and Mozilla's, or any host under Apple's and Microsoft's domains.
#[must_use]
pub fn service(host: &str) -> Option<&'static str> {
    match host {
        "fcm.googleapis.com" | "jmt17.google.com" => Some("google"),
        "updates.push.services.mozilla.com" => Some("mozilla"),
        _ if under(host, ".push.apple.com") => Some("apple"),
        _ if under(host, ".notify.windows.com") => Some("microsoft"),
        _ => None,
    }
}

/// Whether `host` is a name under `suffix` (which starts with a dot), with a non-empty label.
fn under(host: &str, suffix: &str) -> bool {
    host.strip_suffix(suffix)
        .is_some_and(|label| !label.is_empty() && !label.ends_with('.'))
}

/// A browser subscription that passed every rule.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Subscription {
    /// The push address, in its parsed form.
    pub endpoint: String,
    /// Its parsed form.
    pub url: Url,
    /// The push service (`google`, `mozilla`, `apple` or `microsoft`).
    pub service: &'static str,
    /// The browser's P-256 key, 65 bytes starting with 0x04.
    pub p256dh: Vec<u8>,
    /// The browser's 16-byte secret.
    pub auth: Vec<u8>,
}

impl Subscription {
    /// The push service's origin (`https://host`): the audience of its tokens.
    #[must_use]
    pub fn origin(&self) -> String {
        self.url.origin().ascii_serialization()
    }

    /// The values sealed in the device row, with the browser's user-agent text.
    #[must_use]
    pub fn sealed_value(&self, user_agent: &str) -> Value {
        serde_json::json!({
            "endpoint": self.endpoint,
            "p256dh": URL_SAFE_NO_PAD.encode(&self.p256dh),
            "auth": URL_SAFE_NO_PAD.encode(&self.auth),
            "user_agent": user_agent,
        })
    }

    /// A subscription read back from a device row's sealed value, checked again.
    pub fn from_sealed(value: &Value) -> Result<Self, &'static str> {
        parse(&serde_json::json!({
            "endpoint": value["endpoint"],
            "keys": {"p256dh": value["p256dh"], "auth": value["auth"]},
        }))
    }
}

/// The digest of a push address: the unique lookup column. It needs no secret key, because
/// a push address contains a long random part.
#[must_use]
pub fn digest(endpoint: &str) -> String {
    webagent_configuration::digest(endpoint)
}

/// Check a push address alone (the stop route's body): https on port 443, no user name,
/// password or fragment, an allowed host, and at most 2048 characters both as sent and as
/// parsed. The parsed form is the one stored, sent to and digested, so spellings the parser
/// makes equal (a host's letter case, the default port) are one device; others, such as a
/// percent-encoded character, stay apart (browsers send one form).
pub fn endpoint(text: &str) -> Result<(Url, &'static str), &'static str> {
    if text.len() > MAX_ADDRESS {
        return Err(INVALID);
    }
    let url = Url::parse(text).map_err(|_| INVALID)?;
    if url.as_str().len() > MAX_ADDRESS
        || url.scheme() != "https"
        || url.port_or_known_default() != Some(443)
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return Err(INVALID);
    }
    // A name, never an address: `domain` is `None` for IP hosts.
    let service = service(url.domain().ok_or(INVALID)?).ok_or(UNSUPPORTED)?;
    Ok((url, service))
}

/// A key part of a subscription: base64url, with or without padding, of exactly `len` bytes.
fn key(value: &Value, len: usize) -> Result<Vec<u8>, &'static str> {
    let text = value.as_str().ok_or(INVALID)?;
    // Bounded before decoding: a 65-byte key is 87 characters, a 16-byte one 22.
    if text.len() > 100 {
        return Err(INVALID);
    }
    URL_SAFE_NO_PAD
        .decode(text.trim_end_matches('='))
        .ok()
        .filter(|bytes| bytes.len() == len)
        .ok_or(INVALID)
}

/// Whether `p256dh` is a P-256 public key a message can be encrypted for: one throwaway key
/// agreement, so a made-up key is refused when it is saved, not at every send.
fn usable(p256dh: &[u8]) -> bool {
    use ring::agreement::{agree_ephemeral, EphemeralPrivateKey, UnparsedPublicKey, ECDH_P256};
    EphemeralPrivateKey::generate(&ECDH_P256, &ring::rand::SystemRandom::new()).is_ok_and(|mine| {
        agree_ephemeral(mine, &UnparsedPublicKey::new(&ECDH_P256, p256dh), |_| ()).is_ok()
    })
}

/// Check a browser's `PushSubscription.toJSON()`: `{"endpoint", "keys": {"p256dh", "auth"}}`.
pub fn parse(value: &Value) -> Result<Subscription, &'static str> {
    let text = value["endpoint"].as_str().ok_or(INVALID)?;
    let (url, service) = endpoint(text)?;
    let p256dh = key(&value["keys"]["p256dh"], 65)?;
    if p256dh.first() != Some(&4) || !usable(&p256dh) {
        return Err(INVALID);
    }
    let auth = key(&value["keys"]["auth"], 16)?;
    Ok(Subscription {
        endpoint: url.as_str().to_owned(),
        url,
        service,
        p256dh,
        auth,
    })
}

/// The looked-up addresses of a push service that may be connected to: its IPv4 addresses, or
/// none when any address found is private, local or special-purpose. IPv6 is never used: this
/// server and its network have ordinary public IPv6 addresses, which no range tells apart.
#[must_use]
pub fn reachable(found: &[std::net::SocketAddr]) -> Vec<std::net::SocketAddr> {
    if !found
        .iter()
        .all(|address| webagent_platform::egress::public(address.ip()))
    {
        return Vec::new();
    }
    found
        .iter()
        .filter(|address| address.is_ipv4())
        .copied()
        .collect()
}

#[cfg(test)]
#[path = "address_tests.rs"]
mod tests;
