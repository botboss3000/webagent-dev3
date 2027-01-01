//! One notification to one device: the text in WebKit's declarative format, encrypted for the
//! device, posted to its push service with a signed token.
//!
//! Connections follow the callback rules (`crates/modules/notifications/host/callbacks.rs`):
//! every looked-up address must be public, the connection goes to exactly those addresses,
//! no proxy, no redirect, 10 seconds, at most 1 KiB of the answer read. Never log a
//! `reqwest` error: its text contains the push address.
use crate::address::Subscription;
use crate::keys::{self, ServerKey};
use anyhow::{anyhow, Result};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::time::Duration;

/// What one notification says and where it goes on the screen.
#[derive(Clone, Debug)]
pub struct Message<'a> {
    /// The chat title, or the product's name for messages about the device itself.
    pub title: &'a str,
    /// The event and the first line.
    pub body: &'a str,
    /// The absolute address a tap opens ([`crate::app_address`]).
    pub navigate: &'a str,
    /// The place (the browser's `tag`): a new notification there replaces the old one.
    pub place: &'a str,
    /// Its event id, so the browser can show a repeat without sound.
    pub event: &'a str,
    /// The chat it is about.
    pub chat: Option<&'a str>,
    /// The app page it is about, as the part of the address after `#`.
    pub page: Option<&'a str>,
    /// Shown without sound.
    pub silent: bool,
    /// Sent with `Urgency: high`.
    pub urgent: bool,
    /// Seconds the push service may keep it for an unreachable device.
    pub ttl: u64,
    /// Places whose notifications the browser closes (handled approvals and questions).
    pub closed: &'a [String],
    /// What its buttons offer, by the names `web/push/worker.js` knows; at most two are shown.
    pub buttons: &'a [&'static str],
    /// What the buttons answer: `{"approval": id}`, or `{"choice": {…}}` with the options.
    pub asks: &'a Value,
}

/// The error of a post our own address check refused before connecting: dropped, never
/// retried, and kept apart from a push service that could not be reached, which pauses it.
#[derive(Debug)]
pub struct Refused;

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("push address refused")
    }
}

impl std::error::Error for Refused {}

/// Most characters of a title.
const MAX_TITLE: usize = 80;
/// Most characters of a text.
const MAX_BODY: usize = 160;

fn clip(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

/// The text the browser receives (WebKit's declarative push format; other browsers hand the
/// same JSON to the worker). `mutable` is left out, so a supporting browser shows it without
/// the worker.
#[must_use]
pub fn payload(message: &Message<'_>) -> Value {
    let mut payload = json!({
        "web_push": 8030,
        "notification": {
            "title": clip(message.title, MAX_TITLE),
            "body": clip(message.body, MAX_BODY),
            "navigate": message.navigate,
            "tag": message.place,
            "silent": message.silent,
        },
        "v": 1,
        "event": message.event,
        "closed": message.closed,
    });
    if let Some(chat) = message.chat {
        payload["chat"] = json!(chat);
    }
    if let Some(page) = message.page {
        payload["page"] = json!(page);
    }
    if !message.buttons.is_empty() {
        payload["buttons"] = json!(message.buttons);
    }
    for (name, asked) in message.asks.as_object().into_iter().flatten() {
        payload[name] = asked.clone();
    }
    payload
}

/// The `Topic` header: the first 32 characters of the base64url SHA-256 of the device id and
/// the place, so a newer message for the same place replaces one still waiting.
#[must_use]
pub fn topic(device: &str, place: &str) -> String {
    let digest = ring::digest::digest(
        &ring::digest::SHA256,
        format!("{device}\n{place}").as_bytes(),
    );
    URL_SAFE_NO_PAD.encode(digest.as_ref())[..32].to_owned()
}

/// The request to post, without sending it: headers and the encrypted body.
pub fn request(
    client: &reqwest::Client,
    to: &Subscription,
    device: &str,
    key: &ServerKey,
    subject: &str,
    message: &Message<'_>,
    now: u64,
) -> Result<reqwest::Request> {
    let text = serde_json::to_vec(&payload(message))?;
    let body = crate::crypto::encrypt(&to.p256dh, &to.auth, &text)?;
    Ok(client
        .post(to.url.clone())
        .header("content-type", "application/octet-stream")
        .header("content-encoding", "aes128gcm")
        .header("ttl", message.ttl.to_string())
        .header("urgency", if message.urgent { "high" } else { "normal" })
        .header("topic", topic(device, message.place))
        .header(
            "authorization",
            keys::authorization(key, &to.origin(), subject, now)?,
        )
        .body(body)
        .build()
        .map_err(|_| anyhow!("push request could not be built"))?)
}

/// The way messages reach the push services: [`Network`], or a fake push service in tests.
pub trait Sender: Sync {
    /// Post `message` to the device `device` at `to`; the push service's status code.
    fn post(
        &self,
        to: &Subscription,
        device: &str,
        key: &ServerKey,
        subject: &str,
        message: &Message<'_>,
        now: u64,
    ) -> impl std::future::Future<Output = Result<u16>> + Send;
}

/// The push services themselves, over the network ([`post`]).
pub struct Network;

impl Sender for Network {
    fn post(
        &self,
        to: &Subscription,
        device: &str,
        key: &ServerKey,
        subject: &str,
        message: &Message<'_>,
        now: u64,
    ) -> impl std::future::Future<Output = Result<u16>> + Send {
        post(to, device, key, subject, message, now)
    }
}

/// Post `message` to the device `device` at `to`; returns the push service's status code.
/// An error means nothing was answered (refused address, no connection, time-out); its text
/// never contains the push address.
pub async fn post(
    to: &Subscription,
    device: &str,
    key: &ServerKey,
    subject: &str,
    message: &Message<'_>,
    now: u64,
) -> Result<u16> {
    let host = to
        .url
        .domain()
        .ok_or_else(|| anyhow!("push host missing"))?
        .to_owned();
    let addresses: Vec<SocketAddr> = tokio::time::timeout(
        Duration::from_secs(3),
        tokio::net::lookup_host((host.as_str(), 443)),
    )
    .await
    .map_err(|_| anyhow!("push host lookup timed out"))?
    .map_err(|_| anyhow!("push host lookup failed"))?
    .collect();
    if !crate::address::all_public(&addresses.iter().map(SocketAddr::ip).collect::<Vec<_>>()) {
        return Err(Refused.into());
    }
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(3))
        .timeout(Duration::from_secs(10))
        .resolve_to_addrs(&host, &addresses)
        .build()
        .map_err(|_| anyhow!("push client unavailable"))?;
    let request = request(&client, to, device, key, subject, message, now)?;
    let mut response = client
        .execute(request)
        .await
        .map_err(|_| anyhow!("push service unreachable"))?;
    let status = response.status().as_u16();
    let mut read = 0usize;
    while let Ok(Some(chunk)) = response.chunk().await {
        read = read.saturating_add(chunk.len());
        if read >= 1024 {
            break;
        }
    }
    Ok(status)
}

#[cfg(test)]
#[path = "send_tests.rs"]
mod tests;
