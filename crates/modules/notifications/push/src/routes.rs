//! The seven routes (`docs/push-notifications-implementation.md`, "Routes"). All but the stop route sit behind
//! the normal sign-in, request-token and origin checks, and serve only a person's own sign-in:
//! never a guest, a test account, a widget, an agent's browser or a bearer token. Turning on,
//! opening, switches and tests also need the audience in `config/notifications/push.json` to
//! include the person and this installation's public https address; otherwise they answer 403
//! (`GET /push`: `available: false`). Outside that audience the owner and the active Operators of
//! any agent may use them too, unless it is `off`: they get only requests for staff
//! (`GET /push`: `staff_only: true`), checked again at every send. Whatever the audience, opening the app still ends another
//! person's device in that browser, people can remove their own devices, and an administrator
//! can replace the server key. The stop route needs no sign-in: knowing a push address is the
//! proof, and it can only silence that device.
//!
//! Each handler reads its surroundings into a `Push` and passes it on, so tests run every
//! rule with set settings, a set public address, set mail settings and a fake push service.
use crate::address::{self, Subscription};
use crate::device_name::device_name;
use crate::keys::{self, ServerKey};
use crate::send::{Message, Network, Sender};
use axum::extract::{DefaultBodyLimit, Path};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, patch, post, put};
use axum::{Extension, Json, Router};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use ring::rand::{SecureRandom, SystemRandom};
use serde_json::{json, Value};
use sqlx::pool::PoolConnection;
use sqlx::Sqlite;
use std::collections::HashSet;
use std::sync::Mutex;
use webagent_access::identity::{CredentialKind, Identity};
use webagent_accounts::LoginAttempts;
use webagent_accounts_host::group_accounts::GroupAccounts;
use webagent_app_state::{App, State};
use webagent_chat_host_storage::help_alerts;
use webagent_host_core::{bad, now, uuid, Api, ApiError, StoreCore};
use webagent_notifications::mail;
use webagent_notifications::push::store::{
    self, Address, Device, Opened, Proof, SignIn, Switches, TurnOn,
};
use webagent_notifications::push::{Audience, End, Settings};
use webagent_notifications_host_storage::UserNotices;
use webagent_storage_host::StorageStore;

/// Largest request body.
const MAX_BODY: usize = 16 * 1024;
const MAX_CHOICES: usize = 128 * 1024;
/// Turn-ons, and tests, per person per hour.
const PER_HOUR: u32 = 20;
/// Seconds a push service keeps a message about the device itself.
const DEVICE_TTL: u64 = 10 * 60;
/// Longest proof value accepted (one is 43 characters).
const MAX_PROOF: usize = 64;

const SIGN_IN: &str = "Sign in required";
const NOT_AVAILABLE: &str = "Notifications are not available";
const NOT_YOURS: &str = "Notifications on your devices need your own sign-in";
const TOO_MANY: &str = "You have notifications on for 10 devices. Remove one first.";
const TOO_OFTEN: &str = "Too many tries. Try again in an hour.";
const NEW_KEY: &str = "The notification key changed. Turn notifications on again.";
const NOT_DELIVERED: &str = "The notification could not be delivered. Try again later.";
const SUBSCRIPTION_GONE: &str =
    "This browser's notification subscription no longer works. Turn notifications on again.";
const DEVICE_OFF: &str = "Notifications are off on this device";
const NO_DEVICE: &str = "Device not found";
const ACCOUNT_CHANGED: &str =
    "That device stopped: your password or sign-in settings changed. Open the app there again.";

fn refused(status: StatusCode, text: &str) -> ApiError {
    ApiError(status, text.into())
}

/// What the routes work with: the person's store, the request limiter, the live push and mail
/// settings, this installation's public address and the way to the push services.
struct Push<'a, S> {
    store: &'a StorageStore,
    attempts: &'a LoginAttempts,
    settings: Settings,
    /// `https://host` ([`crate::public_origin`]); without it notifications are not available.
    origin: Option<String>,
    /// The mail settings when mail is set up, for the new-device mail.
    mail: Option<mail::Settings>,
    sender: &'a S,
}

/// The right to turn on devices here.
struct Admitted<'a> {
    /// The public address notifications open.
    origin: &'a str,
    /// Only requests for staff are sent.
    staff_only: bool,
}

impl<'a> Push<'a, Network> {
    /// The live surroundings of a request.
    fn live(app: &'a App) -> Self {
        Self {
            store: &app.store.0,
            attempts: &app.login_attempts,
            settings: Settings::live(),
            origin: crate::public_origin(),
            mail: mail::Settings::live()
                .ok()
                .filter(mail::Settings::configured),
            sender: &Network,
        }
    }
}

impl<S: Sender> Push<'_, S> {
    fn core(&self) -> &StoreCore {
        &self.store.core
    }

    /// What `identity` may turn on here: everything when the audience includes them; outside it,
    /// unless it is off, requests for staff for somebody who is staff of any agent.
    async fn admitted(&self, identity: &Identity) -> Result<Option<Admitted<'_>>, ApiError> {
        let Some(origin) = self.origin.as_deref() else {
            return Ok(None);
        };
        let audience = self.settings.audience;
        let staff_only = !audience.admits(identity.admin_power());
        if staff_only
            && (audience == Audience::Off
                || !help_alerts::is_staff_of_any_agent(self.store, identity.user_id()).await?)
        {
            return Ok(None);
        }
        Ok(Some(Admitted { origin, staff_only }))
    }

    /// The caller and the public address, or the refusal of the routes that need both.
    async fn caller<'i>(
        &self,
        identity: Option<&'i Identity>,
    ) -> Result<(&'i Identity, String), ApiError> {
        let identity = person(identity)?;
        let admitted = self
            .admitted(identity)
            .await?
            .ok_or_else(|| refused(StatusCode::FORBIDDEN, NOT_AVAILABLE))?;
        Ok((identity, admitted.origin.to_owned()))
    }
}

/// The caller as a person with their own sign-in; anything else is refused.
fn person(identity: Option<&Identity>) -> Result<&Identity, ApiError> {
    let identity = identity.ok_or_else(|| refused(StatusCode::UNAUTHORIZED, SIGN_IN))?;
    if identity.kind != CredentialKind::Person
        || identity.principal.role == webagent_access::Role::Guest
        || identity.principal.test_account
        || identity.user_id().is_empty()
    {
        return Err(refused(StatusCode::FORBIDDEN, NOT_YOURS));
    }
    Ok(identity)
}

/// Whether the sign-in record `key` of `user` exists now.
async fn sign_in_exists(core: &StoreCore, user: &str, key: &str) -> Result<bool, ApiError> {
    let accounts = GroupAccounts::of_user(core, user).await?;
    Ok(accounts.repository().sign_in_exists(key).await?)
}

/// After a device was written: whether the sign-in it was written under is still there. If it was
/// revoked in between, the revoke may have looked for devices before this one was written, so the
/// device ends here.
async fn still_signed_in(
    core: &StoreCore,
    user: &str,
    id: &str,
    key: &str,
    at: i64,
) -> Result<bool, ApiError> {
    #[cfg(test)]
    tests::between_the_looks().await;
    if sign_in_exists(core, user, key).await? {
        return Ok(true);
    }
    let mut tx = write(core).await?;
    let same = store::get(&mut tx, id)
        .await?
        .is_some_and(|device| device.auth_key == key);
    if same {
        store::end_with_message(&mut tx, id, End::Revoked, at).await?;
    }
    tx.commit().await.map_err(anyhow::Error::from)?;
    Ok(false)
}

/// The sign-in this request came with; `exists` as [`sign_in_exists`] just answered.
fn sign_in<'a>(identity: &'a Identity, doc: &Value, exists: bool) -> SignIn<'a> {
    SignIn {
        key: &identity.credential_key,
        exists,
        generation: &identity.generation,
        epoch: identity.auth_epoch,
        expires: doc["expires"].as_i64().unwrap_or(0),
    }
}

/// One connection of the application database, for a read outside a transaction.
async fn connection(core: &StoreCore) -> Result<PoolConnection<Sqlite>, ApiError> {
    Ok(core.app_pool.acquire().await.map_err(anyhow::Error::from)?)
}

/// A write transaction on the application database that takes the write lock first, so a
/// concurrent writer makes it wait instead of failing it after its first read.
async fn write(core: &StoreCore) -> Result<sqlx::Transaction<'static, Sqlite>, ApiError> {
    Ok(core
        .app_pool
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(anyhow::Error::from)?)
}

fn stamp(at: u64) -> i64 {
    i64::try_from(at).unwrap_or(i64::MAX)
}

/// The browser's user-agent text, as kept for sign-ins (at most 256 characters).
fn user_agent(headers: &HeaderMap) -> String {
    headers
        .get("user-agent")
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .chars()
        .take(256)
        .collect()
}

/// A new proof value for the browser and the digest its device row keeps. No secret key is
/// needed for the digest: the value is 32 random bytes.
fn new_proof() -> anyhow::Result<(String, String)> {
    let mut bytes = [0u8; 32];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| anyhow::anyhow!("Proof value could not be made"))?;
    let value = URL_SAFE_NO_PAD.encode(bytes);
    let digest = proof_digest(&value);
    Ok((value, digest))
}

fn proof_digest(value: &str) -> String {
    webagent_configuration::digest(value)
}

/// Log a push service host outside the fixed list once per process (its name only).
fn note_unsupported(subscription: &Value) {
    static SEEN: Mutex<Option<HashSet<String>>> = Mutex::new(None);
    let Some(host) = subscription["endpoint"]
        .as_str()
        .and_then(|text| reqwest::Url::parse(text).ok())
        .and_then(|url| url.host_str().map(str::to_owned))
    else {
        return;
    };
    let mut seen = SEEN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let seen = seen.get_or_insert_with(HashSet::new);
    if seen.len() < 32 && seen.insert(host.clone()) {
        tracing::warn!(host = %host, "push: unsupported push service");
    }
}

fn checked(subscription: &Value) -> Result<Subscription, ApiError> {
    address::parse(subscription).map_err(|text| {
        if text == address::UNSUPPORTED {
            note_unsupported(subscription);
        }
        bad(text)
    })
}

/// A message about the device itself, titled with the product's name.
fn device_message<'a>(
    title: &'a str,
    navigate: &'a str,
    event: &'a str,
    body: &'a str,
    urgent: bool,
) -> Message<'a> {
    Message {
        title,
        body,
        navigate,
        place: "device",
        event,
        chat: None,
        page: None,
        silent: false,
        urgent,
        ttl: DEVICE_TTL,
        closed: &[],
        buttons: &[],
        asks: &Value::Null,
    }
}

/// The word kept in `last_result` for a send's outcome; `None` when it was delivered.
fn failure(outcome: &anyhow::Result<u16>) -> Option<&'static str> {
    match outcome {
        Ok(200..=299) => None,
        Ok(404 | 410) => Some("gone"),
        Ok(500..=599) => Some("failed"),
        Ok(_) => Some("refused"),
        Err(_) => Some("unreachable"),
    }
}

/// The refusal for a message that did not arrive: 409 when the subscription no longer works,
/// 424 otherwise. Never 403 (the browser repeats a write after a 403) and never a 5xx (a proxy
/// in front of the app replaces its text).
fn undelivered(failure: &str) -> ApiError {
    if failure == "gone" {
        refused(StatusCode::CONFLICT, SUBSCRIPTION_GONE)
    } else {
        refused(StatusCode::FAILED_DEPENDENCY, NOT_DELIVERED)
    }
}

/// Post a message about the device itself and log its outcome (device id, service, status):
/// a warning for anything but success.
async fn deliver<S: Sender>(
    push: &Push<'_, S>,
    to: &Subscription,
    device: &str,
    key: &ServerKey,
    origin: &str,
    message: &Message<'_>,
) -> anyhow::Result<u16> {
    let outcome = push
        .sender
        .post(to, device, key, origin, message, now())
        .await;
    match &outcome {
        Ok(status @ 200..=299) => tracing::info!(
            device,
            service = to.service,
            status,
            "push: device message posted"
        ),
        Ok(status) => tracing::warn!(
            device,
            service = to.service,
            status,
            "push: the push service refused a device message"
        ),
        Err(_) => tracing::warn!(
            device,
            service = to.service,
            "push: push service unreachable"
        ),
    }
    outcome
}

/// The device as the list shows it: no address, no keys, no proof.
fn view(core: &StoreCore, device: &Device) -> Value {
    let agent = core
        .unseal(&device.sealed)
        .ok()
        .and_then(|value| value["user_agent"].as_str().map(str::to_owned))
        .unwrap_or_default();
    json!({
        "id": device.id,
        "name": device_name(&agent),
        "service": device.service,
        "on": device.on,
        "end_reason": device.end_reason,
        "created_at": device.created_at,
        "opened_at": device.opened_at,
        "sent_at": device.sent_at,
        "last_result": device.last_result,
        "switches": {
            "needs_you": device.switches.needs_you,
            "stopped": device.switches.stopped,
            "resumed": device.switches.resumed,
            "finished": device.switches.finished,
            "scheduled": device.switches.scheduled,
            "model_problem": device.switches.model_problem,
            "messages": device.switches.messages,
        },
    })
}

/// Add the Notifications page entry about a new device from its own task: the device is
/// already on, and neither a slow write nor a client that hangs up loses the entry.
fn add_entry(store: &StorageStore, text: String) {
    let store = store.clone();
    tokio::spawn(async move {
        if store.add_notice("device", "info", &text).await.is_err() {
            tracing::warn!("push: the new-device notification entry could not be added");
        }
    });
}

/// `GET /push`: whether notifications are available here, the server's public key and the
/// person's devices.
async fn status(Extension(app): Extension<App>) -> Api {
    status_in(&Push::live(&app), app.identity.as_deref()).await
}

async fn status_in<S: Sender>(push: &Push<'_, S>, identity: Option<&Identity>) -> Api {
    // A guest is told that an account gets notifications, only while every member does.
    let guest = identity.is_some_and(|identity| {
        identity.kind == CredentialKind::Person
            && identity.principal.role == webagent_access::Role::Guest
    });
    if guest && push.settings.audience == Audience::Everyone && push.origin.is_some() {
        return Ok(Json(json!({"available": false, "account": true})));
    }
    let identity = person(identity)?;
    let Some(admitted) = push.admitted(identity).await? else {
        return Ok(Json(json!({"available": false})));
    };
    let core = push.core();
    let key = keys::current(&core.app_pool, core).await?;
    let devices = store::list(&core.app_pool, identity.user_id()).await?;
    Ok(Json(json!({
        "available": true,
        "staff_only": admitted.staff_only,
        "key": key.public(),
        "key_id": key.id(),
        "max_devices": store::MAX_DEVICES,
        "finished_after_seconds": push.settings.finished_after_seconds,
        "devices": devices.iter().map(|device| view(core, device)).collect::<Vec<_>>(),
    })))
}

/// `POST /push/devices`: turn notifications on for this browser. The first notification is
/// sent inside the request; if the push service refuses it, no device is kept. A new device
/// (or one the person removed, or that ended with a revoked sign-in or an account change) is
/// announced where a thief cannot hide it: a mail to the verified address, queued in the same
/// transaction as the device, and an entry on the Notifications page. The answer carries the
/// proof value the browser keeps for moving the device to a new address later.
async fn turn_on(
    Extension(app): Extension<App>,
    Extension(doc): Extension<Value>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Api {
    let push = Push::live(&app);
    turn_on_in(&push, app.identity.as_deref(), &doc, &headers, &body).await
}

async fn turn_on_in<S: Sender>(
    push: &Push<'_, S>,
    identity: Option<&Identity>,
    doc: &Value,
    headers: &HeaderMap,
    body: &Value,
) -> Api {
    let (identity, origin) = push.caller(identity).await?;
    let user = identity.user_id();
    let at = now();
    if !push
        .attempts
        .hit(format!("push:on:{user}"), PER_HOUR, 3600, at)
        .await
    {
        return Err(refused(StatusCode::TOO_MANY_REQUESTS, TOO_OFTEN));
    }
    let subscription = checked(&body["subscription"])?;
    let core = push.core();
    let key = keys::current(&core.app_pool, core).await?;
    if body["key_id"].as_str() != Some(key.id()) {
        return Err(refused(StatusCode::CONFLICT, NEW_KEY));
    }
    let digest = address::digest(&subscription.endpoint);
    let agent = user_agent(headers);
    let existing = store::by_address(&mut *connection(core).await?, &digest)
        .await?
        .filter(|device| device.user_id == user);
    let id = existing
        .as_ref()
        .map_or_else(uuid, |device| device.id.clone());
    let others = store::list(&core.app_pool, user)
        .await?
        .iter()
        .filter(|device| device.on && device.id != id)
        .count();
    if others >= store::MAX_DEVICES as usize {
        return Err(refused(StatusCode::CONFLICT, TOO_MANY));
    }
    let navigate = crate::app_address(&origin, None, None);
    let event = format!("device:{id}:on:{at}");
    let title = webagent_configuration::brand::name();
    let message = device_message(
        &title,
        &navigate,
        &event,
        "Notifications are on for this device.",
        false,
    );
    let outcome = deliver(push, &subscription, &id, &key, &origin, &message).await;
    if let Some(failed) = failure(&outcome) {
        return Err(undelivered(failed));
    }
    // Everything the transaction needs is read and sealed first, so it never waits on itself:
    // the account and its address key for the mail, the sealed address, the proof value.
    let name = device_name(&agent);
    let device_mail = GroupAccounts::of_user(core, user)
        .await?
        .repository()
        .push_device_mail(push.mail.as_ref(), user, &name)
        .await?;
    let sealed = core.seal(&subscription.sealed_value(&agent))?;
    let (proof, proof_digest) = new_proof()?;
    let written_at = stamp(at);
    // Written only now, and only while the sign-in record exists: a revoke that arrived while
    // the first notification was on its way leaves nothing behind.
    let signed_in = sign_in_exists(core, identity.user_id(), &identity.credential_key).await?;
    let mut tx = write(core).await?;
    let address = Address {
        digest: &digest,
        sealed: &sealed,
        service: subscription.service,
        key_id: key.id(),
    };
    let answer = store::turn_on(
        &mut tx,
        user,
        &id,
        address,
        &proof_digest,
        sign_in(identity, doc, signed_in),
        written_at,
    )
    .await?;
    // Committed only when the device was written: a refusal drops the transaction, so it
    // changes nothing (another person's device at this address included).
    match answer {
        TurnOn::On { id, announce } => {
            store::record(&mut tx, &id, None, written_at).await?;
            let queued = match (&device_mail, announce) {
                (Some(device_mail), true) => {
                    Some(device_mail.queue(&mut tx, user, written_at).await?)
                }
                _ => None,
            };
            tx.commit().await.map_err(anyhow::Error::from)?;
            let kept = still_signed_in(
                core,
                identity.user_id(),
                &id,
                &identity.credential_key,
                written_at,
            )
            .await;
            match queued {
                Some(true) => mail::wake(),
                Some(false) => tracing::warn!(
                    device = %id,
                    "push: the new-device mail was held back by a sending cap"
                ),
                None => {}
            }
            if !kept? {
                return Err(refused(StatusCode::UNAUTHORIZED, SIGN_IN));
            }
            if announce {
                add_entry(
                    push.store,
                    format!("Notifications were turned on for {name}."),
                );
            }
            Ok(Json(json!({"state": "on", "id": id, "proof": proof})))
        }
        TurnOn::SignedOut => Err(refused(StatusCode::UNAUTHORIZED, SIGN_IN)),
        TurnOn::TooMany => Err(refused(StatusCode::CONFLICT, TOO_MANY)),
    }
}

/// An answer that hands the browser a new proof value when `issued`.
fn with_proof(mut answer: Value, issued: bool, proof: &str) -> Value {
    if issued {
        answer["proof"] = json!(proof);
    }
    answer
}

/// `PUT /push/device`: the app was opened in this browser. Body: the device id it remembers,
/// its subscription (`null` when it has none), the key id it subscribed with and the proof
/// value it keeps. Answers `on`, `other`, `resubscribe` (with the current key) or `stopped`;
/// `on` and `resubscribe` carry a new proof value when the browser had none that fits.
async fn opened(
    Extension(app): Extension<App>,
    Extension(doc): Extension<Value>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Api {
    let push = Push::live(&app);
    opened_in(&push, app.identity.as_deref(), &doc, &headers, &body).await
}

async fn opened_in<S: Sender>(
    push: &Push<'_, S>,
    identity: Option<&Identity>,
    doc: &Value,
    headers: &HeaderMap,
    body: &Value,
) -> Api {
    let identity = person(identity)?;
    let subscription = match &body["subscription"] {
        Value::Null => None,
        value => Some(checked(value)?),
    };
    let core = push.core();
    let digest = subscription
        .as_ref()
        .map(|subscription| address::digest(&subscription.endpoint));
    let written_at = stamp(now());
    if push.admitted(identity).await?.is_none() {
        // Outside the audience, another person's device in this browser still ends.
        if let Some(digest) = &digest {
            let mut tx = write(core).await?;
            let ended = store::end_others(&mut tx, identity.user_id(), digest, written_at).await?;
            tx.commit().await.map_err(anyhow::Error::from)?;
            if ended {
                return Ok(Json(json!({"state": "other"})));
            }
        }
        return Err(refused(StatusCode::FORBIDDEN, NOT_AVAILABLE));
    }
    let key = keys::current(&core.app_pool, core).await?;
    let agent = user_agent(headers);
    let sealed = match &subscription {
        Some(subscription) => Some(core.seal(&subscription.sealed_value(&agent))?),
        None => None,
    };
    let address = match (&subscription, &sealed, &digest) {
        (Some(subscription), Some(sealed), Some(digest)) => Some(Address {
            digest,
            sealed,
            service: subscription.service,
            key_id: body["key_id"].as_str().unwrap_or(""),
        }),
        _ => None,
    };
    let given = body["proof"]
        .as_str()
        .filter(|value| value.len() <= MAX_PROOF)
        .map(proof_digest);
    let (fresh, fresh_digest) = new_proof()?;
    let proof = Proof {
        given: given.as_deref(),
        fresh: &fresh_digest,
    };
    let signed_in = sign_in_exists(core, identity.user_id(), &identity.credential_key).await?;
    let mut tx = write(core).await?;
    let answer = store::opened(
        &mut tx,
        identity.user_id(),
        body["id"].as_str(),
        address,
        proof,
        key.id(),
        sign_in(identity, doc, signed_in),
        written_at,
    )
    .await?;
    let state = match answer {
        Opened::On { id, issued } => with_proof(json!({"state": "on", "id": id}), issued, &fresh),
        Opened::Other => json!({"state": "other"}),
        Opened::Resubscribe { id, issued } => with_proof(
            json!({"state": "resubscribe", "id": id, "key": key.public(), "key_id": key.id()}),
            issued,
            &fresh,
        ),
        Opened::Stopped => json!({"state": "stopped"}),
        // The transaction is dropped: nothing is written for a sign-in that is gone.
        Opened::SignedOut => return Err(refused(StatusCode::UNAUTHORIZED, SIGN_IN)),
    };
    tx.commit().await.map_err(anyhow::Error::from)?;
    let mut state = state;
    // The open places, so the browser closes handled approvals and questions, the places whose
    // news was read elsewhere, and the newest
    // notification sent here (an iPhone's tap may only bring the app forward).
    if state["state"] == "on" {
        if let Some(id) = state["id"].as_str().map(str::to_owned) {
            if !still_signed_in(
                core,
                identity.user_id(),
                &id,
                &identity.credential_key,
                written_at,
            )
            .await?
            {
                return Err(refused(StatusCode::UNAUTHORIZED, SIGN_IN));
            }
            let (open, closed) = crate::sender::handled_places(push.store, &id, written_at).await?;
            state["open"] = json!(open);
            state["closed"] = json!(closed);
            let newest =
                webagent_notifications::push::jobs::newest_sent(&core.app_pool, &id).await?;
            state["newest"] =
                newest.map_or(Value::Null, |(chat, at)| json!({"chat": chat, "at": at}));
        }
    }
    Ok(Json(state))
}

fn switches(value: &Value) -> Option<Switches> {
    Some(Switches {
        needs_you: value["needs_you"].as_bool()?,
        stopped: value["stopped"].as_bool()?,
        resumed: value["resumed"].as_bool()?,
        finished: value["finished"].as_bool()?,
        // The last three switches came later: a browser that does not send them keeps them on.
        scheduled: value["scheduled"].as_bool().unwrap_or(true),
        model_problem: value["model_problem"].as_bool().unwrap_or(true),
        messages: value["messages"].as_bool().unwrap_or(true),
    })
}

/// `PATCH /push/devices/{id}`: `{"switches": {…all seven…}}` changes the device's switches;
/// `{"test": true}` sends it a test notification.
async fn change(
    Extension(app): Extension<App>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Api {
    change_in(&Push::live(&app), app.identity.as_deref(), &id, &body).await
}

async fn change_in<S: Sender>(
    push: &Push<'_, S>,
    identity: Option<&Identity>,
    id: &str,
    body: &Value,
) -> Api {
    let (identity, origin) = push.caller(identity).await?;
    let user = identity.user_id();
    let core = push.core();
    if !body["switches"].is_null() {
        let switches = switches(&body["switches"]).ok_or_else(|| bad("Invalid switches"))?;
        if !store::set_switches(&core.app_pool, user, id, switches).await? {
            return Err(refused(StatusCode::NOT_FOUND, NO_DEVICE));
        }
        return Ok(Json(json!({"changed": true})));
    }
    if body["test"] != true {
        return Err(bad("Nothing to change"));
    }
    let device = store::get(&mut *connection(core).await?, id)
        .await?
        .filter(|device| device.user_id == user)
        .ok_or_else(|| refused(StatusCode::NOT_FOUND, NO_DEVICE))?;
    if !device.on {
        return Err(refused(StatusCode::CONFLICT, DEVICE_OFF));
    }
    let at = now();
    // The account's password or sign-in settings changed since this device was turned on or
    // last opened (design check 3): it stops, and comes back when its owner opens the app
    // there again, signed in.
    if device.generation != identity.generation {
        let mut tx = write(core).await?;
        store::end_with_message(&mut tx, &device.id, End::AccountChanged, stamp(at)).await?;
        tx.commit().await.map_err(anyhow::Error::from)?;
        return Err(refused(StatusCode::CONFLICT, ACCOUNT_CHANGED));
    }
    if crate::sender::ended_with_sign_in(push.store, &device, stamp(at)).await? {
        return Err(refused(StatusCode::CONFLICT, DEVICE_OFF));
    }
    if !push
        .attempts
        .hit(format!("push:test:{user}"), PER_HOUR, 3600, at)
        .await
    {
        return Err(refused(StatusCode::TOO_MANY_REQUESTS, TOO_OFTEN));
    }
    let key = keys::current(&core.app_pool, core).await?;
    if device.key_id != key.id() {
        return Err(refused(
            StatusCode::CONFLICT,
            "Open the app on that device first: it needs the new notification key",
        ));
    }
    let to = Subscription::from_sealed(&core.unseal(&device.sealed)?)
        .map_err(|_| refused(StatusCode::CONFLICT, SUBSCRIPTION_GONE))?;
    let navigate = crate::app_address(&origin, None, None);
    let event = format!("device:{id}:test:{at}");
    let title = webagent_configuration::brand::name();
    let message = device_message(
        &title,
        &navigate,
        &event,
        "Test notification: notifications work on this device.",
        true,
    );
    let outcome = deliver(push, &to, &device.id, &key, &origin, &message).await;
    let failed = failure(&outcome);
    let mut conn = connection(core).await?;
    store::record(&mut conn, &device.id, failed, stamp(at)).await?;
    drop(conn);
    match failed {
        None => Ok(Json(json!({"sent": true}))),
        Some("gone") => {
            store::stop(&core.app_pool, &device.address_digest, End::Gone, stamp(at)).await?;
            Err(undelivered("gone"))
        }
        Some(other) => Err(undelivered(other)),
    }
}

/// `DELETE /push/devices/{id}`: remove a device; it never comes back by itself. Works whatever
/// the audience, so nobody is left with a device they cannot stop.
async fn remove(Extension(app): Extension<App>, Path(id): Path<String>) -> Api {
    remove_in(&app.store, app.identity.as_deref(), &id).await
}

async fn remove_in(core: &StoreCore, identity: Option<&Identity>, id: &str) -> Api {
    let identity = person(identity)?;
    if !store::remove(&core.app_pool, identity.user_id(), id, stamp(now())).await? {
        return Err(refused(StatusCode::NOT_FOUND, NO_DEVICE));
    }
    Ok(Json(json!({"removed": true})))
}

/// `POST /push/stop`, without a sign-in: `{"endpoint": the push address, "reason":
/// "signed_out" | "left"}` ends the device at that address and says whether it was on.
/// Knowing the address is the proof; it reveals nothing else and can only silence.
async fn stop(State(app): State<App>, Json(body): Json<Value>) -> Api {
    stop_in(&app.store, &body).await
}

async fn stop_in(core: &StoreCore, body: &Value) -> Api {
    let (url, _) = body["endpoint"]
        .as_str()
        .ok_or(address::INVALID)
        .and_then(address::endpoint)
        .map_err(bad)?;
    let end = match body["reason"].as_str() {
        Some("signed_out") => End::SignedOut,
        None | Some("left") => End::Left,
        Some(_) => return Err(bad("Invalid reason")),
    };
    let digest = address::digest(url.as_str());
    let on = store::stop(&core.app_pool, &digest, end, stamp(now())).await?;
    Ok(Json(json!({"on": on})))
}

/// `POST /admin/push/new-key`: replace the server key after a theft. Devices subscribed with
/// the old key get nothing until the app is opened there again.
async fn new_key(Extension(app): Extension<App>) -> Api {
    new_key_in(&app.store, app.identity.as_deref()).await
}

async fn new_key_in(core: &StoreCore, identity: Option<&Identity>) -> Api {
    if !identity.is_some_and(Identity::admin_power) {
        return Err(refused(StatusCode::FORBIDDEN, "Administrators only"));
    }
    let key = keys::replace(&core.app_pool, core).await?;
    tracing::warn!(key = key.id(), "push: a new notification key was made");
    Ok(Json(json!({"key_id": key.id()})))
}

/// Signed-in routes, merged into the `/api/v3` router before its sign-in layer.
pub fn router() -> Router<App> {
    Router::new()
        .route("/push", get(status))
        .route("/push/devices", post(turn_on))
        .route("/push/device", put(opened))
        .route("/push/devices/{id}", patch(change).delete(remove))
        .route("/staff-requests", get(crate::staff_requests::list))
        .route("/notifications/counts", get(crate::counts::counts))
        .route("/notifications/agents", get(crate::news_routes::list))
        .route("/notifications/fresh", get(crate::news_routes::fresh))
        .route("/notifications/agents/read", post(crate::news_routes::read))
        .route(
            "/notifications/agents/later",
            post(crate::news_routes::later),
        )
        .route(
            "/notifications/choices",
            // Larger than the others: an entry for each agent the person decided about.
            get(crate::news_routes::choices)
                .put(crate::news_routes::save)
                .layer(DefaultBodyLimit::max(MAX_CHOICES)),
        )
        .layer(DefaultBodyLimit::max(MAX_BODY))
}

/// The administrator route, merged into the administrator router before its layer.
pub fn admin_router() -> Router<App> {
    Router::new()
        .route("/admin/push/new-key", post(new_key))
        .layer(DefaultBodyLimit::max(MAX_BODY))
}

/// The stop route, merged into the outer router: no sign-in.
pub fn public_router() -> Router<App> {
    Router::new()
        .route("/api/v3/push/stop", post(stop))
        .layer(DefaultBodyLimit::max(MAX_BODY))
}

#[cfg(test)]
#[path = "routes_tests.rs"]
mod tests;
