//! Harness bridge, common to every bridge provider (Claude, OpenCode, Muse): a model call waits in
//! the shared application store until a paired client fetches it, runs it with the harness its
//! `provider` names, and posts the reply. Any number of clients, and processes of one client, may
//! serve one user's bridge provider (all of their models of it, on one link; a model entry may
//! name the clients that answer it, see `offered_to`): a fetched call is
//! only offered until one process acknowledges it, so a
//! lost poll response returns the call to the queue instead of stranding it.
//! The API (client endpoints) and the loop (calls) are separate processes; both
//! poll the same sealed documents, so a restart simply drops waiting calls.
//! Stop on a call a client already took marks it cancelled; that process's next poll returns its
//! id, and the client interrupts the harness running it.
use crate::*;
use axum::{extract::Query, http::HeaderMap, Extension};
use webagent_configuration::digest;
use webagent_models::settings::{Bridge, Settings};
use webagent_models::{
    model_selection::FailureKind,
    transport::{offline_failure, typed_failure, typed_failure_after, BridgeCall, BridgeQueue},
};

const CALLS: &str = "harness_bridge_call:";
/// The request body of a call, kept apart from its small state document: the loop polls that
/// state every `store_poll_ms` and clients list it on every poll, so neither decodes the body.
const BODIES: &str = "harness_bridge_body:";
const SEEN: &str = "harness_bridge_seen:";
/// `{link, expires}` for one unused pairing code, keyed by the code's digest.
const PAIRINGS: &str = "harness_bridge_pairing:";
/// `{id, name, created, secret, last_seen, instances}` per paired client, under its link.
const CLIENTS: &str = "harness_bridge_client:";
/// `{link, client}` keyed by a client secret's digest: the client endpoints' admission.
const SECRETS: &str = "harness_bridge_secret:";
/// Timers come from the live `models-runtime.json` (`harness_bridge`), read on use.
fn bridge() -> Bridge {
    Settings::live().harness_bridge
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
use webagent_models::transport::bridge_link_id as link_id;

fn recently_seen(seen: Option<u64>, at: u64, b: &Bridge) -> bool {
    seen.is_some_and(|seen| at <= seen + b.client_online_seconds)
}

/// Whether some process polled the link after `since`. A running client always has a poll open,
/// so a timeout with no poll since means no client runs, not that one is busy.
fn polled_since(seen: Option<u64>, since: u64) -> bool {
    seen.is_some_and(|seen| seen > since)
}

/// Whether a process polling this link recently reported that it can fork `provider`'s
/// sessions (`fork` in the link's seen record holds the last report time per provider).
fn forks_recently(seen: &Value, provider: &str, at: u64, b: &Bridge) -> bool {
    recently_seen(seen["fork"][provider].as_u64(), at, b)
}

/// Whether a process polling this link recently reported running `provider`'s harness inside
/// the bridge sandbox (`confined` in the link's seen record, like `fork`). A client in
/// personal-use mode, an older client and Muse never report it.
fn confined_recently(seen: &Value, provider: &str, at: u64, b: &Bridge) -> bool {
    recently_seen(seen["confined"][provider].as_u64(), at, b)
}

/// Bridge hardening (2026-11-24): someone else's chat (a member's, a website visitor's) goes only
/// to a process that runs the call's harness in the sandbox; only the link owner's own chats may
/// reach an unsandboxed one. A call without the mark is not the owner's (fail closed).
fn may_take(call: &Value, confined: &[String]) -> bool {
    call["owner_chat"] == true
        || confined
            .iter()
            .any(|p| call["provider"].as_str() == Some(p.as_str()))
}

/// A call a client is working on or about to: claimed with a live heartbeat (or none yet within
/// the answer window), or offered within its lease. Counted against the link's parallel limit.
fn running(call: &Value, at: u64, b: &Bridge) -> bool {
    let since = |field: &str| call[field].as_u64().unwrap_or(0);
    match call["state"].as_str() {
        Some("offered") => at <= since("offered") + b.offer_lease_seconds,
        Some("claimed") => match call["progress"].as_u64() {
            Some(beat) => at <= beat + b.heartbeat_timeout_seconds,
            None => at <= since("claimed") + b.answer_seconds,
        },
        _ => false,
    }
}

/// Whether the link already runs `max_parallel_calls_per_link` calls (0 = no limit).
fn at_limit(calls: &[Value], at: u64, b: &Bridge) -> bool {
    b.max_parallel_calls_per_link > 0
        && calls.iter().filter(|call| running(call, at, b)).count() as u64
            >= b.max_parallel_calls_per_link
}

/// Whether `client` may take the call: a call naming clients goes only to those.
fn offered_to(call: &Value, client: &str) -> bool {
    call["clients"]
        .as_array()
        .is_none_or(|ids| ids.is_empty() || ids.iter().any(|id| id == client))
}

/// When a client that may take a call last polled: any client of the link, or the newest of
/// the clients the call names.
async fn last_poll(store: &Store, link: &str, clients: &[String]) -> Result<Option<u64>> {
    if clients.is_empty() {
        let seen = store.get(&format!("{SEEN}{link}")).await?;
        return Ok(seen.and_then(|v| v["at"].as_u64()));
    }
    let mut newest = None;
    for client in clients {
        let record = store.get(&format!("{CLIENTS}{link}:{client}")).await?;
        newest = newest.max(record.and_then(|v| v["last_seen"].as_u64()));
    }
    Ok(newest)
}

/// A call no process holds: never fetched, or offered and left unacknowledged past its lease.
fn open(call: &Value, at: u64, b: &Bridge) -> bool {
    match call["state"].as_str() {
        Some("pending") => true,
        Some("offered") => at > call["offered"].as_u64().unwrap_or(0) + b.offer_lease_seconds,
        _ => false,
    }
}

/// A call the loop has already failed or finished with; the API drops these leftovers.
fn stale(call: &Value, at: u64, b: &Bridge) -> bool {
    let since = |field: &str| call[field].as_u64().unwrap_or(0);
    match call["state"].as_str() {
        Some("pending") => at > since("created") + b.unclaimed_call_seconds,
        Some("offered") => at > since("offered") + b.offer_lease_seconds + b.unclaimed_call_seconds,
        // Past the exchange's own deadline, so the waiting run reports "reply timed out", not
        // "offline" after this sweep removed the call under it.
        Some("claimed") => at > since("claimed") + b.answer_seconds + b.unclaimed_call_seconds,
        Some("cancelled") => at > since("cancelled") + b.unclaimed_call_seconds,
        _ => at > since("created") + 2 * b.answer_seconds,
    }
}

/// Short pairing code from an unambiguous alphabet, shown as `XXXX-XXXX`.
fn pairing_code() -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    // Skip the version and variant bytes, which are not random.
    let bytes = Uuid::new_v4().into_bytes();
    let code: String = bytes[..6]
        .iter()
        .chain(&bytes[9..11])
        .map(|b| ALPHABET[usize::from(*b) % ALPHABET.len()] as char)
        .collect();
    format!("{}-{}", &code[..4], &code[4..])
}

/// The code as typed: case, spaces and the dash do not matter.
fn normalize_code(code: &str) -> String {
    code.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

pub(crate) struct Queue(pub(crate) Store);
impl BridgeQueue for Queue {
    fn exchange(
        &self,
        call: BridgeCall,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Value>> + Send + '_>> {
        Box::pin(async move {
            let link = link_id(&call.link);
            let offline =
                || offline_failure("Bridge client offline; start a paired client for this model");
            let seen = self
                .0
                .get(&format!("{SEEN}{link}"))
                .await?
                .unwrap_or(Value::Null);
            let polled = last_poll(&self.0, &link, &call.clients).await?;
            if !recently_seen(polled, now(), &bridge()) {
                return Err(offline());
            }
            // A fork goes only to a client that can make one; without one it fails at once, so
            // the summary falls back to the System model instead of waiting in the queue.
            let provider = json!(call.provider);
            if call.fork
                && !forks_recently(&seen, provider.as_str().unwrap_or(""), now(), &bridge())
            {
                return Err(typed_failure(
                    FailureKind::ModelUnavailable,
                    false,
                    "No bridge client for this model can fork a session",
                ));
            }
            // Someone else's chat needs a sandboxed client; without one it moves to the backup
            // model at once instead of waiting for a client that will never take it.
            if !call.owner_chat
                && !confined_recently(&seen, provider.as_str().unwrap_or(""), now(), &bridge())
            {
                return Err(typed_failure(
                    FailureKind::ModelUnavailable,
                    false,
                    "No sandboxed bridge client is running for this model; a client in \
                     personal-use mode answers only its owner's chats",
                ));
            }
            let id = Uuid::new_v4().to_string();
            let key = format!("{CALLS}{link}:{id}");
            self.0
                .put(&body_key(&key), &json!({"body":call.body}))
                .await?;
            self.0.put(&key, &json!({"id":id,"session":call.session,"provider":call.provider,"fork":call.fork,"owner_chat":call.owner_chat,"clients":call.clients,"state":"pending","created":now()})).await?;
            // Stop usually drops this future rather than firing `call.cancel`; the guard settles
            // the call either way.
            let mut guard = Abandoned {
                store: self.0.clone(),
                key: key.clone(),
                armed: true,
            };
            let mut cancelled = false;
            // No bridge failure reaches WebAgent with a partial response or a tool effect (the
            // harness only records tool calls), so each one is reported as not started.
            let result = async {
                loop {
                    let b = bridge();
                    tokio::select! {
                        _ = call.cancel.cancelled() => {
                            cancelled = true;
                            return Err(typed_failure(FailureKind::Cancelled, false, "Provider request cancelled"));
                        }
                        _ = tokio::time::sleep(Duration::from_millis(b.store_poll_ms)) => {}
                    }
                    let Some(doc) = self.0.get(&key).await? else { return Err(offline()) };
                    // A timed-out step: when it began, and the retryable failure if clients still poll.
                    let since = |field: &str| doc[field].as_u64().unwrap_or(0);
                    // Not picked up because the link is at its parallel limit: wait for a place,
                    // up to busy_wait_seconds, instead of failing as not picked up.
                    let busy = doc["state"] == "pending"
                        && now() > since("created") + b.unclaimed_call_seconds
                        && at_limit(&self.0.list(&format!("{CALLS}{link}:")).await?, now(), &b);
                    if busy && now() <= since("created") + b.busy_wait_seconds {
                        continue;
                    }
                    let lapse = match doc["state"].as_str() {
                        Some("replied") => return Ok(doc["reply"].clone()),
                        Some("failed") => return Err(failure_of(&doc)),
                        Some("pending") if busy =>
                            (since("created"), format!(
                                "Bridge link busy: {} calls already running (max_parallel_calls_per_link)",
                                b.max_parallel_calls_per_link)),
                        Some("pending") if now() > since("created") + b.unclaimed_call_seconds =>
                            (since("created"), "Bridge call not picked up; a client polled since, retrying".to_owned()),
                        Some("offered") if stale(&doc, now(), &b) =>
                            (since("offered"), "Bridge call was never acknowledged by a client".to_owned()),
                        // A heartbeating client must keep beating; one that never beats gets the
                        // whole answer window.
                        Some("claimed") if doc["progress"].as_u64().is_some_and(|beat| now() > beat + b.heartbeat_timeout_seconds) =>
                            (since("progress"), format!(
                                "Bridge client stopped responding (no heartbeat for {} s)", b.heartbeat_timeout_seconds)),
                        // The whole answer window caps a claimed call, heartbeats or not: a client
                        // that beats forever without answering (a stuck harness) cannot hold the run.
                        Some("claimed") if now() > since("claimed") + b.answer_seconds =>
                            return Err(typed_failure(FailureKind::Transient, false, "Bridge reply timed out")),
                        _ => continue,
                    };
                    // No poll since the step began: the clients are gone, so the call moves to
                    // the model's next alias at once instead of retrying into an empty queue.
                    let seen = last_poll(&self.0, &link, &call.clients).await?;
                    return Err(if polled_since(seen, lapse.0) {
                        typed_failure(FailureKind::Transient, false, lapse.1)
                    } else {
                        offline()
                    });
                }
            }.await;
            guard.armed = false;
            if cancelled {
                let _ = settle_cancelled(&self.0, &key).await;
            } else {
                let _ = remove_call(&self.0, &key).await;
            }
            result
        })
    }
}

/// A client-reported failure, kept apart by where it happened: between the harness and its own
/// provider ("Bridge provider …", typed so overload and quota are handled like any provider's),
/// or in the client and harness themselves ("Bridge client failed").
fn failure_of(doc: &Value) -> anyhow::Error {
    let error = doc["error"].as_str().unwrap_or("no detail");
    let retry_after = doc["retry_after"].as_u64();
    if doc["source"] != "upstream" {
        return typed_failure_after(
            FailureKind::Transient,
            false,
            format!("Bridge client failed: {error}"),
            retry_after,
        );
    }
    let (kind, label) = match doc["category"].as_str() {
        Some("overloaded") => (FailureKind::Transient, "overloaded"),
        Some("stalled") => (FailureKind::Transient, "not responding"),
        Some("quota") => (FailureKind::QuotaExhausted, "usage limit reached"),
        Some("auth") => (FailureKind::InvalidCredentials, "authorization failed"),
        _ => (FailureKind::Transient, "error"),
    };
    typed_failure_after(
        kind,
        false,
        format!("Bridge provider {label}: {error}"),
        retry_after,
    )
}

/// The body document belonging to a call key.
fn body_key(call_key: &str) -> String {
    call_key.replacen(CALLS, BODIES, 1)
}

/// Remove a call together with its body.
async fn remove_call(store: &Store, key: &str) -> Result<()> {
    let _ = store.delete(&body_key(key)).await;
    store.delete(key).await
}

/// Settles a stopped call: one a client is running is marked cancelled, so that client's next
/// poll interrupts its harness; any other is removed.
async fn settle_cancelled(store: &Store, key: &str) -> Result<()> {
    match store.get(key).await? {
        Some(mut doc) if doc["state"] == "claimed" => {
            doc["state"] = json!("cancelled");
            doc["cancelled"] = json!(now());
            store.put(key, &doc).await?;
            // The client running it already has the body.
            let _ = store.delete(&body_key(key)).await;
        }
        _ => {
            let _ = remove_call(store, key).await;
        }
    }
    Ok(())
}

/// Settles a call whose waiter was dropped before an outcome, as WebAgent's Stop does.
struct Abandoned {
    store: Store,
    key: String,
    armed: bool,
}

impl Drop for Abandoned {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let (store, key) = (self.store.clone(), std::mem::take(&mut self.key));
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                let _ = settle_cancelled(&store, &key).await;
            });
        }
    }
}

/// One paired client process, admitted by its client secret.
struct Caller {
    link: String,
    client: String,
    instance: String,
    /// Bridge providers whose sessions this process reports it can fork.
    fork: Vec<String>,
    /// Bridge providers whose harness this process reports running inside the bridge sandbox.
    confined: Vec<String>,
}

/// Admit only a paired client's secret; the body names the calling process.
async fn admit(store: &Store, headers: &HeaderMap, input: &Value) -> Result<Caller, ApiError> {
    let unauthorized = |message: &str| ApiError(StatusCode::UNAUTHORIZED, message.into());
    let secret = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .filter(|t| (8..=512).contains(&t.len()))
        .ok_or_else(|| unauthorized("Client secret required; pair this client first"))?;
    let admission = store
        .get(&format!("{SECRETS}{}", digest(secret)))
        .await?
        .ok_or_else(|| unauthorized("Unknown or revoked client; pair this client again"))?;
    let instance = input["instance"]
        .as_str()
        .filter(|id| Uuid::parse_str(id).is_ok())
        .ok_or_else(|| ApiError(StatusCode::BAD_REQUEST, "Instance id required".into()))?;
    let fork = input["fork"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|name| matches!(*name, "claude_bridge" | "opencode_bridge" | "codex_bridge"))
        .map(str::to_owned)
        .collect();
    // Muse answers through a live agent outside any sandbox, so it is never confined.
    let confined = input["confined"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|name| {
            matches!(
                *name,
                "claude_bridge"
                    | "opencode_bridge"
                    | "codex_bridge"
                    | "antigravity_bridge"
                    | "gemini_bridge"
                    | "grok_bridge"
                    | "copilot_bridge"
            )
        })
        .map(str::to_owned)
        .collect();
    Ok(Caller {
        link: admission["link"].as_str().unwrap_or("").to_owned(),
        client: admission["client"].as_str().unwrap_or("").to_owned(),
        instance: instance.to_owned(),
        fork,
        confined,
    })
}

fn call_id(input: &Value) -> Result<&str, ApiError> {
    input["id"]
        .as_str()
        .filter(|id| Uuid::parse_str(id).is_ok())
        .ok_or_else(|| ApiError(StatusCode::BAD_REQUEST, "Call id required".into()))
}

/// Mark the link online and this process running, with the providers it can fork now.
async fn mark_seen(app: &App, caller: &Caller) -> Result<(), ApiError> {
    let at = now();
    let _guard = app.gate.lock().await;
    let seen_key = format!("{SEEN}{}", caller.link);
    let previous = app.store.get(&seen_key).await?.unwrap_or(Value::Null);
    let mut fork = previous["fork"].as_object().cloned().unwrap_or_default();
    for provider in &caller.fork {
        fork.insert(provider.clone(), json!(at));
    }
    let mut confined = previous["confined"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    for provider in &caller.confined {
        confined.insert(provider.clone(), json!(at));
    }
    app.store
        .put(&seen_key, &json!({"at":at,"fork":fork,"confined":confined}))
        .await?;
    let key = format!("{CLIENTS}{}:{}", caller.link, caller.client);
    if let Some(mut client) = app.store.get(&key).await? {
        let mut instances = client["instances"].as_object().cloned().unwrap_or_default();
        let b = bridge();
        instances.retain(|_, seen| recently_seen(seen.as_u64(), at, &b));
        instances.insert(caller.instance.clone(), json!(at));
        client["instances"] = Value::Object(instances);
        client["last_seen"] = json!(at);
        app.store.put(&key, &client).await?;
    }
    Ok(())
}

/// Long-poll for the next open call on this link, optionally for one WebAgent chat. The call is
/// only offered: the process must acknowledge it before running it. `cancelled` lists calls this
/// process took that WebAgent has since stopped; the client interrupts their harnesses.
pub async fn next(
    State(app): State<App>,
    headers: HeaderMap,
    Json(input): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let caller = admit(&app.store, &headers, &input).await?;
    let session = input["session"].as_str();
    let b = bridge();
    let deadline = now() + b.poll_hold_seconds;
    // Each poll lasts under unclaimed_call_seconds, so one mark per poll keeps a running client online.
    // Every response carries the client's live settings.
    let settings = json!(b.client);
    mark_seen(&app, &caller).await?;
    loop {
        // Most polls find nothing to do; only take the API gate when this process could act.
        let actionable = app
            .store
            .list(&format!("{CALLS}{}:", caller.link))
            .await?
            .iter()
            .any(|call| {
                stale(call, now(), &b)
                    || (call["state"] == "cancelled"
                        && call["instance"] == caller.instance.as_str())
                    || (open(call, now(), &b) && offered_to(call, &caller.client))
            });
        if actionable {
            let _guard = app.gate.lock().await;
            let mut cancelled = Vec::new();
            let calls = app.store.list(&format!("{CALLS}{}:", caller.link)).await?;
            // At the link's parallel limit no new call is offered; waiting calls stay queued.
            let full = at_limit(&calls, now(), &b);
            for mut call in calls {
                let key = format!(
                    "{CALLS}{}:{}",
                    caller.link,
                    call["id"].as_str().unwrap_or("")
                );
                if stale(&call, now(), &b) {
                    remove_call(&app.store, &key).await?;
                    continue;
                }
                if call["state"] == "cancelled" && call["instance"] == caller.instance.as_str() {
                    remove_call(&app.store, &key).await?;
                    cancelled.push(call["id"].clone());
                    continue;
                }
                if full
                    || !open(&call, now(), &b)
                    || !offered_to(&call, &caller.client)
                    || !may_take(&call, &caller.confined)
                    || session.is_some_and(|s| call["session"] != s)
                {
                    continue;
                }
                let provider = call["provider"].as_str().unwrap_or("");
                if call["fork"] == true && !caller.fork.iter().any(|p| p == provider) {
                    continue;
                }
                // Calls queued before bodies moved out still carry theirs.
                let body = if call["body"].is_null() {
                    match app.store.get(&body_key(&key)).await? {
                        Some(doc) => doc["body"].clone(),
                        None => {
                            remove_call(&app.store, &key).await?;
                            continue;
                        }
                    }
                } else {
                    call["body"].clone()
                };
                call["state"] = json!("offered");
                call["offered"] = json!(now());
                call["client"] = json!(caller.client);
                call["instance"] = json!(caller.instance);
                app.store.put(&key, &call).await?;
                return Ok(Json(
                    json!({"call":{"id":call["id"],"session":call["session"],"provider":call["provider"],"body":body,"fork":call["fork"] == true,"owner_chat":call["owner_chat"] == true},"cancelled":cancelled,"settings":settings}),
                ));
            }
            if !cancelled.is_empty() {
                return Ok(Json(
                    json!({"call":null,"cancelled":cancelled,"settings":settings}),
                ));
            }
        }
        if now() >= deadline {
            return Ok(Json(json!({"call":null,"settings":settings})));
        }
        tokio::time::sleep(Duration::from_millis(b.store_poll_ms)).await;
    }
}

/// Take an offered call before running it. Only the process it was offered to, within its lease,
/// can take it, so every call runs on exactly one process.
pub async fn ack(
    State(app): State<App>,
    headers: HeaderMap,
    Json(input): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let caller = admit(&app.store, &headers, &input).await?;
    let key = format!("{CALLS}{}:{}", caller.link, call_id(&input)?);
    let _guard = app.gate.lock().await;
    let mut call = app
        .store
        .get(&key)
        .await?
        .filter(|c| {
            c["state"] == "offered"
                && !open(c, now(), &bridge())
                && c["client"] == caller.client.as_str()
                && c["instance"] == caller.instance.as_str()
        })
        .ok_or_else(|| {
            ApiError(
                StatusCode::CONFLICT,
                "Call is no longer offered to this client".into(),
            )
        })?;
    call["state"] = json!("claimed");
    call["claimed"] = json!(now());
    app.store.put(&key, &call).await?;
    Ok(Json(json!({"acknowledged":true})))
}

/// Heartbeat from the process running an acknowledged call. Once a client beats, silence longer
/// than `heartbeat_timeout_seconds` fails the call, so a crashed client is noticed in seconds
/// instead of the whole answer window.
pub async fn progress(
    State(app): State<App>,
    headers: HeaderMap,
    Json(input): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let caller = admit(&app.store, &headers, &input).await?;
    let key = format!("{CALLS}{}:{}", caller.link, call_id(&input)?);
    let _guard = app.gate.lock().await;
    let mut call = app
        .store
        .get(&key)
        .await?
        .filter(|c| {
            c["state"] == "claimed"
                && c["client"] == caller.client.as_str()
                && c["instance"] == caller.instance.as_str()
        })
        .ok_or_else(|| {
            ApiError(
                StatusCode::NOT_FOUND,
                "Call not running on this client".into(),
            )
        })?;
    call["progress"] = json!(now());
    app.store.put(&key, &call).await?;
    Ok(Json(json!({"ok":true})))
}

/// Accept the outcome of an acknowledged call from the process that took it: a chat-completions
/// assistant `message` with optional `usage`, or an `error` when the harness failed. Content is
/// validated by the transport exactly like any provider reply.
pub async fn reply(
    State(app): State<App>,
    headers: HeaderMap,
    Json(input): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let caller = admit(&app.store, &headers, &input).await?;
    let id = call_id(&input)?;
    let error = input["error"].as_str();
    if error.is_none()
        && (!input["message"].is_object()
            || !(input["usage"].is_null() || input["usage"].is_object()))
    {
        return Err(ApiError(
            StatusCode::BAD_REQUEST,
            "Reply needs a message object or an error".into(),
        ));
    }
    let key = format!("{CALLS}{}:{id}", caller.link);
    let _guard = app.gate.lock().await;
    let call = app
        .store
        .get(&key)
        .await?
        .filter(|c| {
            c["state"] == "claimed"
                && c["client"] == caller.client.as_str()
                && c["instance"] == caller.instance.as_str()
        })
        .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "Call not waiting for a reply".into()))?;
    let outcome = match error {
        Some(error) => {
            // The client says whether its harness failed or the harness's own provider did.
            let source = match input["source"].as_str() {
                Some("upstream") => "upstream",
                _ => "harness",
            };
            let category = input["category"]
                .as_str()
                .filter(|c| matches!(*c, "overloaded" | "quota" | "auth" | "stalled" | "upstream"));
            let retry_after = input["retry_after"].as_u64().filter(|s| *s <= 600);
            json!({"state":"failed","error":error.chars().take(300).collect::<String>(),
                "source":source,"category":category,"retry_after":retry_after})
        }
        None => {
            json!({"state":"replied","reply":{"message":input["message"],"usage":input["usage"]}})
        }
    };
    let mut done = outcome;
    done["id"] = json!(id);
    done["session"] = call["session"].clone();
    done["created"] = call["created"].clone();
    app.store.put(&key, &done).await?;
    Ok(Json(json!({"accepted":true})))
}

/// Which link a pairing or client request manages: the caller's own, or with
/// `?scope=catalog` the app catalog's (administrators only). The two never share clients.
#[derive(serde::Deserialize)]
pub struct Scope {
    #[serde(default)]
    scope: Option<String>,
}

/// The link for one bridge provider: the signed-in caller's own, shared by all their models
/// of it, or the catalog's, shared by the catalog's bridge models.
async fn owned_link(
    app: &App,
    identity: &Value,
    provider: &str,
    scope: &Scope,
) -> Result<String, ApiError> {
    let runtime = app.models_runtime();
    let secret = match scope.scope.as_deref() {
        None => {
            webagent_models::api::selection::bridge_link_secret(&runtime, identity, provider).await
        }
        Some("catalog") => {
            webagent_models::api::selection::catalog_bridge_link_secret(
                &runtime, identity, provider,
            )
            .await
        }
        Some(_) => {
            return Err(ApiError(
                StatusCode::BAD_REQUEST,
                "Unknown bridge scope".into(),
            ))
        }
    }
    .map_err(ApiError::from)?;
    Ok(link_id(&secret))
}

/// Issue a one-time code that pairs a new client with the caller's models of this provider.
pub async fn pairing(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(provider): Path<String>,
    Query(scope): Query<Scope>,
) -> Result<Json<Value>, ApiError> {
    let link = owned_link(&app, &identity, &provider, &scope).await?;
    let pairing_seconds = bridge().pairing_code_seconds;
    let code = pairing_code();
    app.store
        .put(
            &format!("{PAIRINGS}{}", digest(&normalize_code(&code))),
            &json!({"link":link,"expires":now() + pairing_seconds}),
        )
        .await?;
    Ok(Json(json!({"code":code,"expires_in":pairing_seconds})))
}

/// The bridge client script, from the released `tools/harness-bridge/`. Public: it holds no
/// secret, and the computer that downloads it pairs with a one-time code afterwards.
pub async fn client_script() -> Result<axum::response::Response, ApiError> {
    use axum::response::IntoResponse;
    let path = webagent_webapp::pages::release_tools_root()
        .join("harness-bridge")
        .join("harness-bridge.py");
    let body = tokio::fs::read(&path)
        .await
        .map_err(|_| ApiError(StatusCode::NOT_FOUND, "Bridge client unavailable".into()))?;
    Ok((
        [
            (
                axum::http::header::CONTENT_TYPE,
                "text/x-python; charset=utf-8",
            ),
            (
                axum::http::header::CONTENT_DISPOSITION,
                "attachment; filename=\"harness-bridge.py\"",
            ),
            (axum::http::header::CACHE_CONTROL, "no-cache"),
        ],
        body,
    )
        .into_response())
}

/// Trade a pairing code for this client's own secret, returned once.
pub async fn pair(
    State(app): State<App>,
    peer: Option<axum::Extension<axum::extract::ConnectInfo<std::net::SocketAddr>>>,
    headers: axum::http::HeaderMap,
    Json(input): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let client = crate::request_limits::client_from(&app, peer.map(|p| p.0 .0), &headers);
    let code = normalize_code(input["code"].as_str().unwrap_or(""));
    let name = input["name"]
        .as_str()
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .unwrap_or("Bridge client");
    if name.chars().count() > 80 || name.chars().any(char::is_control) {
        return Err(ApiError(
            StatusCode::BAD_REQUEST,
            "Client name: up to 80 characters".into(),
        ));
    }
    let invalid = || {
        ApiError(
            StatusCode::UNAUTHORIZED,
            "Pairing code is invalid, used or expired".into(),
        )
    };
    // Wrong codes are capped per client, under a shared ceiling for all clients together.
    let wait = crate::request_limits::pairing_wait(&app, client).await;
    if wait > 0 {
        return Err(ApiError(
            StatusCode::TOO_MANY_REQUESTS,
            format!("Too many wrong pairing codes. Try again in {wait} seconds."),
        ));
    }
    let key = format!("{PAIRINGS}{}", digest(&code));
    let _guard = app.gate.lock().await;
    let Some(pairing) = app.store.get(&key).await? else {
        crate::request_limits::pairing_failed(&app, client).await;
        return Err(invalid());
    };
    // A code works once, even when it has expired.
    app.store.delete(&key).await?;
    if now() > pairing["expires"].as_u64().unwrap_or(0) {
        return Err(invalid());
    }
    let link = pairing["link"].as_str().unwrap_or("");
    let client = Uuid::new_v4().to_string();
    let secret = format!("hbc_{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
    let secret_key = digest(&secret);
    app.store
        .put(
            &format!("{SECRETS}{secret_key}"),
            &json!({"link":link,"client":client}),
        )
        .await?;
    app.store
        .put(
            &format!("{CLIENTS}{link}:{client}"),
            &json!({"id":client,"name":name,"created":now(),"secret":secret_key,"last_seen":null,"instances":{}}),
        )
        .await?;
    Ok(Json(json!({"client_id":client,"secret":secret})))
}

/// The clients paired with this provider, with when each last polled and how many of its
/// processes are running.
pub async fn clients(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(provider): Path<String>,
    Query(scope): Query<Scope>,
) -> Result<Json<Value>, ApiError> {
    let link = owned_link(&app, &identity, &provider, &scope).await?;
    let at = now();
    let b = bridge();
    let clients: Vec<Value> = app
        .store
        .list(&format!("{CLIENTS}{link}:"))
        .await?
        .into_iter()
        .map(|c| {
            let running = c["instances"]
                .as_object()
                .map_or(0, |i| i.values().filter(|seen| recently_seen(seen.as_u64(), at, &b)).count());
            json!({"id":c["id"],"name":c["name"],"created":c["created"],"last_seen":c["last_seen"],"processes":running})
        })
        .collect();
    Ok(Json(json!({"clients":clients})))
}

/// Revoke one paired client. Calls it holds return to the queue for the other clients.
pub async fn revoke(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path((provider, client)): Path<(String, String)>,
    Query(scope): Query<Scope>,
) -> Result<Json<Value>, ApiError> {
    let link = owned_link(&app, &identity, &provider, &scope).await?;
    let key = format!("{CLIENTS}{link}:{client}");
    let _guard = app.gate.lock().await;
    let record = app
        .store
        .get(&key)
        .await?
        .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "Client not found".into()))?;
    app.store
        .delete(&format!(
            "{SECRETS}{}",
            record["secret"].as_str().unwrap_or("")
        ))
        .await?;
    app.store.delete(&key).await?;
    for mut call in app.store.list(&format!("{CALLS}{link}:")).await? {
        if call["client"] == client.as_str()
            && matches!(call["state"].as_str(), Some("offered" | "claimed"))
        {
            let call_key = format!("{CALLS}{link}:{}", call["id"].as_str().unwrap_or(""));
            call["state"] = json!("pending");
            call["created"] = json!(now());
            app.store.put(&call_key, &call).await?;
        }
    }
    Ok(Json(json!({"revoked":true})))
}

#[cfg(test)]
mod body_tests {
    use super::*;
    use webagent_models::provider::ProviderId;

    #[tokio::test]
    async fn polled_call_state_carries_no_body_and_both_documents_go_with_the_call() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let store = app.store.clone();
        let link = link_id("fixture-link-value");
        store
            .put(&format!("{SEEN}{link}"), &json!({"at":now()}))
            .await
            .unwrap();
        let waiter = tokio::spawn({
            let store = store.clone();
            async move {
                Queue(store)
                    .exchange(BridgeCall {
                        link: "fixture-link-value".into(),
                        clients: Vec::new(),
                        session: "session".into(),
                        provider: ProviderId::MuseBridge,
                        body: json!({"messages":[{"role":"user","content":"large request"}]}),
                        fork: false,
                        owner_chat: true,
                        cancel: tokio_util::sync::CancellationToken::new(),
                    })
                    .await
            }
        });
        let prefix = format!("{CALLS}{link}:");
        let call = loop {
            if let Some(call) = store.list(&prefix).await.unwrap().pop() {
                break call;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        };
        let key = format!("{prefix}{}", call["id"].as_str().unwrap());
        assert!(call.get("body").is_none());
        assert_eq!(
            store.get(&body_key(&key)).await.unwrap().unwrap()["body"]["messages"][0]["content"],
            "large request"
        );
        let mut replied = call.clone();
        replied["state"] = json!("replied");
        replied["reply"] = json!({"message":{"role":"assistant","content":"OK"}});
        store.put(&key, &replied).await.unwrap();
        let reply = waiter.await.unwrap().unwrap();
        assert_eq!(reply["message"]["content"], "OK");
        assert!(store.get(&key).await.unwrap().is_none());
        assert!(store.get(&body_key(&key)).await.unwrap().is_none());
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn link_ids_are_stable_digests() {
        let id = super::link_id("fixture-link-value");
        assert!(!id.contains("fixture"));
        assert_eq!(id, super::link_id("fixture-link-value"));
        assert_ne!(id, super::link_id("fixture-link-other"));
    }

    #[test]
    fn a_call_naming_clients_is_offered_only_to_them() {
        assert!(super::offered_to(&json!({}), "a"));
        assert!(super::offered_to(&json!({"clients":[]}), "a"));
        assert!(super::offered_to(&json!({"clients":["a","b"]}), "a"));
        assert!(!super::offered_to(&json!({"clients":["b"]}), "a"));
    }

    #[test]
    fn a_lapsed_call_is_retryable_only_when_a_client_polled_since() {
        assert!(super::polled_since(Some(1001), 1000));
        assert!(!super::polled_since(Some(1000), 1000));
        assert!(!super::polled_since(None, 1000));
    }

    #[test]
    fn a_link_is_online_only_while_recently_seen() {
        let b = webagent_models::settings::Settings::default().harness_bridge;
        assert!(super::recently_seen(
            Some(1000),
            1000 + b.client_online_seconds,
            &b
        ));
        assert!(!super::recently_seen(
            Some(1000),
            1001 + b.client_online_seconds,
            &b
        ));
        assert!(!super::recently_seen(None, 1000, &b));
    }

    /// A fork goes only where a polling process reported fork support for that provider lately.
    #[test]
    fn fork_support_is_per_provider_and_expires() {
        let b = webagent_models::settings::Settings::default().harness_bridge;
        let seen = json!({"at":1000,"fork":{"claude_bridge":1000}});
        assert!(super::forks_recently(&seen, "claude_bridge", 1000, &b));
        assert!(!super::forks_recently(&seen, "opencode_bridge", 1000, &b));
        assert!(!super::forks_recently(
            &seen,
            "claude_bridge",
            1001 + b.client_online_seconds,
            &b
        ));
        assert!(!super::forks_recently(
            &json!({"at":1000}),
            "claude_bridge",
            1000,
            &b
        ));
    }

    /// An offered call is held only for its lease; then any process may take it again.
    #[test]
    fn offered_calls_return_to_the_queue_after_their_lease() {
        let b = webagent_models::settings::Settings::default().harness_bridge;
        let offered = json!({"state":"offered","offered":1000,"created":990});
        assert!(!super::open(&offered, 1000 + b.offer_lease_seconds, &b));
        assert!(super::open(&offered, 1001 + b.offer_lease_seconds, &b));
        assert!(super::open(
            &json!({"state":"pending","created":1000}),
            1000,
            &b
        ));
        assert!(!super::open(
            &json!({"state":"claimed","claimed":1000}),
            99_999,
            &b
        ));
        assert!(!super::stale(
            &offered,
            1000 + b.offer_lease_seconds + b.unclaimed_call_seconds,
            &b
        ));
        assert!(super::stale(
            &offered,
            1001 + b.offer_lease_seconds + b.unclaimed_call_seconds,
            &b
        ));
    }

    /// A stopped call is never offered again and is dropped soon if its client never polls.
    #[test]
    fn cancelled_calls_are_closed_and_expire() {
        let b = webagent_models::settings::Settings::default().harness_bridge;
        let cancelled = json!({"state":"cancelled","cancelled":1000,"created":900});
        assert!(!super::open(&cancelled, 99_999, &b));
        assert!(!super::stale(
            &cancelled,
            1000 + b.unclaimed_call_seconds,
            &b
        ));
        assert!(super::stale(
            &cancelled,
            1001 + b.unclaimed_call_seconds,
            &b
        ));
    }

    /// Upstream overload, quota and auth stay distinct from a failing client, with the wait kept.
    #[test]
    fn client_failures_keep_their_source() {
        use webagent_models::transport::ProviderFailure;
        let kind = |doc: serde_json::Value| {
            let error = super::failure_of(&doc);
            let failure = error.downcast_ref::<ProviderFailure>().unwrap();
            (failure.kind, failure.retry_after, error.to_string())
        };
        let (k, wait, text) = kind(
            json!({"error":"[overloaded] busy","source":"upstream","category":"overloaded","retry_after":30}),
        );
        assert_eq!((k, wait), (super::FailureKind::Transient, Some(30)));
        assert!(text.starts_with("Bridge provider overloaded"));
        assert_eq!(
            kind(json!({"error":"funds","source":"upstream","category":"quota"})).0,
            super::FailureKind::QuotaExhausted
        );
        assert_eq!(
            kind(json!({"error":"key","source":"upstream","category":"auth"})).0,
            super::FailureKind::InvalidCredentials
        );
        assert!(kind(json!({"error":"crash"}))
            .2
            .starts_with("Bridge client failed"));
    }

    /// Bridge hardening: another person's chat goes only to a process that reported the sandbox
    /// for the call's provider; the owner's own chat may go to any process of the link.
    #[test]
    fn only_owner_chats_reach_an_unsandboxed_client() {
        let sandboxed = vec!["codex_bridge".to_owned()];
        let visitor = json!({"provider":"codex_bridge","owner_chat":false});
        let unmarked = json!({"provider":"codex_bridge"});
        let owner = json!({"provider":"codex_bridge","owner_chat":true});
        assert!(super::may_take(&visitor, &sandboxed));
        assert!(!super::may_take(&visitor, &[]));
        assert!(!super::may_take(&unmarked, &[]));
        assert!(super::may_take(&owner, &[]));
        // Sandboxed for another provider only: still refused.
        assert!(!super::may_take(&visitor, &["opencode_bridge".to_owned()]));
        let b = webagent_models::settings::Settings::default().harness_bridge;
        let seen = json!({"at":1000,"confined":{"codex_bridge":1000}});
        assert!(super::confined_recently(&seen, "codex_bridge", 1000, &b));
        assert!(!super::confined_recently(
            &seen,
            "antigravity_bridge",
            1000,
            &b
        ));
        assert!(!super::confined_recently(
            &seen,
            "codex_bridge",
            1001 + b.client_online_seconds,
            &b
        ));
        assert!(!super::confined_recently(
            &json!({"at":1000}),
            "codex_bridge",
            1000,
            &b
        ));
    }

    /// The parallel limit counts offered calls within their lease and claimed calls with a live
    /// heartbeat; 0 means no limit.
    #[test]
    fn the_parallel_limit_counts_only_live_calls() {
        let mut b = webagent_models::settings::Settings::default().harness_bridge;
        b.max_parallel_calls_per_link = 2;
        let at = 10_000;
        let live = json!({"state":"claimed","claimed":at - 50,"progress":at - 1});
        let silent = json!({"state":"claimed","claimed":at - 50,"progress":at - 1 - b.heartbeat_timeout_seconds});
        let offered = json!({"state":"offered","offered":at});
        let pending = json!({"state":"pending","created":at});
        assert!(!super::at_limit(
            &[live.clone(), silent.clone(), pending.clone()],
            at,
            &b
        ));
        assert!(super::at_limit(
            &[live.clone(), offered.clone(), pending],
            at,
            &b
        ));
        b.max_parallel_calls_per_link = 0;
        assert!(!super::at_limit(&[live, offered], at, &b));
    }

    /// The sweep leaves a claimed call until after the exchange's own answer deadline, so the run
    /// reports "reply timed out" rather than "offline".
    #[test]
    fn claimed_calls_outlive_the_answer_deadline() {
        let b = webagent_models::settings::Settings::default().harness_bridge;
        let claimed = json!({"state":"claimed","claimed":1000,"progress":1000 + b.answer_seconds});
        assert!(!super::stale(&claimed, 1001 + b.answer_seconds, &b));
        assert!(super::stale(
            &claimed,
            1001 + b.answer_seconds + b.unclaimed_call_seconds,
            &b
        ));
    }

    #[test]
    fn pairing_codes_are_short_and_typed_loosely() {
        let code = super::pairing_code();
        assert_eq!(code.len(), 9);
        assert_eq!(&code[4..5], "-");
        assert_eq!(
            super::normalize_code(&code.to_lowercase().replace('-', " ")),
            code.replace('-', "")
        );
        assert_ne!(super::pairing_code(), code);
    }
}
