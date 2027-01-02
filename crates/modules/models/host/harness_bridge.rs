//! Harness bridge, common to every bridge provider (Claude, OpenCode, Kilo, Freebuff and others):
//! a model call waits in the bridge database (`db/bridge.db`) until a paired client fetches it, runs it with the
//! harness its `provider` names, and posts the reply. Each owner (an account, or the Model
//! Catalog) has one link for every bridge provider; any number of clients, and processes of one
//! client, may serve it. A client reports its routes (harness set-ups, each with a provider, a
//! sandbox state and an optional agent list) on every poll; a call goes only to a process
//! reporting a route that may answer it (see `route_for`). A fetched call is only offered until
//! one process acknowledges it, so a lost poll response returns the call to the queue.
//! The API (client endpoints) and the loop (calls) are separate processes; both read the same
//! sealed documents and wake on the database's call revision counter instead of re-reading them.
//! Stop on a call a client already took marks it cancelled; that process's next poll returns its
//! id, and the client interrupts the harness running it. The client may then send the text the
//! harness had written as a `late` reply, which the run shows the user (never the model).
use crate::model_selection::ModelSelectionStoreExt;
use crate::store::StoreRootExt;
use crate::*;
use axum::{extract::Query, http::HeaderMap, Extension};
#[cfg(test)]
use webagent_access_host_storage::AccessRepositoryStore;
use webagent_configuration::digest;
use webagent_models::settings::{Bridge, Settings};
use webagent_models::{
    model_selection::FailureKind,
    transport::{
        offline_failure, quota_failure_until, typed_failure, typed_failure_after, BridgeCall,
        BridgeQueue,
    },
};

// Document keys in bridge.db. Every value is sealed with the master codec.
const CALLS: &str = "call:";
/// The request body of a call, kept apart from its small state document: waiting sides and
/// clients read that state, so neither decodes the body.
const BODIES: &str = "body:";
/// Per link: when a process last polled, and per provider when one reported fork support, the
/// sandbox (`confined`) or an acknowledged unsandboxed route (`open`).
const SEEN: &str = "seen:";
/// `{link, expires}` for one unused pairing code, keyed by the code's digest.
const PAIRINGS: &str = "pairing:";
/// `{id, name, created, secret, last_seen, instances, routes}` per paired client, under its link.
const CLIENTS: &str = "client:";
/// `{link, client}` keyed by a client secret's digest: the client endpoints' admission.
const SECRETS: &str = "secret:";
/// `{user}` per link: whose link it is (null for the Model Catalog's). Only an administrator's or
/// the catalog's clients may set the model facts every agent uses.
const OWNERS: &str = "owner:";
/// Most routes one client process may report.
const MAX_ROUTES: usize = 32;
/// Most agents one route may list.
const MAX_ROUTE_AGENTS: usize = 64;
/// Most models one route may report.
const MAX_ROUTE_MODELS: usize = 512;
/// A waiting side re-reads documents at least this often even when the revision did not move:
/// leases and timeouts lapse without a write.
const REREAD_MS: u128 = 1000;
/// How long a queued call outlasts a busy bridge database before it fails (#537).
const BUSY_DATABASE: Duration = Duration::from_millis(if cfg!(test) { 1000 } else { 180_000 });
/// The pause between tries at a busy bridge database.
const BUSY_PAUSE: Duration = Duration::from_millis(if cfg!(test) { 5 } else { 1000 });

/// Bridge records live in their own database, off app.db: the queue changes on every call and
/// poll. One pool per state root (tests open several roots in one process).
static DBS: std::sync::LazyLock<tokio::sync::Mutex<HashMap<std::path::PathBuf, sqlx::SqlitePool>>> =
    std::sync::LazyLock::new(Default::default);

/// `docs` as in every database, plus a counter every write to a call document moves (by trigger),
/// so a waiting side reads one small integer per tick instead of decoding the calls.
const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS call_revision(id INTEGER PRIMARY KEY CHECK(id=1), n INTEGER NOT NULL);
INSERT OR IGNORE INTO call_revision(id,n) VALUES(1,0);
CREATE TRIGGER IF NOT EXISTS call_revision_insert AFTER INSERT ON docs WHEN NEW.key GLOB 'call:*'
  BEGIN UPDATE call_revision SET n=n+1 WHERE id=1; END;
CREATE TRIGGER IF NOT EXISTS call_revision_update AFTER UPDATE ON docs WHEN NEW.key GLOB 'call:*'
  BEGIN UPDATE call_revision SET n=n+1 WHERE id=1; END;
CREATE TRIGGER IF NOT EXISTS call_revision_delete AFTER DELETE ON docs WHEN OLD.key GLOB 'call:*'
  BEGIN UPDATE call_revision SET n=n+1 WHERE id=1; END;
";

/// The bridge database: sealed documents keyed like `call:<link>:<id>`.
#[derive(Clone)]
pub(crate) struct Db {
    pool: sqlx::SqlitePool,
    codec: webagent_storage::codec::Codec,
}

impl Db {
    pub(crate) async fn open(store: &Store) -> Result<Self> {
        let path = store.root.join("db/bridge.db");
        let mut dbs = DBS.lock().await;
        let pool = match dbs.get(&path) {
            Some(pool) => pool.clone(),
            None => {
                let pool = webagent_storage::pool::open_pool(&path, false, false).await?;
                sqlx::raw_sql(SCHEMA).execute(&pool).await?;
                dbs.insert(path, pool.clone());
                pool
            }
        };
        Ok(Self {
            pool,
            codec: store.codec.clone(),
        })
    }

    async fn get(&self, key: &str) -> Result<Option<Value>> {
        let row: Option<(Vec<u8>,)> = sqlx::query_as("SELECT value FROM docs WHERE key=?")
            .bind(key)
            .fetch_optional(&self.pool)
            .await?;
        row.map(|(value,)| self.codec.unseal(&value)).transpose()
    }

    async fn put(&self, key: &str, value: &Value) -> Result<()> {
        sqlx::query("INSERT INTO docs(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value")
            .bind(key)
            .bind(self.codec.seal(value)?)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    async fn delete(&self, key: &str) -> Result<()> {
        sqlx::query("DELETE FROM docs WHERE key=?")
            .bind(key)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Every document whose key starts with `prefix` (keys hold only ids, digests and `:`).
    async fn list(&self, prefix: &str) -> Result<Vec<Value>> {
        let rows: Vec<(Vec<u8>,)> =
            sqlx::query_as("SELECT value FROM docs WHERE substr(key,1,length(?1))=?1 ORDER BY key")
                .bind(prefix)
                .fetch_all(&self.pool)
                .await?;
        rows.iter()
            .map(|(value,)| self.codec.unseal(value))
            .collect()
    }

    /// The call revision: moves on every write to any call document.
    async fn revision(&self) -> Result<i64> {
        Ok(sqlx::query_scalar("SELECT n FROM call_revision WHERE id=1")
            .fetch_one(&self.pool)
            .await?)
    }
}

/// Repeats one bridge database step of a call while the database is busy, once a second, for up
/// to [`BUSY_DATABASE`]. Only for a read, or a write that stores the same document again: a busy
/// database refused the step whole, so repeating it does nothing twice.
async fn patient<T, F: std::future::Future<Output = Result<T>>>(
    mut step: impl FnMut() -> F,
) -> Result<T> {
    let started = std::time::Instant::now();
    loop {
        match step().await {
            Err(error)
                if webagent_storage::fault::busy(&error) && started.elapsed() < BUSY_DATABASE =>
            {
                tokio::time::sleep(BUSY_PAUSE).await;
            }
            settled => return settled,
        }
    }
}

/// A bridge database shortage as one waiting call meets it, for the reads of its wait loop.
#[derive(Default)]
struct Shortage {
    /// The first and the latest busy answer of the current shortage.
    seen: Option<(std::time::Instant, std::time::Instant)>,
}

impl Shortage {
    /// A read's answer; None while the database is busy, which says nothing about the call: the
    /// client goes on working. Fails once a shortage has lasted [`BUSY_DATABASE`].
    fn tolerate<T>(&mut self, read: Result<T>, grace: Duration) -> Result<Option<T>> {
        let error = match read {
            Ok(value) => return Ok(Some(value)),
            Err(error) if webagent_storage::fault::busy(&error) => error,
            Err(error) => return Err(error),
        };
        let now = std::time::Instant::now();
        let first = match self.seen {
            Some((first, _)) if self.recent(grace) => first,
            _ => now,
        };
        self.seen = Some((first, now));
        if first.elapsed() < BUSY_DATABASE {
            Ok(None)
        } else {
            Err(error)
        }
    }

    /// Whether the database was busy less than `grace` ago. The client's polls and heartbeats go
    /// to the same database, so an old one is no sign yet that the client is gone.
    fn recent(&self, grace: Duration) -> bool {
        self.seen.is_some_and(|(_, last)| last.elapsed() < grace)
    }
}

/// How long after a shortage a silent client is not judged: its next beat may still be waiting
/// for a connection (up to 30 s) before it is late.
fn shortage_grace(b: &Bridge) -> Duration {
    Duration::from_secs(b.heartbeat_timeout_seconds.max(b.unclaimed_call_seconds) + 30)
}

/// Whether a call's outcome does not depend on hearing from its client: it is answered, or its
/// whole answer time is over.
fn settled(call: &Value, at: u64, b: &Bridge) -> bool {
    match call["state"].as_str() {
        Some("replied" | "failed") => true,
        Some("claimed") => at > call["claimed"].as_u64().unwrap_or(0) + b.answer_seconds,
        _ => false,
    }
}

/// Waits one `store_poll_ms` tick, then reports whether the waiting side should re-read its
/// documents: the call revision moved, or `REREAD_MS` passed since `read_at`.
async fn tick(
    db: &Db,
    seen_revision: &mut i64,
    read_at: &mut std::time::Instant,
    b: &Bridge,
) -> Result<bool> {
    tokio::time::sleep(Duration::from_millis(b.store_poll_ms)).await;
    let revision = db.revision().await?;
    if revision != *seen_revision || read_at.elapsed().as_millis() >= REREAD_MS {
        *seen_revision = revision;
        *read_at = std::time::Instant::now();
        return Ok(true);
    }
    Ok(false)
}

/// Retention: drops calls nobody waits for any more and expired pairing codes, across every
/// link, at most once per `unclaimed_call_seconds` per process. Answered and stopped calls are
/// removed by their waiter; this catches the ones a crashed process left.
async fn sweep(db: &Db, b: &Bridge) -> Result<()> {
    static LAST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let at = now();
    let last = LAST.load(std::sync::atomic::Ordering::Relaxed);
    if at < last + b.unclaimed_call_seconds
        || LAST
            .compare_exchange(
                last,
                at,
                std::sync::atomic::Ordering::Relaxed,
                std::sync::atomic::Ordering::Relaxed,
            )
            .is_err()
    {
        return Ok(());
    }
    sweep_now(db, at, b).await
}

async fn sweep_now(db: &Db, at: u64, b: &Bridge) -> Result<()> {
    for call in db.list(CALLS).await? {
        if stale(&call, at, b) {
            if let (Some(link), Some(id)) = (call["link"].as_str(), call["id"].as_str()) {
                remove_call(db, &format!("{CALLS}{link}:{id}")).await?;
            }
        }
    }
    let rows: Vec<(String, Vec<u8>)> =
        sqlx::query_as("SELECT key,value FROM docs WHERE substr(key,1,length(?1))=?1")
            .bind(PAIRINGS)
            .fetch_all(&db.pool)
            .await?;
    for (key, value) in rows {
        let expired = db
            .codec
            .unseal(&value)
            .map_or(true, |p| at > p["expires"].as_u64().unwrap_or(0));
        if expired {
            db.delete(&key).await?;
        }
    }
    // Bodies whose call is gone (a crash between the two deletes).
    sqlx::query(
        "DELETE FROM docs WHERE substr(key,1,5)='body:' AND NOT EXISTS
           (SELECT 1 FROM docs c WHERE c.key='call:'||substr(docs.key,6))",
    )
    .execute(&db.pool)
    .await?;
    Ok(())
}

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
/// so a timeout with no poll since means no client runs, not that one is busy. Polls are saved
/// at most every `heartbeat_write_seconds`, so a poll saved that long before still counts.
fn polled_since(seen: Option<u64>, since: u64, b: &Bridge) -> bool {
    seen.is_some_and(|seen| seen + b.heartbeat_write_seconds > since)
}

/// Whether a process polling this link recently reported that it can fork `provider`'s
/// sessions (`fork` in the link's seen record holds the last report time per provider).
fn forks_recently(seen: &Value, provider: &str, at: u64, b: &Bridge) -> bool {
    recently_seen(seen["fork"][provider].as_u64(), at, b)
}

/// Whether a process polling this link recently reported running `provider`'s harness inside
/// the bridge sandbox (`confined` in the link's seen record, like `fork`). A client in
/// personal-use mode and an older client never report it.
fn confined_recently(seen: &Value, provider: &str, at: u64, b: &Bridge) -> bool {
    recently_seen(seen["confined"][provider].as_u64(), at, b)
}

/// Whether a process polling this link recently reported a route of `provider` whose owner
/// acknowledged it runs without the sandbox (`open` in the seen record, like `confined`).
fn open_recently(seen: &Value, provider: &str, at: u64, b: &Bridge) -> bool {
    recently_seen(seen["open"][provider].as_u64(), at, b)
}

/// One route a client process reports: a harness set-up of its `routes.json`.
#[derive(Clone, Debug, PartialEq)]
struct Route {
    id: String,
    provider: String,
    /// "on" or "off-acknowledged".
    sandbox: String,
    /// Agents the route answers; empty = every agent.
    agents: Vec<String>,
    /// Model ids the route's harness offers; empty when it reported none (older client).
    models: Vec<String>,
    /// The limits, effort levels and input kinds the harness gave for those models.
    facts: Vec<webagent_models::providers::Model>,
}

impl Route {
    fn json(&self) -> Value {
        json!({"id":self.id,"provider":self.provider,"sandbox":self.sandbox,"agents":self.agents,
            "models":self.models})
    }
}

/// Bridge hardening (2026-11-24): someone else's chat (a member's, a website visitor's) goes only
/// to a process that runs the call's harness in the sandbox, or (user decision 2026-12-04)
/// through a route whose owner acknowledged it runs unsandboxed; only the link owner's own chats
/// may reach any other. A call without the mark is not the owner's (fail closed). `route` is
/// None for a process that reports no routes (an older client).
fn may_take(call: &Value, route: Option<&Route>, confined: &[String]) -> bool {
    let provider = call["provider"].as_str().unwrap_or("");
    let sandboxed = confined.iter().any(|p| p == provider);
    call["owner_chat"] == true
        || match route {
            Some(route) => {
                route.sandbox == "off-acknowledged" || (route.sandbox == "on" && sandboxed)
            }
            None => sandboxed,
        }
}

/// Which of a process's routes answers `call`: `Some(Some(id))` the route, `Some(None)` a
/// process without routes answering a call that names none, `None` this process may not take
/// it. A route answers only its own provider, only the route the call names (a call naming none
/// takes any route of its provider) and, when it lists agents, only those agents.
fn route_for(call: &Value, routes: &[Route], confined: &[String]) -> Option<Option<String>> {
    let named = call["route"].as_str();
    if routes.is_empty() {
        return (named.is_none() && may_take(call, None, confined)).then_some(None);
    }
    let agent = call["agent_id"].as_str().unwrap_or("");
    routes
        .iter()
        .find(|r| {
            call["provider"].as_str() == Some(r.provider.as_str())
                && named.is_none_or(|n| n == r.id)
                && (r.agents.is_empty() || r.agents.iter().any(|a| a == agent))
                && may_take(call, Some(r), confined)
        })
        .map(|r| Some(r.id.clone()))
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
async fn last_poll(db: &Db, link: &str, clients: &[String]) -> Result<Option<u64>> {
    if clients.is_empty() {
        let seen = db.get(&format!("{SEEN}{link}")).await?;
        return Ok(seen.and_then(|v| v["at"].as_u64()));
    }
    let mut newest = None;
    for client in clients {
        let record = db.get(&format!("{CLIENTS}{link}:{client}")).await?;
        newest = newest.max(record.and_then(|v| v["last_seen"].as_u64()));
    }
    Ok(newest)
}

/// Why no client can take this call right now, for the run's error and its retry rows: the
/// model may be pinned to named clients that are not connected, or no paired client of the
/// link offers the call's route. The message names the fix, not just the symptom.
async fn offline_failure_detail(db: &Db, link: &str, call: &BridgeCall) -> String {
    if call.clients.is_empty() {
        return offline_failure_message(&[], call.route.as_deref());
    }
    let mut names = Vec::with_capacity(call.clients.len());
    for client in &call.clients {
        let name = db
            .get(&format!("{CLIENTS}{link}:{client}"))
            .await
            .ok()
            .flatten()
            .and_then(|record| {
                record["name"]
                    .as_str()
                    .map(str::to_owned)
                    .filter(|name| !name.is_empty())
            })
            .unwrap_or_else(|| client.clone());
        names.push(name);
    }
    offline_failure_message(&names, call.route.as_deref())
}

/// The offline failure's text: `names` are the paired clients the model is pinned to (empty
/// when any client of the link may take the call), `route` the route they must offer.
fn offline_failure_message(names: &[String], route: Option<&str>) -> String {
    if names.is_empty() {
        let route = route
            .map(|route| format!(" with route '{route}'"))
            .unwrap_or_default();
        return format!(
            "Bridge client offline: no paired client{route} for this model is connected. \
             Start a paired client for this model"
        );
    }
    let listed = names.join(", ");
    let plural = if names.len() == 1 { "is" } else { "are" };
    format!(
        "Bridge client offline: this model is pinned to {listed}, which {plural} not \
         connected. Start the pinned client, or clear the pin on the Models page so another \
         paired client can take this model"
    )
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
        Some("cancelled" | "interrupted" | "late") => {
            at > since("cancelled") + b.unclaimed_call_seconds
        }
        _ => at > since("created") + 2 * b.answer_seconds,
    }
}

/// Whether a claimed call has stopped beating: its last progress report, or the claim itself
/// until the first report arrives. The client beats every few seconds, so a claim with no beat
/// at all is a client that lost its first report (it raced the ack) or died, not a slow harness.
fn claim_stalled(call: &Value, at: u64, heartbeat_timeout: u64) -> bool {
    // A claimed document always carries its claim time in a live system; a missing
    // timestamp is a dead call, so it counts as stalled at once rather than waiting.
    match (call["progress"].as_u64(), call["claimed"].as_u64()) {
        (Some(beat), _) | (None, Some(beat)) => at > beat + heartbeat_timeout,
        (None, None) => true,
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
            let db = patient(|| Db::open(&self.0)).await?;
            let link = link_id(&call.link);
            let seen_key = format!("{SEEN}{link}");
            let seen = patient(|| db.get(&seen_key)).await?.unwrap_or(Value::Null);
            let polled = patient(|| last_poll(&db, &link, &call.clients)).await?;
            if !recently_seen(polled, now(), &bridge()) {
                return Err(offline_failure(
                    offline_failure_detail(&db, &link, &call).await,
                ));
            }
            // A fork goes only to a client that can make one; without one it fails at once, so
            // the summary falls back to the Compaction model instead of waiting in the queue.
            let provider = json!(call.provider);
            let provider = provider.as_str().unwrap_or("");
            if call.fork && !forks_recently(&seen, provider, now(), &bridge()) {
                return Err(typed_failure(
                    FailureKind::ModelUnavailable,
                    false,
                    "No bridge client for this model can fork a session",
                ));
            }
            // Someone else's chat needs a sandboxed (or acknowledged unsandboxed) route; without
            // one it moves to the backup model at once instead of waiting for a client that will
            // never take it.
            if !call.owner_chat
                && !confined_recently(&seen, provider, now(), &bridge())
                && !open_recently(&seen, provider, now(), &bridge())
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
            // Stop usually drops this future rather than firing `call.cancel`; the guard settles
            // the call either way, from its first write on.
            let mut guard = Abandoned {
                db: db.clone(),
                key: key.clone(),
                armed: true,
            };
            let (body, body_at) = (json!({"body":call.body}), body_key(&key));
            patient(|| db.put(&body_at, &body)).await?;
            let mut pending = json!({"id":id,"link":link,"session":call.session,"provider":provider,
                "route":call.route,"agent_id":call.agent_id,"fork":call.fork,
                "owner_chat":call.owner_chat,"clients":call.clients,
                "state":"pending","created":now()});
            // Once stored, a client may take the call, so only a refused write is repeated.
            patient(|| {
                pending["created"] = json!(now());
                let (db, key, pending) = (&db, &key, pending.clone());
                async move { db.put(key, &pending).await }
            })
            .await?;
            let calls = format!("{CALLS}{link}:");
            let mut cancelled = false;
            let mut seen_revision = patient(|| db.revision()).await?;
            let mut read_at = std::time::Instant::now();
            let mut shortage = Shortage::default();
            // No bridge failure reaches WebAgent with a partial response or a tool effect (the
            // harness only records tool calls), so each one is reported as not started.
            let result = async {
                loop {
                    let b = bridge();
                    let grace = shortage_grace(&b);
                    let changed = tokio::select! {
                        _ = call.cancel.cancelled() => {
                            cancelled = true;
                            return Err(typed_failure(FailureKind::Cancelled, false, "Provider request cancelled"));
                        }
                        changed = tick(&db, &mut seen_revision, &mut read_at, &b) =>
                            shortage.tolerate(changed, grace)?.unwrap_or(false),
                    };
                    if !changed {
                        continue;
                    }
                    // A read the busy database refused is made again within REREAD_MS.
                    let Some(doc) = shortage.tolerate(db.get(&key).await, grace)? else {
                        continue;
                    };
                    let Some(doc) = doc else {
                        return Err(offline_failure(
                            offline_failure_detail(&db, &link, &call).await,
                        ));
                    };
                    if shortage.recent(grace) && !settled(&doc, now(), &b) {
                        continue;
                    }
                    // A timed-out step: when it began, and the retryable failure if clients still poll.
                    let since = |field: &str| doc[field].as_u64().unwrap_or(0);
                    // Not picked up because the link is at its parallel limit: wait for a place,
                    // up to busy_wait_seconds, instead of failing as not picked up.
                    let unclaimed = doc["state"] == "pending"
                        && now() > since("created") + b.unclaimed_call_seconds;
                    let busy = if unclaimed {
                        let Some(calls) = shortage.tolerate(db.list(&calls).await, grace)? else {
                            continue;
                        };
                        at_limit(&calls, now(), &b)
                    } else {
                        false
                    };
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
                        // A claimed call must keep beating, the first beat included: the claim
                        // time stands in until one arrives, so a client whose first beat was
                        // lost (it raced the ack) cannot hold the run for the whole answer
                        // window. A healthy client beats every few seconds.
                        Some("claimed") if claim_stalled(&doc, now(), b.heartbeat_timeout_seconds) =>
                            (since("progress").max(since("claimed")), format!(
                                "Bridge client stopped responding (no heartbeat for {} s){}",
                                b.heartbeat_timeout_seconds, reported_health(&doc))),
                        // The whole answer window caps a claimed call, heartbeats or not: a client
                        // that beats forever without answering (a stuck harness) cannot hold the run.
                        Some("claimed") if now() > since("claimed") + b.answer_seconds =>
                            return Err(typed_failure(FailureKind::Transient, false,
                                format!("Bridge reply timed out{}", reported_health(&doc)))),
                        _ => continue,
                    };
                    // No poll since the step began: the clients are gone, so the call moves to
                    // the model's next alias at once instead of retrying into an empty queue.
                    let polled = last_poll(&db, &link, &call.clients).await;
                    let Some(seen) = shortage.tolerate(polled, grace)? else {
                        continue;
                    };
                    return Err(if polled_since(seen, lapse.0, &b) {
                        typed_failure(FailureKind::Transient, false, lapse.1)
                    } else {
                        offline_failure(offline_failure_detail(&db, &link, &call).await)
                    });
                }
            }.await;
            guard.armed = false;
            // Retention: an answered or failed call is deleted at once; a stopped one a client
            // runs is kept, marked cancelled, until that client's next poll or the sweep.
            if cancelled {
                let _ = settle_cancelled(&db, &key).await;
                if let Some(late) = call.late.as_ref() {
                    late_reply(&db, &key, late).await;
                }
            } else {
                let _ = remove_call(&db, &key).await;
            }
            result
        })
    }
}

/// The client's last health report for a call, appended to a timeout: what its harness was doing
/// and for how long it had produced nothing. Empty when the client reported nothing.
fn reported_health(doc: &Value) -> String {
    let stage = doc["stage"].as_str().unwrap_or("");
    let silent = doc["silent_seconds"].as_u64().unwrap_or(0);
    if stage.is_empty() && silent == 0 {
        return String::new();
    }
    let probed = doc["probed"].as_u64().unwrap_or(0);
    format!(
        "; the client last reported {stage} with no harness output for {silent} s{}",
        if probed > 0 {
            format!(" over {probed} probe{}", if probed == 1 { "" } else { "s" })
        } else {
            String::new()
        }
    )
}

/// A client-reported failure, kept apart by where it happened: between the harness and its own
/// provider ("Bridge provider …", typed so overload and quota are handled like any provider's),
/// or in the client and harness themselves ("Bridge client failed").
fn failure_of(doc: &Value) -> anyhow::Error {
    let error = doc["error"].as_str().unwrap_or("no detail");
    let retry_after = doc["retry_after"].as_u64();
    // A harness that passes its provider's limit on as plain text ("You've hit your 5-hour
    // limit · resets 2am (America/Detroit)") reports a usage limit, whichever side it names.
    let lower = error.to_ascii_lowercase();
    if lower.contains("hit your") && lower.contains("limit") {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let resets_at = doc["resets_at"]
            .as_u64()
            .or_else(|| limit_text_reset(error, now, zone_offset));
        return quota_failure_until(
            format!("Bridge provider usage limit reached: {error}"),
            retry_after,
            resets_at,
        );
    }
    // The same request would be refused again, so it is no temporary failure.
    if webagent_models::transport::prompt_too_long(error) {
        return typed_failure_after(
            FailureKind::ContextLimit,
            false,
            format!("Bridge provider context limit exceeded: {error}"),
            None,
        );
    }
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
    if kind == FailureKind::QuotaExhausted {
        return quota_failure_until(
            format!("Bridge provider {label}: {error}"),
            retry_after,
            doc["resets_at"].as_u64(),
        );
    }
    typed_failure_after(
        kind,
        false,
        format!("Bridge provider {label}: {error}"),
        retry_after,
    )
}

/// When a route's usage limit lets calls through again: the latest reset among its windows that
/// are used up (any window when the route reports `over` without a full one). None when the
/// route reports no reset time.
fn limit_reset(limits: Option<&Value>) -> Option<u64> {
    let windows = limits?["windows"].as_array()?;
    let resets = |full: bool| {
        windows
            .iter()
            .filter(|w| !full || w["used_percent"].as_f64().is_some_and(|p| p >= 100.0))
            .filter_map(|w| w["resets_at"].as_u64())
            .max()
    };
    resets(true).or_else(|| resets(false))
}

/// When a limit message's "resets 2am (America/Detroit)" falls, read in that zone: the next such
/// time, or one in the last hour (the limit outlived its reset). None when unreadable.
fn limit_text_reset(text: &str, now: u64, offset: impl Fn(&str) -> Option<i64>) -> Option<u64> {
    let rest = &text[text.find("resets ")? + 7..];
    let (clock, tail) = rest.split_once(' ')?;
    let zone = tail.trim().strip_prefix('(')?.split(')').next()?;
    let clock = clock.to_ascii_lowercase();
    let (digits, half) = match (clock.strip_suffix("am"), clock.strip_suffix("pm")) {
        (Some(d), _) => (d, Some(0)),
        (_, Some(d)) => (d, Some(12)),
        _ => (clock.as_str(), None),
    };
    let (hour, minute) = match digits.split_once(':') {
        Some((h, m)) => (h.parse::<i64>().ok()?, m.parse::<i64>().ok()?),
        None => (digits.parse::<i64>().ok()?, 0),
    };
    let hour = match half {
        Some(add) if (1..=12).contains(&hour) => hour % 12 + add,
        None if hour < 24 => hour,
        _ => return None,
    };
    if minute >= 60 {
        return None;
    }
    let off = offset(zone)?;
    let now = i64::try_from(now).ok()?;
    let local = now + off;
    let mut at = local - local.rem_euclid(86_400) + hour * 3600 + minute * 60 - off;
    if at < now - 3600 {
        at += 86_400;
    }
    u64::try_from(at).ok()
}

/// The UTC offset (seconds east) a system time zone has now, from its zoneinfo file.
fn zone_offset(zone: &str) -> Option<i64> {
    let safe = !zone.is_empty()
        && !zone.contains("..")
        && !zone.starts_with('/')
        && zone
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '_' | '-' | '+'));
    if !safe {
        return None;
    }
    let bytes = std::fs::read(format!("/usr/share/zoneinfo/{zone}")).ok()?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_secs();
    tzif_offset(&bytes, i64::try_from(now).ok()?)
}

/// The UTC offset in force at `at` from a zoneinfo (TZif) file's first, 32-bit section.
fn tzif_offset(bytes: &[u8], at: i64) -> Option<i64> {
    if bytes.len() < 44 || &bytes[..4] != b"TZif" {
        return None;
    }
    let word = |start: usize| -> Option<[u8; 4]> { bytes.get(start..start + 4)?.try_into().ok() };
    let count = |i: usize| word(20 + 4 * i).map(|w| u32::from_be_bytes(w) as usize);
    let (times, kinds) = (count(3)?, count(4)?);
    let index = 44 + 4 * times;
    let types = index + times;
    if kinds == 0 || bytes.len() < types + 6 * kinds {
        return None;
    }
    let mut kind = 0;
    for i in 0..times {
        if i64::from(i32::from_be_bytes(word(44 + 4 * i)?)) > at {
            break;
        }
        kind = usize::from(bytes[index + i]);
    }
    (kind < kinds).then_some(())?;
    Some(i64::from(i32::from_be_bytes(word(types + 6 * kind)?)))
}

/// The body document belonging to a call key.
fn body_key(call_key: &str) -> String {
    call_key.replacen(CALLS, BODIES, 1)
}

/// Remove a call together with its body.
async fn remove_call(db: &Db, key: &str) -> Result<()> {
    let _ = db.delete(&body_key(key)).await;
    db.delete(key).await
}

/// How long a stopped call waits for the text its client's interrupted harness had written.
const LATE_REPLY_SECONDS: u64 = 20;
/// The most text kept from an interrupted harness.
const LATE_TEXT_MAX_CHARS: usize = 16_000;

// doc: message-policy#after-stop
/// After a Stop, pass on the text the client sends for its interrupted harness (see `reply`),
/// then drop the call. The run's own wait is shorter or equal, so a slow client is cut off.
async fn late_reply(db: &Db, key: &str, late: &tokio::sync::mpsc::Sender<String>) {
    let until = now() + LATE_REPLY_SECONDS;
    while now() <= until {
        match db.get(key).await {
            Ok(Some(doc)) if doc["state"] == "late" => {
                if let Some(text) = doc["text"].as_str() {
                    let _ = late.send(text.to_owned()).await;
                }
                let _ = remove_call(db, key).await;
                return;
            }
            Ok(Some(doc)) if matches!(doc["state"].as_str(), Some("cancelled" | "interrupted")) => {
                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            }
            _ => return,
        }
    }
}

/// Settles a stopped call: one a client is running is marked cancelled, so that client's next
/// poll interrupts its harness; any other is removed.
async fn settle_cancelled(db: &Db, key: &str) -> Result<()> {
    match db.get(key).await? {
        Some(mut doc) if doc["state"] == "claimed" => {
            doc["state"] = json!("cancelled");
            doc["cancelled"] = json!(now());
            db.put(key, &doc).await?;
            // The client running it already has the body.
            let _ = db.delete(&body_key(key)).await;
        }
        _ => {
            let _ = remove_call(db, key).await;
        }
    }
    Ok(())
}

/// Settles a call whose waiter was dropped before an outcome, as WebAgent's Stop does.
struct Abandoned {
    db: Db,
    key: String,
    armed: bool,
}

impl Drop for Abandoned {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let (db, key) = (self.db.clone(), std::mem::take(&mut self.key));
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                let _ = settle_cancelled(&db, &key).await;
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
    /// The routes this process serves for this pairing; empty for an older client.
    routes: Vec<Route>,
    /// Each of those routes' latest provider limits (`webagent_usage::limits`), by route id.
    limits: serde_json::Map<String, Value>,
}

/// Bridge providers a client may name (`fork`, `confined`, routes).
fn bridge_provider(name: &str) -> bool {
    serde_json::from_value::<webagent_models::provider::ProviderId>(json!(name))
        .is_ok_and(|p| p.is_bridge())
}

/// The routes a poll reports, validated and bounded: `[{id, provider, sandbox, agents, models}]`.
/// Routes of unknown bridges are left out, but a client with nothing else is refused: a poll
/// without routes would be offered every bridge's calls.
fn parse_routes(input: &Value) -> Result<Vec<Route>, ApiError> {
    let bad = |message: &str| ApiError(StatusCode::BAD_REQUEST, message.into());
    let Some(rows) = input.get("routes").filter(|v| !v.is_null()) else {
        return Ok(Vec::new());
    };
    let rows = rows
        .as_array()
        .ok_or_else(|| bad("routes must be a list"))?;
    if rows.len() > MAX_ROUTES {
        return Err(bad("At most 32 routes"));
    }
    let mut routes: Vec<Route> = Vec::with_capacity(rows.len());
    for row in rows {
        let id = row["id"]
            .as_str()
            .filter(|id| webagent_models::model_selection::valid_route(id))
            .ok_or_else(|| bad("Route id must match [A-Za-z0-9_-]{1,64}"))?;
        // A route of a bridge this server doesn't know (a removed one) must not stop the client's others.
        let provider = match row["provider"].as_str() {
            Some(name) if bridge_provider(name) => name,
            Some(name) if name.ends_with("_bridge") => continue,
            _ => return Err(bad("Route provider must be a bridge provider")),
        };
        let sandbox = row["sandbox"]
            .as_str()
            .filter(|s| matches!(*s, "on" | "off-acknowledged"))
            .ok_or_else(|| bad("Route sandbox must be on or off-acknowledged"))?;
        let agents = match &row["agents"] {
            Value::Null => Vec::new(),
            Value::Array(list) if list.len() <= MAX_ROUTE_AGENTS => list
                .iter()
                .map(|a| {
                    a.as_str()
                        .filter(|a| webagent_access::valid_agent_id(a))
                        .map(str::to_owned)
                })
                .collect::<Option<Vec<_>>>()
                .ok_or_else(|| bad("Route agents must be agent ids"))?,
            _ => return Err(bad("Route agents must be a list of at most 64 agent ids")),
        };
        let models = match &row["models"] {
            Value::Null => Vec::new(),
            Value::Array(list) if list.len() <= MAX_ROUTE_MODELS => {
                let mut models: Vec<String> = Vec::new();
                for item in list {
                    let model = item
                        .as_str()
                        .filter(|model| webagent_models::valid_model(model))
                        .ok_or_else(|| bad("Route models must be model ids"))?;
                    if !models.iter().any(|known| known == model) {
                        models.push(model.to_owned());
                    }
                }
                models
            }
            _ => return Err(bad("Route models must be a list of at most 512 model ids")),
        };
        // Facts are advisory: a row that is not about a reported model is dropped, not refused.
        let facts = models
            .iter()
            .filter_map(|id| {
                row["model_facts"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .take(MAX_ROUTE_MODELS)
                    .find(|fact| fact["id"] == **id)
                    .and_then(webagent_models::facts::model)
                    .or_else(|| webagent_models::facts::model(&json!({"id":id})))
            })
            .collect();
        if routes.iter().any(|r| r.id == id) {
            return Err(bad("Duplicate route id"));
        }
        routes.push(Route {
            id: id.to_owned(),
            provider: provider.to_owned(),
            sandbox: sandbox.to_owned(),
            agents,
            models,
            facts,
        });
    }
    if routes.is_empty() && !rows.is_empty() {
        return Err(bad("Every route names a bridge this server doesn't have"));
    }
    Ok(routes)
}

/// Whether a link is the Model Catalog's or a current administrator's.
async fn sets_facts(app: &App, db: &Db, link: &str) -> Result<bool> {
    let Some(owner) = db.get(&format!("{OWNERS}{link}")).await? else {
        return Ok(false);
    };
    let Some(user) = owner["user"].as_str() else {
        return Ok(true);
    };
    let identity = json!({"_user_id":user});
    Ok(
        webagent_models::api::administrator(&app.models_runtime(), &identity)
            .await
            .is_ok(),
    )
}

/// Save the model facts this process reports, when its link is an administrator's or the Model
/// Catalog's: they set the limits of every agent, so nobody else's computer may.
async fn save_facts(app: &App, db: &Db, caller: &Caller) -> Result<()> {
    let mut reported: std::collections::BTreeMap<&str, Vec<webagent_models::providers::Model>> =
        Default::default();
    for route in &caller.routes {
        let rows = reported.entry(&route.provider).or_default();
        for fact in &route.facts {
            if !rows.iter().any(|row| row.id == fact.id) {
                rows.push(fact.clone());
            }
        }
    }
    reported.retain(|_, rows| !rows.is_empty());
    if reported.is_empty() {
        return Ok(());
    }
    if !sets_facts(app, db, &caller.link).await? {
        return Ok(());
    }
    for (provider, rows) in reported {
        webagent_models::facts::save_reported(serde_json::from_value(json!(provider))?, rows)?;
    }
    Ok(())
}

/// Admit only a paired client's secret; the body names the calling process.
async fn admit(db: &Db, headers: &HeaderMap, input: &Value) -> Result<Caller, ApiError> {
    let unauthorized = |message: &str| ApiError(StatusCode::UNAUTHORIZED, message.into());
    let secret = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .filter(|t| (8..=512).contains(&t.len()))
        .ok_or_else(|| unauthorized("Client secret required; pair this client first"))?;
    let admission = db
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
        .filter(|name| {
            matches!(
                *name,
                "claude_bridge" | "opencode_bridge" | "kilo_bridge" | "codex_bridge"
            )
        })
        .map(str::to_owned)
        .collect();
    // Freebuff's own terminal cannot be switched off, so its client is never taken as confined.
    let confined = input["confined"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|name| *name != "freebuff_bridge" && bridge_provider(name))
        .map(str::to_owned)
        .collect();
    let routes = parse_routes(input)?;
    let limits = input["limits"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(id, _)| routes.iter().any(|r| &r.id == *id))
        .map(|(id, value)| (id.clone(), webagent_usage::limits(value)))
        .filter(|(_, value)| !value.is_null())
        .collect();
    Ok(Caller {
        link: admission["link"].as_str().unwrap_or("").to_owned(),
        client: admission["client"].as_str().unwrap_or("").to_owned(),
        instance: instance.to_owned(),
        fork,
        confined,
        routes,
        limits,
    })
}

fn call_id(input: &Value) -> Result<&str, ApiError> {
    input["id"]
        .as_str()
        .filter(|id| Uuid::parse_str(id).is_ok())
        .ok_or_else(|| ApiError(StatusCode::BAD_REQUEST, "Call id required".into()))
}

/// What one process last saved about itself: when, and a digest of what it reported.
static MARKS: std::sync::LazyLock<std::sync::Mutex<HashMap<String, (u64, String)>>> =
    std::sync::LazyLock::new(Default::default);

/// Mark the link online and this process running, with what it reports (fork support, sandbox,
/// routes). Saved at most every `heartbeat_write_seconds` per process unless the report changed;
/// the polls in between write nothing.
async fn mark_seen(app: &App, db: &Db, caller: &Caller) -> Result<(), ApiError> {
    let at = now();
    let b = bridge();
    let routes: Vec<Value> = caller.routes.iter().map(Route::json).collect();
    let report = digest(&json!([caller.fork, caller.confined, routes, caller.limits]).to_string());
    let mark = format!("{}:{}:{}", caller.link, caller.client, caller.instance);
    {
        let marks = MARKS.lock().unwrap_or_else(|e| e.into_inner());
        if marks.get(&mark).is_some_and(|(written, last)| {
            at < written + b.heartbeat_write_seconds && *last == report
        }) {
            return Ok(());
        }
    }
    let _guard = app.gate.lock().await;
    if let Err(error) = save_facts(app, db, caller).await {
        tracing::warn!("Bridge model facts not saved: {error:#}");
    }
    let seen_key = format!("{SEEN}{}", caller.link);
    let previous = db.get(&seen_key).await?.unwrap_or(Value::Null);
    let stamp = |field: &str, providers: &mut dyn Iterator<Item = &String>| {
        let mut map = previous[field].as_object().cloned().unwrap_or_default();
        for provider in providers {
            map.insert(provider.clone(), json!(at));
        }
        Value::Object(map)
    };
    let fork = stamp("fork", &mut caller.fork.iter());
    // A process with routes reports the sandbox per route; one without (an older client) as a list.
    let sandboxed: Vec<&String> = if caller.routes.is_empty() {
        caller.confined.iter().collect()
    } else {
        caller
            .routes
            .iter()
            .filter(|r| r.sandbox == "on" && caller.confined.contains(&r.provider))
            .map(|r| &r.provider)
            .collect()
    };
    let confined = stamp("confined", &mut sandboxed.into_iter());
    let open = stamp(
        "open",
        &mut caller
            .routes
            .iter()
            .filter(|r| r.sandbox == "off-acknowledged")
            .map(|r| &r.provider),
    );
    db.put(
        &seen_key,
        &json!({"at":at,"fork":fork,"confined":confined,"open":open}),
    )
    .await?;
    let key = format!("{CLIENTS}{}:{}", caller.link, caller.client);
    if let Some(mut client) = db.get(&key).await? {
        let mut instances = client["instances"].as_object().cloned().unwrap_or_default();
        instances.retain(|_, seen| recently_seen(seen.as_u64(), at, &b));
        instances.insert(caller.instance.clone(), json!(at));
        client["instances"] = Value::Object(instances);
        client["last_seen"] = json!(at);
        // The routes and sandbox state the Models page shows: the last report of any process,
        // with which providers it sandboxes.
        client["routes"] = json!(routes);
        client["confined"] = json!(caller.confined);
        client["limits"] = Value::Object(caller.limits.clone());
        db.put(&key, &client).await?;
    }
    MARKS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(mark, (at, report));
    Ok(())
}

/// Long-poll for the next open call on this link this process may take (see `route_for`),
/// optionally for one WebAgent chat. The call is only offered: the process must acknowledge it
/// before running it. `cancelled` lists calls this process took that WebAgent has since stopped;
/// the client interrupts their harnesses.
pub async fn next(
    State(app): State<App>,
    headers: HeaderMap,
    Json(input): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let db = Db::open(&app.store).await?;
    let caller = admit(&db, &headers, &input).await?;
    let session = input["session"].as_str();
    let b = bridge();
    let deadline = now() + b.poll_hold_seconds;
    // Each poll lasts under unclaimed_call_seconds, so one mark per poll keeps a running client online.
    // Every response carries the client's live settings.
    let settings = json!(b.client);
    mark_seen(&app, &db, &caller).await?;
    let provider = app.provider.clone();
    webagent_boundary::spawn(async move { provider.refresh_public_facts().await });
    sweep(&db, &b).await?;
    let mut seen_revision = db.revision().await?;
    let mut read_at = std::time::Instant::now();
    let mut first = true;
    loop {
        // Re-read the link's calls only when one changed (or leases may have lapsed).
        if first || tick(&db, &mut seen_revision, &mut read_at, &b).await? {
            first = false;
            if let Some(response) = offer(&app, &db, &caller, session, &b).await? {
                let mut response = response;
                response["settings"] = settings;
                return Ok(Json(response));
            }
        }
        if now() >= deadline {
            return Ok(Json(json!({"call":null,"settings":settings})));
        }
    }
}

/// One look at the link's calls for `next`: the call to offer this process, or the stopped calls
/// it must interrupt; None when there is nothing for it.
async fn offer(
    app: &App,
    db: &Db,
    caller: &Caller,
    session: Option<&str>,
    b: &Bridge,
) -> Result<Option<Value>, ApiError> {
    let prefix = format!("{CALLS}{}:", caller.link);
    // Most polls find nothing to do; only take the API gate when this process could act.
    let actionable = db.list(&prefix).await?.iter().any(|call| {
        stale(call, now(), b)
            || (call["state"] == "cancelled" && call["instance"] == caller.instance.as_str())
            || (open(call, now(), b)
                && offered_to(call, &caller.client)
                && route_for(call, &caller.routes, &caller.confined).is_some())
    });
    if !actionable {
        return Ok(None);
    }
    let _guard = app.gate.lock().await;
    let mut cancelled = Vec::new();
    let calls = db.list(&prefix).await?;
    // At the link's parallel limit no new call is offered; waiting calls stay queued.
    let full = at_limit(&calls, now(), b);
    for mut call in calls {
        let key = format!("{prefix}{}", call["id"].as_str().unwrap_or(""));
        if stale(&call, now(), b) {
            remove_call(db, &key).await?;
            continue;
        }
        if call["state"] == "cancelled" && call["instance"] == caller.instance.as_str() {
            // Kept a little longer: the client may still send what its harness had written.
            let mut call = call.clone();
            call["state"] = json!("interrupted");
            db.put(&key, &call).await?;
            cancelled.push(call["id"].clone());
            continue;
        }
        if full
            || !open(&call, now(), b)
            || !offered_to(&call, &caller.client)
            || session.is_some_and(|s| call["session"] != s)
        {
            continue;
        }
        let Some(route) = route_for(&call, &caller.routes, &caller.confined) else {
            continue;
        };
        let provider = call["provider"].as_str().unwrap_or("");
        if call["fork"] == true && !caller.fork.iter().any(|p| p == provider) {
            continue;
        }
        let Some(body) = db
            .get(&body_key(&key))
            .await?
            .map(|doc| doc["body"].clone())
        else {
            remove_call(db, &key).await?;
            continue;
        };
        call["state"] = json!("offered");
        call["offered"] = json!(now());
        call["client"] = json!(caller.client);
        call["instance"] = json!(caller.instance);
        call["offered_route"] = json!(route);
        db.put(&key, &call).await?;
        return Ok(Some(
            json!({"call":{"id":call["id"],"session":call["session"],
            "provider":call["provider"],"route":route,"agent_id":call["agent_id"],"body":body,
            "fork":call["fork"] == true,"owner_chat":call["owner_chat"] == true},
            "cancelled":cancelled}),
        ));
    }
    Ok((!cancelled.is_empty()).then(|| json!({"call":null,"cancelled":cancelled})))
}

/// Take an offered call before running it. Only the process it was offered to, within its lease,
/// can take it, so every call runs on exactly one process.
pub async fn ack(
    State(app): State<App>,
    headers: HeaderMap,
    Json(input): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let db = Db::open(&app.store).await?;
    let caller = admit(&db, &headers, &input).await?;
    let key = format!("{CALLS}{}:{}", caller.link, call_id(&input)?);
    let _guard = app.gate.lock().await;
    let mut call = db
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
    db.put(&key, &call).await?;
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
    let db = Db::open(&app.store).await?;
    let caller = admit(&db, &headers, &input).await?;
    let key = format!("{CALLS}{}:{}", caller.link, call_id(&input)?);
    let _guard = app.gate.lock().await;
    let mut call = db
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
    // The client's own report of what its harness is doing (display only: the heartbeat and
    // answer windows below stay the enforcement). Unknown stages are ignored; numbers are bounded.
    if let Some(stage) = input["stage"]
        .as_str()
        .filter(|stage| matches!(*stage, "starting" | "running" | "waiting" | "probing"))
    {
        call["stage"] = json!(stage);
    }
    if let Some(silent) = input["silent_seconds"].as_u64() {
        call["silent_seconds"] = json!(silent.min(86_400));
    }
    if let Some(at) = input["last_activity_at"].as_u64() {
        call["last_activity_at"] = json!(at.min(now()));
    }
    if let Some(probed) = input["probed"].as_u64() {
        call["probed"] = json!(probed.min(100));
    }
    db.put(&key, &call).await?;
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
    let db = Db::open(&app.store).await?;
    let caller = admit(&db, &headers, &input).await?;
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
    let ours = |c: &Value| {
        c["client"] == caller.client.as_str() && c["instance"] == caller.instance.as_str()
    };
    // A stopped call takes one `late` reply: the text its harness had written before the
    // client interrupted it. WebAgent shows it to the user, never to the model.
    if input["late"] == true {
        let mut call = db
            .get(&key)
            .await?
            .filter(|c| ours(c) && matches!(c["state"].as_str(), Some("cancelled" | "interrupted")))
            .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "Call not stopped".into()))?;
        let text: String = input["message"]["content"]
            .as_str()
            .unwrap_or("")
            .chars()
            .take(LATE_TEXT_MAX_CHARS)
            .collect();
        call["state"] = json!("late");
        call["text"] = json!(text);
        db.put(&key, &call).await?;
        return Ok(Json(json!({"accepted":true})));
    }
    let call = db
        .get(&key)
        .await?
        .filter(|c| c["state"] == "claimed" && ours(c))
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
            // A usage limit keeps when the serving route's limit resets, from the limits this
            // client reported with the reply, so the run can wait for it.
            let resets_at = (category == Some("quota"))
                .then(|| {
                    call["offered_route"]
                        .as_str()
                        .and_then(|route| limit_reset(caller.limits.get(route)))
                })
                .flatten();
            json!({"state":"failed","error":error.chars().take(300).collect::<String>(),
                "source":source,"category":category,"retry_after":retry_after,
                "resets_at":resets_at})
        }
        None => {
            json!({"state":"replied","reply":{"message":input["message"],"usage":input["usage"]}})
        }
    };
    let mut done = outcome;
    done["id"] = json!(id);
    done["link"] = call["link"].clone();
    done["session"] = call["session"].clone();
    done["created"] = call["created"].clone();
    db.put(&key, &done).await?;
    Ok(Json(json!({"accepted":true})))
}

/// Which link a pairing or client request manages: the caller's own, or with
/// `?scope=catalog` the Model Catalog's (administrators only). The two never share clients.
#[derive(serde::Deserialize)]
pub struct Scope {
    #[serde(default)]
    scope: Option<String>,
}

/// The link of one owner: the signed-in caller's own (shared by all their bridge models of every
/// provider), or the catalog's. `provider` comes from the older per-provider endpoints and must
/// name a bridge provider; it does not change the link.
async fn owned_link(
    app: &App,
    identity: &Value,
    provider: Option<&str>,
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
            ));
        }
    }
    .map_err(ApiError::from)?;
    let link = link_id(&secret);
    let user = scope.scope.is_none().then(|| identity["_user_id"].clone());
    let owner = json!({"user":user});
    let db = Db::open(&app.store).await?;
    let key = format!("{OWNERS}{link}");
    if db.get(&key).await?.as_ref() != Some(&owner) {
        db.put(&key, &owner).await?;
    }
    Ok(link)
}

/// The ids of the caller's own paired clients (never the catalog's), for checking the clients a
/// saved bridge model names. Pass `needed: false` to skip the lookup when no client is named.
pub(crate) async fn owned_client_ids(
    app: &App,
    identity: &Value,
    needed: bool,
) -> Result<std::collections::BTreeSet<String>, ApiError> {
    if !needed {
        return Ok(Default::default());
    }
    let link = owned_link(app, identity, None, &Scope { scope: None }).await?;
    let db = Db::open(&app.store).await?;
    Ok(db
        .list(&format!("{CLIENTS}{link}:"))
        .await?
        .iter()
        .filter_map(|c| c["id"].as_str().map(str::to_owned))
        .collect())
}

/// Model ids paired clients report for `provider` on the caller's own link (and, for an
/// administrator, the Model Catalog's link). Only links and clients that already exist are
/// read; a discovery request never creates a link. The caller's link comes first.
pub(crate) async fn detected_models(
    app: &App,
    identity: &Value,
    provider: webagent_models::provider::ProviderId,
) -> Result<Vec<String>, ApiError> {
    let runtime = app.models_runtime();
    let caller = webagent_models::api::selection::principal(&runtime, identity)
        .await
        .map_err(ApiError::from)?;
    let mut links = Vec::new();
    let own_key = format!("harness_bridge_provider:{}", caller.user_id);
    if let Some(secret) = app
        .store
        .model_credential(&caller.user_id, &own_key)
        .await
        .map_err(ApiError::from)?
        .and_then(|value| value["secret"].as_str().map(str::to_owned))
    {
        links.push(link_id(&secret));
    }
    if caller.administrator() {
        if let Some(secret) = app
            .store
            .models_repository()
            .platform_bridge_secret(false)
            .await
            .map_err(ApiError::from)?
            .filter(|secret| !secret.is_empty())
        {
            let link = link_id(&secret);
            if !links.contains(&link) {
                links.push(link);
            }
        }
    }
    if links.is_empty() {
        return Ok(Vec::new());
    }
    let name = serde_json::to_value(provider)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default();
    let db = Db::open(&app.store).await?;
    let mut models: Vec<String> = Vec::new();
    for link in links {
        for client in db.list(&format!("{CLIENTS}{link}:")).await? {
            for route in client["routes"].as_array().into_iter().flatten() {
                if route["provider"].as_str() != Some(name.as_str()) {
                    continue;
                }
                for model in route["models"].as_array().into_iter().flatten() {
                    let Some(model) = model.as_str() else {
                        continue;
                    };
                    if !models.iter().any(|known| known == model) {
                        if models.len() >= MAX_ROUTE_MODELS {
                            return Ok(models);
                        }
                        models.push(model.to_owned());
                    }
                }
            }
        }
    }
    Ok(models)
}

/// Issue a one-time code that pairs a new client with the caller's link (or the catalog's).
async fn issue_pairing(app: &App, link: String) -> Result<Json<Value>, ApiError> {
    let db = Db::open(&app.store).await?;
    let b = bridge();
    sweep(&db, &b).await?;
    let code = pairing_code();
    db.put(
        &format!("{PAIRINGS}{}", digest(&normalize_code(&code))),
        &json!({"link":link,"expires":now() + b.pairing_code_seconds}),
    )
    .await?;
    Ok(Json(
        json!({"code":code,"expires_in":b.pairing_code_seconds}),
    ))
}

/// `POST /models/bridge/{provider}/pairing` (older Models page): the same owner link as
/// [`pairing_any`]; the provider only has to be a bridge provider.
pub async fn pairing(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(provider): Path<String>,
    Query(scope): Query<Scope>,
) -> Result<Json<Value>, ApiError> {
    let link = owned_link(&app, &identity, Some(&provider), &scope).await?;
    issue_pairing(&app, link).await
}

/// `POST /models/bridge/pairing[?scope=catalog]`: a code for the caller's one link.
pub async fn pairing_any(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Query(scope): Query<Scope>,
) -> Result<Json<Value>, ApiError> {
    let link = owned_link(&app, &identity, None, &scope).await?;
    issue_pairing(&app, link).await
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

/// Trade a pairing code for this client's own secret, returned once. The secret binds the
/// client to the one owner whose link issued the code.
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
    let db = Db::open(&app.store).await?;
    let key = format!("{PAIRINGS}{}", digest(&code));
    let _guard = app.gate.lock().await;
    let Some(pairing) = db.get(&key).await? else {
        crate::request_limits::pairing_failed(&app, client).await;
        return Err(invalid());
    };
    // A code works once, even when it has expired.
    db.delete(&key).await?;
    if now() > pairing["expires"].as_u64().unwrap_or(0) {
        return Err(invalid());
    }
    let link = pairing["link"].as_str().unwrap_or("");
    let client = Uuid::new_v4().to_string();
    let secret = format!("hbc_{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
    let secret_key = digest(&secret);
    db.put(
        &format!("{SECRETS}{secret_key}"),
        &json!({"link":link,"client":client}),
    )
    .await?;
    db.put(
        &format!("{CLIENTS}{link}:{client}"),
        &json!({"id":client,"name":name,"created":now(),"secret":secret_key,"last_seen":null,
            "instances":{},"routes":[],"confined":[]}),
    )
    .await?;
    Ok(Json(json!({"client_id":client,"secret":secret})))
}

/// The clients of one link, with when each last polled, how many of its processes run, and the
/// routes it last reported: `[{id, provider, sandbox, agents, sandboxed}]`, where `sandboxed` says
/// the harness really runs in the sandbox now (sandbox "on" and the provider confined) and
/// `sandbox: "off-acknowledged"` marks a route the UI warns about.
async fn list_clients(app: &App, link: &str) -> Result<Json<Value>, ApiError> {
    let db = Db::open(&app.store).await?;
    let at = now();
    let b = bridge();
    let clients: Vec<Value> = db
        .list(&format!("{CLIENTS}{link}:"))
        .await?
        .into_iter()
        .map(|c| {
            let running = c["instances"].as_object().map_or(0, |i| {
                i.values()
                    .filter(|seen| recently_seen(seen.as_u64(), at, &b))
                    .count()
            });
            let confined: Vec<&str> = c["confined"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            let routes: Vec<Value> = c["routes"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|r| {
                    let mut r = r.clone();
                    let sandboxed = r["sandbox"] == "on"
                        && confined.contains(&r["provider"].as_str().unwrap_or(""));
                    r["sandboxed"] = json!(sandboxed);
                    // The route's provider limits as the client last reported them.
                    r["limits"] = c["limits"][r["id"].as_str().unwrap_or("")].clone();
                    r
                })
                .collect();
            json!({"id":c["id"],"name":c["name"],"created":c["created"],"last_seen":c["last_seen"],
                "processes":running,"routes":routes})
        })
        .collect();
    Ok(Json(json!({"clients":clients})))
}

/// `GET /models/bridge/{provider}/clients` (older Models page): every client of the owner's link.
pub async fn clients(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(provider): Path<String>,
    Query(scope): Query<Scope>,
) -> Result<Json<Value>, ApiError> {
    let link = owned_link(&app, &identity, Some(&provider), &scope).await?;
    list_clients(&app, &link).await
}

/// `GET /models/bridge/clients[?scope=catalog]`.
pub async fn clients_any(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Query(scope): Query<Scope>,
) -> Result<Json<Value>, ApiError> {
    let link = owned_link(&app, &identity, None, &scope).await?;
    list_clients(&app, &link).await
}

/// Revoke one client of `link`. Calls it holds return to the queue for the other clients.
async fn revoke_client(app: &App, link: &str, client: &str) -> Result<Json<Value>, ApiError> {
    if Uuid::parse_str(client).is_err() {
        return Err(ApiError(StatusCode::NOT_FOUND, "Client not found".into()));
    }
    let db = Db::open(&app.store).await?;
    let key = format!("{CLIENTS}{link}:{client}");
    let _guard = app.gate.lock().await;
    let record = db
        .get(&key)
        .await?
        .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "Client not found".into()))?;
    db.delete(&format!(
        "{SECRETS}{}",
        record["secret"].as_str().unwrap_or("")
    ))
    .await?;
    db.delete(&key).await?;
    for mut call in db.list(&format!("{CALLS}{link}:")).await? {
        if call["client"] == client && matches!(call["state"].as_str(), Some("offered" | "claimed"))
        {
            let call_key = format!("{CALLS}{link}:{}", call["id"].as_str().unwrap_or(""));
            call["state"] = json!("pending");
            call["created"] = json!(now());
            db.put(&call_key, &call).await?;
        }
    }
    Ok(Json(json!({"revoked":true})))
}

/// `DELETE /models/bridge/{provider}/clients/{client}` (older Models page).
pub async fn revoke(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path((provider, client)): Path<(String, String)>,
    Query(scope): Query<Scope>,
) -> Result<Json<Value>, ApiError> {
    let link = owned_link(&app, &identity, Some(&provider), &scope).await?;
    revoke_client(&app, &link, &client).await
}

/// `DELETE /models/bridge/clients/{client}[?scope=catalog]`.
pub async fn revoke_any(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(client): Path<String>,
    Query(scope): Query<Scope>,
) -> Result<Json<Value>, ApiError> {
    let link = owned_link(&app, &identity, None, &scope).await?;
    revoke_client(&app, &link, &client).await
}

#[cfg(test)]
mod body_tests {
    use super::*;
    use webagent_models::provider::ProviderId;

    /// #537: a busy database is waited out, for a bounded time; any other failure is not.
    #[tokio::test]
    async fn a_busy_database_does_not_end_a_waiting_call() {
        let busy = || anyhow::Error::from(sqlx::Error::PoolTimedOut);
        let mut tries = 0;
        let step = patient(|| {
            tries += 1;
            let result = if tries < 3 { Err(busy()) } else { Ok(tries) };
            async move { result }
        });
        assert_eq!(step.await.unwrap(), 3);

        let started = std::time::Instant::now();
        assert!(patient(|| async { Err::<(), _>(busy()) }).await.is_err());
        assert!(started.elapsed() >= BUSY_DATABASE);

        let mut tries = 0;
        let broken = patient(|| {
            tries += 1;
            async { Err::<(), _>(anyhow::Error::from(sqlx::Error::PoolClosed)) }
        });
        assert!(broken.await.is_err());
        assert_eq!(tries, 1);
    }

    /// #537: after a shortage a call whose client could not save its heartbeats is not judged
    /// dead (that would send it twice), while an answer still ends the wait at once.
    #[tokio::test]
    async fn a_shortage_is_no_sign_that_the_client_is_gone() {
        let busy = || Err::<bool, _>(anyhow::Error::from(sqlx::Error::PoolTimedOut));
        let grace = shortage_grace(&bridge());
        assert!(grace > Duration::from_secs(bridge().heartbeat_timeout_seconds));
        let mut shortage = Shortage::default();
        assert!(!shortage.recent(grace));
        assert_eq!(shortage.tolerate(Ok(true), grace).unwrap(), Some(true));
        assert!(!shortage.recent(grace));
        assert_eq!(shortage.tolerate(busy(), grace).unwrap(), None);
        assert_eq!(shortage.tolerate(Ok(true), grace).unwrap(), Some(true));
        assert!(shortage.recent(grace));
        tokio::time::sleep(BUSY_DATABASE).await;
        assert!(shortage.tolerate(busy(), grace).is_err());
        // Quiet for longer than the grace: the next one is a new shortage.
        assert_eq!(shortage.tolerate(busy(), Duration::ZERO).unwrap(), None);
        assert!(shortage
            .tolerate(Err::<bool, _>(sqlx::Error::PoolClosed.into()), grace)
            .is_err());

        let b = bridge();
        let at = 1_000_000;
        let silent = json!({"state":"claimed","claimed":at - 100,"progress":at - 60});
        assert!(
            claim_stalled(&silent, at, b.heartbeat_timeout_seconds) && !settled(&silent, at, &b)
        );
        assert!(!settled(&json!({"state":"pending","created":0}), at, &b));
        assert!(settled(&json!({"state":"replied"}), at, &b));
        let late = json!({"state":"claimed","claimed":at - b.answer_seconds - 1});
        assert!(settled(&late, at, &b));
    }

    #[tokio::test]
    async fn polled_call_state_carries_no_body_and_both_documents_go_with_the_call() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let store = Db::open(&app.store).await.unwrap();
        let link = link_id("fixture-link-value");
        store
            .put(&format!("{SEEN}{link}"), &json!({"at":now()}))
            .await
            .unwrap();
        let waiter = tokio::spawn({
            let store = app.store.clone();
            async move {
                Queue(store)
                    .exchange(BridgeCall {
                        link: "fixture-link-value".into(),
                        clients: Vec::new(),
                        session: "session".into(),
                        provider: ProviderId::FreebuffBridge,
                        body: json!({"messages":[{"role":"user","content":"large request"}]}),
                        fork: false,
                        owner_chat: true,
                        route: Some("main".into()),
                        agent_id: "shared_default".into(),
                        cancel: tokio_util::sync::CancellationToken::new(),
                        late: None,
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
            (call["route"].as_str(), call["link"].as_str()),
            (Some("main"), Some(link.as_str()))
        );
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
    fn a_timeout_quotes_the_clients_last_health_report() {
        assert_eq!(
            super::reported_health(&json!({"stage":"waiting","silent_seconds":240,"probed":2})),
            "; the client last reported waiting with no harness output for 240 s over 2 probes"
        );
        assert_eq!(
            super::reported_health(&json!({"stage":"waiting","silent_seconds":240,"probed":1})),
            "; the client last reported waiting with no harness output for 240 s over 1 probe"
        );
        assert_eq!(super::reported_health(&json!({})), "");
    }

    #[test]
    fn a_claimed_call_counts_from_its_claim_until_a_beat_arrives() {
        // Claimed, never beaten: the claim stands in, so it stalls after the timeout instead of
        // waiting the whole answer window (a lost first beat must not hold the run).
        let claimed = json!({"state":"claimed","claimed":1_000});
        assert!(!super::claim_stalled(&claimed, 1_014, 15));
        assert!(super::claim_stalled(&claimed, 1_016, 15));
        // A beat replaces the claim time; a healthy client keeps it fresh.
        let beating = json!({"state":"claimed","claimed":1_000,"progress":1_020});
        assert!(!super::claim_stalled(&beating, 1_034, 15));
        assert!(super::claim_stalled(&beating, 1_036, 15));
        // A stalled clock with no timestamps at all counts as stalled at once.
        assert!(super::claim_stalled(&json!({"state":"claimed"}), 10, 15));
    }

    #[test]
    fn an_offline_failure_names_the_pinned_clients_and_the_fix() {
        // A pinned model names its clients and both ways out.
        assert_eq!(
            super::offline_failure_message(&["Sidekick admin".to_owned()], None),
            "Bridge client offline: this model is pinned to Sidekick admin, which is not \
             connected. Start the pinned client, or clear the pin on the Models page so \
             another paired client can take this model"
        );
        assert_eq!(
            super::offline_failure_message(&["a".to_owned(), "b".to_owned()], Some("opencode")),
            "Bridge client offline: this model is pinned to a, b, which are not connected. \
             Start the pinned client, or clear the pin on the Models page so another paired \
             client can take this model"
        );
        // An unpinned model names the route its clients must offer.
        assert_eq!(
            super::offline_failure_message(&[], Some("opencode")),
            "Bridge client offline: no paired client with route 'opencode' for this model is \
             connected. Start a paired client for this model"
        );
        assert_eq!(
            super::offline_failure_message(&[], None),
            "Bridge client offline: no paired client for this model is connected. Start a \
             paired client for this model"
        );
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
        let b = webagent_models::settings::Settings::default().harness_bridge;
        let w = b.heartbeat_write_seconds;
        assert!(super::polled_since(Some(1001), 1000, &b));
        // A poll saved less than one write interval before still counts (writes are throttled).
        assert!(super::polled_since(Some(1001 - w), 1000, &b));
        assert!(!super::polled_since(Some(1000 - w), 1000, &b));
        assert!(!super::polled_since(None, 1000, &b));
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

    /// A usage limit carries when the serving route's full window resets.
    #[test]
    fn usage_limits_carry_the_governing_reset_time() {
        let limits = json!({"status":"over","windows":[
            {"name":"5h","used_percent":100.0,"resets_at":500},
            {"name":"week","used_percent":100.0,"resets_at":900},
            {"name":"opus","used_percent":40.0,"resets_at":2000}]});
        assert_eq!(super::limit_reset(Some(&limits)), Some(900));
        let unclear =
            json!({"status":"over","windows":[{"name":"5h","used_percent":80.0,"resets_at":300}]});
        assert_eq!(super::limit_reset(Some(&unclear)), Some(300));
        assert_eq!(super::limit_reset(Some(&json!({"status":"over"}))), None);
        assert_eq!(super::limit_reset(None), None);
        let error = super::failure_of(&json!({"error":"limit","source":"upstream",
            "category":"quota","resets_at":900}));
        let failure = error
            .downcast_ref::<webagent_models::transport::ProviderFailure>()
            .unwrap();
        assert_eq!(failure.kind, super::FailureKind::QuotaExhausted);
        assert_eq!(failure.resets_at, Some(900));
    }

    /// A client's "You've hit your 5-hour limit · resets 2am (Zone)" is a usage limit, whichever
    /// side reported it, and its reset is read in that zone (a reset in the last hour stays past).
    #[test]
    fn a_limit_message_is_a_usage_limit_with_its_reset_time() {
        // 2026-12-19 00:00 in America/Detroit (UTC-5).
        let midnight = 1_797_656_400;
        let detroit = |zone: &str| (zone == "America/Detroit").then_some(-5 * 3600);
        let text = "claude error: You've hit your 5-hour limit · resets 2am (America/Detroit)";
        assert_eq!(
            super::limit_text_reset(text, midnight, detroit),
            Some(midnight + 2 * 3600)
        );
        assert_eq!(
            super::limit_text_reset(text, midnight + 2 * 3600 + 180, detroit),
            Some(midnight + 2 * 3600)
        );
        assert_eq!(
            super::limit_text_reset("limit · resets 2:30pm (America/Detroit)", midnight, detroit),
            Some(midnight + 14 * 3600 + 1800)
        );
        assert_eq!(
            super::limit_text_reset("limit · resets 2am (Mars/Base)", midnight, detroit),
            None
        );
        assert_eq!(
            super::limit_text_reset("limit · resets soon", midnight, detroit),
            None
        );
        for source in ["harness", "upstream"] {
            let error = super::failure_of(&json!({"error":text,"source":source}));
            let failure = error
                .downcast_ref::<webagent_models::transport::ProviderFailure>()
                .unwrap();
            assert_eq!(failure.kind, super::FailureKind::QuotaExhausted, "{source}");
            assert!(error
                .to_string()
                .starts_with("Bridge provider usage limit reached"));
        }
        // A zoneinfo (TZif) file gives the offset in force at a time.
        let mut tzif = b"TZif2".to_vec();
        tzif.extend([0u8; 15]);
        for count in [0u32, 0, 0, 1, 2, 4] {
            tzif.extend(count.to_be_bytes());
        }
        tzif.extend(1000i32.to_be_bytes());
        tzif.push(1);
        tzif.extend((-18000i32).to_be_bytes());
        tzif.extend([0, 0]);
        tzif.extend((-14400i32).to_be_bytes());
        tzif.extend([1, 0]);
        tzif.extend(*b"EST\0");
        assert_eq!(super::tzif_offset(&tzif, 999), Some(-18000));
        assert_eq!(super::tzif_offset(&tzif, 1000), Some(-14400));
        assert_eq!(super::tzif_offset(b"nope", 1000), None);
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
        // Claude Code's refusal of a request past the model's window names no source.
        assert_eq!(
            kind(json!({"error":"claude error: Prompt is too long"})).0,
            super::FailureKind::ContextLimit
        );
        assert!(kind(json!({"error":"crash"}))
            .2
            .starts_with("Bridge client failed"));
    }

    /// Someone else's chat, a hidden Chat designer chat included (user decision 2026-12-26: no
    /// Designer-only rule), is taken by an acknowledged unsandboxed route and by a sandboxed one.
    #[test]
    fn someone_elses_chat_reaches_an_acknowledged_or_sandboxed_route() {
        let route = |sandbox: &str| super::Route {
            id: "claude".into(),
            provider: "claude_bridge".into(),
            sandbox: sandbox.into(),
            agents: vec![],
            models: vec![],
            facts: vec![],
        };
        let member = json!({"provider":"claude_bridge","owner_chat":false});
        // An old pending record may still carry the dropped mark; it changes nothing.
        let old = json!({"provider":"claude_bridge","owner_chat":false,"sandbox_only":true});
        let open = route("off-acknowledged");
        assert!(super::may_take(&member, Some(&open), &[]));
        assert!(super::may_take(&old, Some(&open), &[]));
        let confined = vec!["claude_bridge".to_owned()];
        assert!(super::may_take(&member, Some(&route("on")), &confined));
        assert!(!super::may_take(&member, Some(&route("on")), &[]));
    }

    /// Bridge hardening: another person's chat goes only to a process that reported the sandbox
    /// for the call's provider; the owner's own chat may go to any process of the link.
    #[test]
    fn only_owner_chats_reach_an_unsandboxed_client() {
        let sandboxed = vec!["codex_bridge".to_owned()];
        let visitor = json!({"provider":"codex_bridge","owner_chat":false});
        let unmarked = json!({"provider":"codex_bridge"});
        let owner = json!({"provider":"codex_bridge","owner_chat":true});
        assert!(super::may_take(&visitor, None, &sandboxed));
        assert!(!super::may_take(&visitor, None, &[]));
        assert!(!super::may_take(&unmarked, None, &[]));
        assert!(super::may_take(&owner, None, &[]));
        // Sandboxed for another provider only: still refused.
        assert!(!super::may_take(
            &visitor,
            None,
            &["opencode_bridge".to_owned()]
        ));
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

#[cfg(test)]
mod route_tests {
    use super::*;

    fn route(id: &str, provider: &str, sandbox: &str, agents: &[&str]) -> Route {
        Route {
            id: id.into(),
            provider: provider.into(),
            sandbox: sandbox.into(),
            agents: agents.iter().map(|a| (*a).to_owned()).collect(),
            models: Vec::new(),
            facts: Vec::new(),
        }
    }

    fn call(route: Option<&str>, agent: &str, owner_chat: bool) -> Value {
        json!({"provider":"claude_bridge","route":route,"agent_id":agent,"owner_chat":owner_chat})
    }

    #[test]
    fn a_call_goes_only_to_its_route_and_provider() {
        let c = call(Some("work"), "a1", true);
        assert_eq!(
            super::route_for(&c, &[route("home", "claude_bridge", "on", &[])], &[]),
            None
        );
        // Same route id, another provider: refused.
        assert_eq!(
            super::route_for(&c, &[route("work", "codex_bridge", "on", &[])], &[]),
            None
        );
        let routes = [
            route("home", "claude_bridge", "on", &[]),
            route("work", "claude_bridge", "on", &[]),
        ];
        assert_eq!(
            super::route_for(&c, &routes, &[]),
            Some(Some("work".into()))
        );
        // A row with no route: any route of its provider; a process without routes only then.
        let any = call(None, "a1", true);
        assert_eq!(
            super::route_for(&any, &routes, &[]),
            Some(Some("home".into()))
        );
        assert_eq!(super::route_for(&any, &[], &[]), Some(None));
        assert_eq!(super::route_for(&c, &[], &[]), None);
    }

    #[test]
    fn a_route_listing_agents_refuses_other_agents() {
        let routes = [route("work", "claude_bridge", "on", &["a1"])];
        assert_eq!(
            super::route_for(&call(Some("work"), "a2", true), &routes, &[]),
            None
        );
        assert_eq!(super::route_for(&call(None, "", true), &routes, &[]), None);
        assert_eq!(
            super::route_for(&call(Some("work"), "a1", true), &routes, &[]),
            Some(Some("work".into()))
        );
    }

    /// Others' chats: a sandboxed route (provider confined) or an acknowledged unsandboxed one;
    /// a route claiming the sandbox without it running is refused, as is an older client
    /// without confinement.
    #[test]
    fn others_chats_need_the_sandbox_or_an_acknowledged_route() {
        let visitor = call(Some("work"), "a1", false);
        let confined = ["claude_bridge".to_owned()];
        let off = [route("work", "claude_bridge", "off-acknowledged", &[])];
        assert_eq!(
            super::route_for(&visitor, &off, &[]),
            Some(Some("work".into()))
        );
        let on = [route("work", "claude_bridge", "on", &[])];
        assert_eq!(
            super::route_for(&visitor, &on, &confined),
            Some(Some("work".into()))
        );
        assert_eq!(super::route_for(&visitor, &on, &[]), None);
        assert_eq!(super::route_for(&call(None, "a1", false), &[], &[]), None);
        assert_eq!(
            super::route_for(&call(None, "a1", false), &[], &confined),
            Some(None)
        );
    }

    #[test]
    fn reported_routes_are_validated_and_bounded() {
        let ok = json!({"routes":[{"id":"work","provider":"claude_bridge","sandbox":"off-acknowledged","agents":["a1"],
            "models":["opencode/big-pickle","opencode/big-pickle","deepseek/deepseek-flash"],
            "model_facts":[{"id":"opencode/big-pickle","context":200_000},{"id":"not/listed","context":9000},7]}]});
        let parsed = super::parse_routes(&ok).unwrap();
        assert_eq!(parsed[0].agents, vec!["a1".to_owned()]);
        assert_eq!(
            parsed[0].models,
            vec![
                "opencode/big-pickle".to_owned(),
                "deepseek/deepseek-flash".to_owned()
            ]
        );
        let limits: Vec<_> = parsed[0]
            .facts
            .iter()
            .map(|f| (&*f.id, f.context))
            .collect();
        assert_eq!(
            limits,
            [
                ("opencode/big-pickle", Some(200_000)),
                ("deepseek/deepseek-flash", None)
            ]
        );
        assert_eq!(
            parsed[0].json()["models"],
            json!(["opencode/big-pickle", "deepseek/deepseek-flash"])
        );
        // #916: a created agent's id has a hyphen.
        let created = json!({"routes":[{"id":"w","provider":"claude_bridge","sandbox":"on","agents":["agent-92666dc1"]}]});
        assert_eq!(
            super::parse_routes(&created).unwrap()[0].agents,
            ["agent-92666dc1"]
        );
        assert!(super::parse_routes(&json!({})).unwrap().is_empty());
        let muse = json!({"id":"m","provider":"muse_bridge","sandbox":"off-acknowledged"});
        let claude = json!({"id":"w","provider":"claude_bridge","sandbox":"on"});
        let kept = super::parse_routes(&json!({"routes":[muse, claude]})).unwrap();
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].provider, "claude_bridge");
        assert!(super::parse_routes(&json!({"routes":[muse]})).is_err());
        for bad in [
            json!({"routes":[{"id":"w k","provider":"claude_bridge","sandbox":"on"}]}),
            json!({"routes":[{"id":"w","provider":"openai","sandbox":"on"}]}),
            json!({"routes":[{"id":"w","provider":"claude_bridge","sandbox":"off"}]}),
            json!({"routes":[{"id":"w","provider":"claude_bridge","sandbox":"on"},{"id":"w","provider":"claude_bridge","sandbox":"on"}]}),
            json!({"routes":(0..33).map(|i| json!({"id":format!("r{i}"),"provider":"claude_bridge","sandbox":"on"})).collect::<Vec<_>>()}),
            json!({"routes":[{"id":"w","provider":"claude_bridge","sandbox":"on","models":"opencode/x"}]}),
            json!({"routes":[{"id":"w","provider":"claude_bridge","sandbox":"on","models":["bad model"]}]}),
            json!({"routes":[{"id":"w","provider":"claude_bridge","sandbox":"on","models":[7]}]}),
            json!({"routes":[{"id":"w","provider":"claude_bridge","sandbox":"on","models":[format!("p/{}", "m".repeat(127))]}]}),
            json!({"routes":[{"id":"w","provider":"claude_bridge","sandbox":"on","models":(0..513).map(|i| format!("p/m{i}")).collect::<Vec<_>>()}]}),
        ] {
            assert!(super::parse_routes(&bad).is_err(), "{bad}");
        }
    }

    async fn member(app: &App, name: &str) -> Value {
        let id = app
            .store
            .create_user_account(name, "fixture-only-password-hash")
            .await
            .unwrap()["user_id"]
            .as_str()
            .unwrap()
            .to_owned();
        app.store
            .update_account_access(&id, 1, access::AccountStatus::Active, "free")
            .await
            .unwrap();
        json!({"_user_id":id})
    }

    fn scope(catalog: bool) -> Query<Scope> {
        Query(Scope {
            scope: catalog.then(|| "catalog".to_owned()),
        })
    }

    /// Pairs a client for `identity` (personal or catalog); its id and secret.
    async fn paired(app: &App, identity: &Value, catalog: bool) -> (String, String) {
        let code = pairing_any(
            State(app.clone()),
            Extension(identity.clone()),
            scope(catalog),
        )
        .await
        .unwrap()
        .0["code"]
            .as_str()
            .unwrap()
            .to_owned();
        let reply = pair(
            State(app.clone()),
            None,
            HeaderMap::new(),
            Json(json!({"code":code,"name":"pc"})),
        )
        .await
        .unwrap()
        .0;
        (
            reply["client_id"].as_str().unwrap().to_owned(),
            reply["secret"].as_str().unwrap().to_owned(),
        )
    }

    async fn caller(db: &Db, secret: &str, routes: Value) -> Caller {
        let mut headers = HeaderMap::new();
        headers.insert("authorization", format!("Bearer {secret}").parse().unwrap());
        admit(db, &headers, &json!({"instance":Uuid::new_v4().to_string(),"routes":routes,"confined":["claude_bridge"]}))
            .await
            .unwrap_or_else(|e| panic!("{}", e.1))
    }

    /// A client may report Kilo's forks and sandbox; Freebuff never counts as sandboxed, and the
    /// removed Muse bridge is no longer a bridge provider.
    #[tokio::test]
    async fn kilo_is_reported_like_opencode_and_freebuff_never_as_sandboxed() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let db = Db::open(&app.store).await.unwrap();
        let (_, secret) = paired(&app, &member(&app, "ann").await, false).await;
        let mut headers = HeaderMap::new();
        headers.insert("authorization", format!("Bearer {secret}").parse().unwrap());
        let names = json!(["kilo_bridge", "freebuff_bridge", "muse_bridge"]);
        let input = json!({"instance":Uuid::new_v4().to_string(),"fork":names,"confined":names,
            "routes":[{"id":"kilo","provider":"kilo_bridge","sandbox":"on"}]});
        let caller = admit(&db, &headers, &input)
            .await
            .unwrap_or_else(|e| panic!("{}", e.1));
        assert_eq!(caller.fork, ["kilo_bridge"]);
        assert_eq!(caller.confined, ["kilo_bridge"]);
        assert_eq!(caller.routes[0].provider, "kilo_bridge");
        assert!(!super::bridge_provider("muse_bridge"));
    }

    async fn listed(app: &App, identity: &Value, catalog: bool) -> Vec<String> {
        clients_any(
            State(app.clone()),
            Extension(identity.clone()),
            scope(catalog),
        )
        .await
        .unwrap()
        .0["clients"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["id"].as_str().unwrap().to_owned())
            .collect()
    }

    async fn queue(db: &Db, link: &str, route: &str) -> String {
        let id = Uuid::new_v4().to_string();
        let key = format!("{CALLS}{link}:{id}");
        db.put(&body_key(&key), &json!({"body":{"messages":[]}}))
            .await
            .unwrap();
        db.put(
            &key,
            &json!({"id":id,"link":link,"session":"s","provider":"claude_bridge",
            "route":route,"agent_id":"shared_default","owner_chat":false,"clients":[],
            "state":"pending","created":now()}),
        )
        .await
        .unwrap();
        id
    }

    /// Strict owner separation: lists, revoke and fetches read only the caller's own link, an
    /// administrator's personal link is not the catalog's, and members cannot reach the catalog.
    #[tokio::test]
    async fn owners_see_and_serve_only_their_own_link() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let db = Db::open(&app.store).await.unwrap();
        let admin = json!({"_user_id":"admin"});
        let bob = member(&app, "bridgebob").await;
        let (admin_client, admin_secret) = paired(&app, &admin, false).await;
        let (catalog_client, catalog_secret) = paired(&app, &admin, true).await;
        let (bob_client, bob_secret) = paired(&app, &bob, false).await;
        // Allowed: each list shows its own client only.
        assert_eq!(
            listed(&app, &admin, false).await,
            vec![admin_client.clone()]
        );
        assert_eq!(
            listed(&app, &admin, true).await,
            vec![catalog_client.clone()]
        );
        assert_eq!(listed(&app, &bob, false).await, vec![bob_client.clone()]);
        // Refused: a member asking for the catalog, or revoking someone else's client.
        assert!(
            clients_any(State(app.clone()), Extension(bob.clone()), scope(true))
                .await
                .is_err()
        );
        assert!(
            pairing_any(State(app.clone()), Extension(bob.clone()), scope(true))
                .await
                .is_err()
        );
        let refused = revoke_any(
            State(app.clone()),
            Extension(bob.clone()),
            Path(admin_client.clone()),
            scope(false),
        )
        .await
        .unwrap_err();
        assert_eq!(refused.0, StatusCode::NOT_FOUND);
        assert!(revoke_any(
            State(app.clone()),
            Extension(admin.clone()),
            Path(catalog_client.clone()),
            scope(false)
        )
        .await
        .is_err());
        // The older per-provider endpoint reaches the same link as the new one.
        let old = clients(
            State(app.clone()),
            Extension(bob.clone()),
            Path("codex_bridge".into()),
            scope(false),
        )
        .await
        .unwrap();
        assert_eq!(old.0["clients"][0]["id"], json!(bob_client));
        // Fetches: a call on the administrator's link reaches only the administrator's client.
        let routes = json!([{"id":"main","provider":"claude_bridge","sandbox":"on"}]);
        let admin_caller = caller(&db, &admin_secret, routes.clone()).await;
        let catalog_caller = caller(&db, &catalog_secret, routes.clone()).await;
        let bob_caller = caller(&db, &bob_secret, routes.clone()).await;
        assert_ne!(admin_caller.link, catalog_caller.link);
        assert_ne!(admin_caller.link, bob_caller.link);
        let id = queue(&db, &admin_caller.link, "main").await;
        let b = bridge();
        assert!(offer(&app, &db, &bob_caller, None, &b)
            .await
            .unwrap()
            .is_none());
        assert!(offer(&app, &db, &catalog_caller, None, &b)
            .await
            .unwrap()
            .is_none());
        let offered = offer(&app, &db, &admin_caller, None, &b)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(offered["call"]["id"], json!(id));
        assert_eq!(offered["call"]["route"], "main");
        // Revoking returns the call to the queue; the owner may revoke.
        let _ = revoke_any(
            State(app.clone()),
            Extension(admin.clone()),
            Path(admin_client),
            scope(false),
        )
        .await
        .unwrap();
        assert!(listed(&app, &admin, false).await.is_empty());
        assert_eq!(listed(&app, &admin, true).await, vec![catalog_client]);
    }

    /// Through `offer`: a route mismatch and an agent lock are refused, an acknowledged
    /// unsandboxed route takes another person's chat, and the client list shows the routes.
    #[tokio::test]
    async fn offers_follow_routes_and_agent_locks() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let db = Db::open(&app.store).await.unwrap();
        let admin = json!({"_user_id":"admin"});
        let (_, secret) = paired(&app, &admin, false).await;
        let b = bridge();
        let other = caller(
            &db,
            &secret,
            json!([{"id":"other","provider":"claude_bridge","sandbox":"on"}]),
        )
        .await;
        let locked = caller(&db, &secret, json!([{"id":"main","provider":"claude_bridge","sandbox":"on","agents":["someone_else"]}])).await;
        let open = caller(
            &db,
            &secret,
            json!([{"id":"main","provider":"claude_bridge","sandbox":"off-acknowledged"}]),
        )
        .await;
        let id = queue(&db, &other.link, "main").await;
        assert!(offer(&app, &db, &other, None, &b).await.unwrap().is_none());
        assert!(offer(&app, &db, &locked, None, &b).await.unwrap().is_none());
        let offered = offer(&app, &db, &open, None, &b).await.unwrap().unwrap();
        assert_eq!(offered["call"]["id"], json!(id));
        mark_seen(&app, &db, &open).await.unwrap();
        let listed = clients_any(State(app.clone()), Extension(admin), scope(false))
            .await
            .unwrap()
            .0;
        let route = &listed["clients"][0]["routes"][0];
        assert_eq!(
            (route["sandbox"].as_str(), route["sandboxed"].as_bool()),
            (Some("off-acknowledged"), Some(false))
        );
    }

    /// Discovery model ids come only from the caller's own paired clients (plus, for an
    /// administrator, the catalog's), and the stored routes keep the reported models.
    #[tokio::test]
    async fn detected_models_follow_the_callers_links() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let db = Db::open(&app.store).await.unwrap();
        let admin = json!({"_user_id":"admin"});
        let bob = member(&app, "modelsbob").await;
        let (_, admin_secret) = paired(&app, &admin, false).await;
        let (_, catalog_secret) = paired(&app, &admin, true).await;
        let (_, bob_secret) = paired(&app, &bob, false).await;
        let provider = webagent_models::provider::ProviderId::OpencodeBridge;
        assert!(detected_models(&app, &admin, provider)
            .await
            .unwrap()
            .is_empty());
        let report = |models: Value| json!([{"id":"oc","provider":"opencode_bridge","sandbox":"on","models":models}]);
        let admin_caller = caller(
            &db,
            &admin_secret,
            report(json!(["opencode/own", "opencode/shared"])),
        )
        .await;
        mark_seen(&app, &db, &admin_caller).await.unwrap();
        let catalog_caller = caller(
            &db,
            &catalog_secret,
            report(json!(["opencode/shared", "opencode/catalog"])),
        )
        .await;
        mark_seen(&app, &db, &catalog_caller).await.unwrap();
        let bob_caller = caller(&db, &bob_secret, report(json!(["opencode/bob"]))).await;
        mark_seen(&app, &db, &bob_caller).await.unwrap();
        // Limits apply to every agent: only administrators' and the catalog's computers set them.
        assert!(sets_facts(&app, &db, &admin_caller.link).await.unwrap());
        assert!(sets_facts(&app, &db, &catalog_caller.link).await.unwrap());
        assert!(!sets_facts(&app, &db, &bob_caller.link).await.unwrap());
        assert!(!sets_facts(&app, &db, "unknown").await.unwrap());
        assert_eq!(
            detected_models(&app, &admin, provider).await.unwrap(),
            vec![
                "opencode/own".to_owned(),
                "opencode/shared".to_owned(),
                "opencode/catalog".to_owned()
            ]
        );
        assert_eq!(
            detected_models(&app, &bob, provider).await.unwrap(),
            vec!["opencode/bob".to_owned()]
        );
        assert!(detected_models(
            &app,
            &admin,
            webagent_models::provider::ProviderId::ClaudeBridge
        )
        .await
        .unwrap()
        .is_empty());
        let listed = clients_any(State(app.clone()), Extension(bob), scope(false))
            .await
            .unwrap()
            .0;
        assert_eq!(
            listed["clients"][0]["routes"][0]["models"],
            json!(["opencode/bob"])
        );
    }

    /// Retention: stale calls, orphan bodies and expired pairing codes are deleted.
    #[tokio::test]
    async fn the_sweep_deletes_stale_calls_and_expired_codes() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let db = Db::open(&app.store).await.unwrap();
        let b = bridge();
        let at = now();
        let id = queue(&db, "link", "main").await;
        let key = format!("{CALLS}link:{id}");
        let mut old = db.get(&key).await.unwrap().unwrap();
        old["created"] = json!(at - b.unclaimed_call_seconds - 1);
        db.put(&key, &old).await.unwrap();
        let fresh = queue(&db, "link", "main").await;
        db.put("body:link:gone", &json!({"body":{}})).await.unwrap();
        db.put(
            &format!("{PAIRINGS}expired"),
            &json!({"link":"link","expires":at - 1}),
        )
        .await
        .unwrap();
        db.put(
            &format!("{PAIRINGS}valid"),
            &json!({"link":"link","expires":at + 60}),
        )
        .await
        .unwrap();
        let before = db.revision().await.unwrap();
        sweep_now(&db, at, &b).await.unwrap();
        assert!(db.get(&key).await.unwrap().is_none());
        assert!(db.get(&body_key(&key)).await.unwrap().is_none());
        assert!(db.get("body:link:gone").await.unwrap().is_none());
        assert!(db
            .get(&format!("{CALLS}link:{fresh}"))
            .await
            .unwrap()
            .is_some());
        assert!(db
            .get(&format!("{PAIRINGS}expired"))
            .await
            .unwrap()
            .is_none());
        assert!(db.get(&format!("{PAIRINGS}valid")).await.unwrap().is_some());
        // Removing a call moved the revision the waiting sides watch.
        assert!(db.revision().await.unwrap() > before);
    }
}
