//! A2A call-backs: an address the outside agent names is told when its task changes
//! (docs/outside-agents/protocols.md, section 8). An address gets nothing before it returned a
//! code, so that nobody can point this app at a stranger or at a private network.
use crate::a2a_wire::{id, text, Fault};
use crate::callbacks_store::{self as store, Stored, PER_ASK};
use crate::caller::{count, Caller, Refusal};
use axum::http::{header, HeaderMap, HeaderValue};
use base64::alphabet::STANDARD;
use base64::engine::general_purpose::{GeneralPurpose, GeneralPurposeConfig, URL_SAFE_NO_PAD};
use base64::engine::DecodePaddingMode;
use base64::Engine;
use rand::{rngs::OsRng, RngCore};
use serde_json::{json, Value};
use std::future::Future;
use std::time::Duration;
use url::Url;
use webagent_accounts::hmac_sha256;
use webagent_app_state::App;
use webagent_host_core::{digest, now, uuid};
use webagent_outside_agents_host::{post, Answer, Failure};

const URL_CHARS: usize = 2_048;
/// Bytes of a signing key.
const KEY: std::ops::RangeInclusive<usize> = 24..=64;
const CREDENTIALS: usize = 4_096;
/// Checks one connection may cause in a minute, and all of them together at one host name.
const CHECKS: u32 = 5;
const HOST_CHECKS: u32 = 10;
const CHECK_TIME: Duration = Duration::from_secs(10);
const CHECK_ANSWER: usize = 4_096;

/// How a message reaches an address outside.
pub trait Post: Sync {
    fn post(
        &self,
        url: &Url,
        headers: HeaderMap,
        body: Vec<u8>,
        limit: Duration,
        most: usize,
    ) -> impl Future<Output = Result<Answer, Failure>> + Send;
}

/// The internet, through the app's one guarded request.
pub struct Network;

impl Post for Network {
    async fn post(
        &self,
        url: &Url,
        headers: HeaderMap,
        body: Vec<u8>,
        limit: Duration,
        most: usize,
    ) -> Result<Answer, Failure> {
        post(url, headers, body, limit, most).await
    }
}

pub(crate) fn seconds() -> i64 {
    i64::try_from(now()).unwrap_or(i64::MAX)
}

/// Where and how one configuration is told.
pub(crate) struct Target {
    pub url: Url,
    /// `whsec_` and the signing key as Base64. Never sent anywhere.
    token: String,
    key: Vec<u8>,
    scheme: Option<String>,
    credentials: Option<String>,
}

impl Target {
    /// A target from its parts, all of them checked; `at` names the field that holds them.
    fn read(from: &Value, at: &str) -> Result<Self, Fault> {
        let name = |field: &str| match at {
            "" => field.to_owned(),
            _ => format!("{at}.{field}"),
        };
        let url = text(from, "url", &name("url"))?.unwrap_or_default();
        let url = address(url).ok_or_else(|| {
            let text = "An https address with a host name and the ordinary port is expected, \
                        without a user name, a password or a fragment, at most 2,048 characters";
            Fault::field(&name("url"), text)
        })?;
        let token = text(from, "token", &name("token"))?.unwrap_or_default();
        let key = key(token).ok_or_else(|| {
            let text = "Required: whsec_ followed by the Base64 of 24 to 64 random bytes. Every \
                        call-back is signed with it as Standard Webhooks describe";
            Fault::field(&name("token"), text)
        })?;
        let given = &from["authentication"];
        if !given.is_null() && !given.is_object() {
            let at = name("authentication");
            return Err(Fault::field(&at, "An object is expected"));
        }
        let at = name("authentication.scheme");
        let scheme = text(given, "scheme", &at)?;
        let named = |scheme: &str| {
            scheme.len() <= 64
                && scheme
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        };
        if given.is_object() && !scheme.is_some_and(named) {
            return Err(Fault::field(&at, "A scheme like Bearer is required"));
        }
        let at = name("authentication.credentials");
        let credentials = text(given, "credentials", &at)?;
        if credentials
            .is_some_and(|text| text.len() > CREDENTIALS || HeaderValue::from_str(text).is_err())
        {
            return Err(Fault::field(&at, "This cannot stand in a header"));
        }
        Ok(Self {
            url,
            token: token.to_owned(),
            key,
            scheme: scheme.map(str::to_owned),
            credentials: credentials.map(str::to_owned),
        })
    }

    pub fn unseal(app: &App, sealed: &[u8]) -> anyhow::Result<Self> {
        Self::read(&app.store.unseal(sealed)?, "")
            .map_err(|_| anyhow::anyhow!("A stored call-back is not readable"))
    }

    fn seal(&self, app: &App) -> anyhow::Result<Vec<u8>> {
        let mut value = json!({"url":self.url.as_str(),"token":self.token});
        if let Some(scheme) = &self.scheme {
            value["authentication"] = json!({"scheme":scheme,"credentials":self.credentials});
        }
        app.store.seal(&value)
    }

    fn url_digest(&self) -> String {
        digest(&json!(self.url.as_str()))
    }

    fn host(&self) -> &str {
        self.url.domain().unwrap_or_default()
    }

    /// The headers for `body`, signed at `at` as message `webhook` (Standard Webhooks).
    pub fn headers(&self, webhook: &str, at: i64, body: &[u8]) -> anyhow::Result<HeaderMap> {
        let mut signed = format!("{webhook}.{at}.").into_bytes();
        signed.extend_from_slice(body);
        let signature = BASE64.encode(hmac_sha256(&self.key, &signed));
        let mut headers = HeaderMap::new();
        headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/a2a+json"),
        );
        headers.insert("webhook-id", HeaderValue::from_str(webhook)?);
        headers.insert("webhook-timestamp", HeaderValue::from(at));
        headers.insert(
            "webhook-signature",
            HeaderValue::from_str(&format!("v1,{signature}"))?,
        );
        if let (Some(scheme), Some(credentials)) = (&self.scheme, &self.credentials) {
            let mut value = HeaderValue::from_str(&format!("{scheme} {credentials}"))?;
            value.set_sensitive(true);
            headers.insert(header::AUTHORIZATION, value);
        }
        Ok(headers)
    }

    /// Ask the address for the code it is sent; the kind of failure when it does not return it.
    /// What it answered is never told: it would show what stands at an address.
    pub async fn confirm<N: Post>(&self, net: &N) -> anyhow::Result<Result<(), &'static str>> {
        let mut code = [0; 32];
        OsRng.fill_bytes(&mut code);
        let challenge = URL_SAFE_NO_PAD.encode(code);
        let body = serde_json::to_vec(&json!({"type":"verification","challenge":challenge}))?;
        let webhook = format!("msg_verification_{}", uuid().replace('-', ""));
        let headers = self.headers(&webhook, seconds(), &body)?;
        let answer = net
            .post(&self.url, headers, body, CHECK_TIME, CHECK_ANSWER)
            .await;
        Ok(match answer {
            Err(failure) => Err(category(failure)),
            Ok(Answer { status, body }) => match refusal(status) {
                Some(refusal) => Err(refusal),
                None if returned(&body, &challenge) => Ok(()),
                None => Err("challenge_failed"),
            },
        })
    }
}

/// Whether `body` is an object with the code alone. An address that only repeats what it gets
/// sends more, and so confirms nothing.
fn returned(body: &[u8], challenge: &str) -> bool {
    let Ok(Value::Object(body)) = serde_json::from_slice(body) else {
        return false;
    };
    let Some(sent) = body.get("challenge").and_then(Value::as_str) else {
        return false;
    };
    // Compared under a key of this moment, so that the time taken tells nothing.
    let mut once = [0; 32];
    OsRng.fill_bytes(&mut once);
    let same = hmac_sha256(&once, sent.as_bytes()) == hmac_sha256(&once, challenge.as_bytes());
    same && body.len() == 1
}

/// Standard Base64 with or without its padding.
const BASE64: GeneralPurpose = GeneralPurpose::new(
    &STANDARD,
    GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
);

fn address(text: &str) -> Option<Url> {
    if text.len() > URL_CHARS {
        return None;
    }
    let url = Url::parse(text).ok()?;
    let usable = url.scheme() == "https"
        // The ordinary port is never spelled out.
        && url.port().is_none()
        && url.domain().is_some()
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none();
    usable.then_some(url)
}

fn key(token: &str) -> Option<Vec<u8>> {
    // Longer than any key, so that no huge text is decoded.
    let text = token
        .strip_prefix("whsec_")
        .filter(|text| text.len() <= 100)?;
    let key = BASE64.decode(text).ok()?;
    KEY.contains(&key.len()).then_some(key)
}

pub(crate) fn category(failure: Failure) -> &'static str {
    match failure {
        Failure::Address => "address_refused",
        Failure::Connection => "connection_refused",
        Failure::Timeout => "timeout",
        Failure::Tls => "tls_error",
    }
}

/// The kind of an answer that is no success.
pub(crate) fn refusal(status: u16) -> Option<&'static str> {
    match status / 100 {
        2 => None,
        3 => Some("http_3xx"),
        5 => Some("http_5xx"),
        _ => Some("http_4xx"),
    }
}

/// A configuration whose address returned its code.
pub(crate) struct Checked {
    id: Option<String>,
    target: Target,
    checked_at: i64,
}

impl Checked {
    /// The configuration in `from`, checked now unless this connection checked the address
    /// within a day. `ask` is its task, when there is one already.
    pub async fn new<N: Post>(
        caller: &Caller,
        net: &N,
        from: &Value,
        at: &str,
        ask: Option<&str>,
    ) -> Result<Self, Fault> {
        if !from.is_object() {
            return Err(Fault::field(at, "An object is expected"));
        }
        let name = if at.is_empty() {
            "id".into()
        } else {
            format!("{at}.id")
        };
        let mut checked = Self {
            id: id(from, "id", &name)?.map(str::to_owned),
            target: Target::read(from, at)?,
            checked_at: seconds(),
        };
        let (app, connection) = (&caller.app, &caller.connection);
        let pool = &app.store.app_pool;
        if let Some(ask) = ask {
            if store::full(pool, ask, &checked.id(ask)).await? {
                return Err(too_many());
            }
        }
        let url = checked.target.url_digest();
        if let Some(at) = store::checked(pool, &connection.id, &url, seconds()).await? {
            checked.checked_at = at;
            return Ok(checked);
        }
        count(app, "callbacks", connection, CHECKS)
            .await
            .map_err(Refusal::TooMany)?;
        let host = format!("outside:callback-host:{}", checked.target.host());
        let hits = &app.login_attempts;
        if !hits.hit_shared(host.clone(), HOST_CHECKS, 60, now()).await {
            let wait = hits.retry_after(&host, HOST_CHECKS, now()).await.max(1);
            return Err(Refusal::TooMany(wait).into());
        }
        if let Err(category) = checked.target.confirm(net).await? {
            let text = "The call-back address did not return the code. Nothing was registered. \
                        Use SendStreamingMessage, SubscribeToTask or GetTask instead.";
            let metadata = json!({"category":category});
            return Err(Fault::own(-32602, "CALLBACK_NOT_CONFIRMED", text, metadata));
        }
        // The check took a while.
        caller.still_open().await?;
        Ok(checked)
    }

    /// Without an id of its own the same address gets the same one, so a repeat adds nothing.
    fn id(&self, ask: &str) -> String {
        self.id.clone().unwrap_or_else(|| {
            let id = digest(&json!([ask, self.target.url.as_str()]));
            id.chars().take(32).collect()
        })
    }

    /// Keep it for ask `ask`; its id, or `None` when the ask ended or has no room for it.
    pub async fn save(&self, caller: &Caller, ask: &str) -> anyhow::Result<Option<String>> {
        let id = self.id(ask);
        let new = Stored {
            id: id.clone(),
            connection: caller.connection.id.clone(),
            url_digest: self.target.url_digest(),
            host_digest: digest(&json!(self.target.host())),
            sealed: self.target.seal(&caller.app)?,
            checked_at: self.checked_at,
        };
        let (pool, line) = (&caller.app.store.app_pool, &caller.connection.line_id);
        let kept = store::insert(pool, line, ask, &new, seconds()).await?;
        Ok(kept.then_some(id))
    }
}

fn too_many() -> Fault {
    Fault::unsupported(&format!(
        "A task takes at most {PER_ASK} push notification configurations. Delete one first."
    ))
}

/// A configuration as callers see it: without its key and its credentials.
fn shown(ask: &str, id: &str, target: &Target) -> Value {
    let mut shown = json!({"taskId":ask,"id":id,"url":target.url.as_str()});
    if let Some(scheme) = &target.scheme {
        shown["authentication"] = json!({"scheme":scheme});
    }
    shown
}

/// `CreateTaskPushNotificationConfig` for the caller's own live ask `ask`.
pub(crate) async fn create<N: Post>(
    caller: &Caller,
    net: &N,
    ask: &str,
    params: &Value,
) -> Result<Value, Fault> {
    let checked = Checked::new(caller, net, params, "", Some(ask)).await?;
    match checked.save(caller, ask).await? {
        Some(id) => Ok(shown(ask, &id, &checked.target)),
        None if store::full(&caller.app.store.app_pool, ask, &checked.id(ask)).await? => {
            Err(too_many())
        }
        None => Err(ended()),
    }
}

pub(crate) fn ended() -> Fault {
    Fault::unsupported("This task has ended. Read it with GetTask.")
}

/// `ListTaskPushNotificationConfigs`: there are few, so there is one page.
pub(crate) async fn list(caller: &Caller, ask: &str) -> Result<Value, Fault> {
    let app = &caller.app;
    let mut configs = Vec::new();
    for stored in store::of_ask(&app.store.app_pool, ask, None).await? {
        configs.push(shown(
            ask,
            &stored.id,
            &Target::unseal(app, &stored.sealed)?,
        ));
    }
    Ok(json!({"configs":configs,"nextPageToken":""}))
}

/// `GetTaskPushNotificationConfig`.
pub(crate) async fn get(caller: &Caller, ask: &str, params: &Value) -> Result<Value, Fault> {
    let app = &caller.app;
    let found = store::of_ask(&app.store.app_pool, ask, Some(config(params)?)).await?;
    let stored = found.first().ok_or_else(Fault::unknown_task)?;
    let target = Target::unseal(app, &stored.sealed)?;
    Ok(shown(ask, &stored.id, &target))
}

/// `DeleteTaskPushNotificationConfig`; one that is gone already is no error.
pub(crate) async fn delete(caller: &Caller, ask: &str, params: &Value) -> Result<Value, Fault> {
    store::delete(&caller.app.store.app_pool, ask, config(params)?).await?;
    Ok(json!({}))
}

fn config(params: &Value) -> Result<&str, Fault> {
    id(params, "id", "id")?.ok_or_else(|| Fault::field("id", "An id is required"))
}

#[cfg(test)]
#[path = "callbacks_tests.rs"]
mod tests;
