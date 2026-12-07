//! Estimate how much of a model request repeats the start of the session's previous one on the
//! same model. Providers cache a request's leading bytes, so this shows what could have been
//! cached; compared with the provider's reported cached tokens it tells a request that changed
//! early apart from a provider that dropped its cache. It also tells whether a model's cache is
//! still warm: which model made the session's last call, and when.
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Sessions whose last request fingerprints are kept in memory; older ones are dropped.
const MAX_SESSIONS: usize = 256;

/// One request part: a short content digest and its serialized size in bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Part {
    digest: [u8; 8],
    bytes: usize,
}

/// Fingerprints of one request in the order providers read it.
#[derive(Debug, Clone, Default)]
pub struct Fingerprint {
    tools: Option<Part>,
    instructions: Option<Part>,
    history: Vec<Part>,
}

/// Digest and size of one serialized part.
fn part(bytes: &[u8]) -> Part {
    let hash = Sha256::digest(bytes);
    let mut digest = [0u8; 8];
    digest.copy_from_slice(&hash[..8]);
    Part {
        digest,
        bytes: bytes.len(),
    }
}

/// Serialized JSON bytes of a value; serde_json cannot fail on a `Value`.
fn encoded(value: &impl serde::Serialize) -> Vec<u8> {
    serde_json::to_vec(value).unwrap_or_default()
}

impl Fingerprint {
    /// Fingerprint a request: tool definitions, then instructions, then each history entry.
    pub fn of(schemas: &[Value], instructions: &str, input: &[Value]) -> Self {
        Self {
            tools: Some(part(&encoded(&schemas))),
            instructions: Some(part(&encoded(&instructions))),
            history: input.iter().map(|item| part(&encoded(item))).collect(),
        }
    }

    fn sent_bytes(&self) -> usize {
        self.tools.as_ref().map_or(0, |p| p.bytes)
            + self.instructions.as_ref().map_or(0, |p| p.bytes)
            + self.history.iter().map(|p| p.bytes).sum::<usize>()
    }

    /// Compare with the previous request: bytes of the unchanged leading parts, bytes sent,
    /// and the first part that differs (`appended` when every earlier part is unchanged).
    pub fn estimate(&self, previous: Option<&Fingerprint>) -> Value {
        let sent = self.sent_bytes();
        let Some(previous) = previous else {
            return json!({"matched_bytes":0,"sent_bytes":sent,"first_change":"no_previous_call",
                "first_change_entry":null});
        };
        let mut matched = 0;
        for (label, now, before) in [
            ("tools", &self.tools, &previous.tools),
            ("instructions", &self.instructions, &previous.instructions),
        ] {
            match (now, before) {
                (Some(now), Some(before)) if now == before => matched += now.bytes,
                _ => {
                    return json!({"matched_bytes":matched,"sent_bytes":sent,
                        "first_change":label,"first_change_entry":null})
                }
            }
        }
        for (index, before) in previous.history.iter().enumerate() {
            if self.history.get(index) != Some(before) {
                return json!({"matched_bytes":matched,"sent_bytes":sent,"first_change":"history",
                    "first_change_entry":index});
            }
            matched += before.bytes;
        }
        json!({"matched_bytes":matched,"sent_bytes":sent,"first_change":"appended",
            "first_change_entry":null})
    }
}

/// One model's last dispatched request in a session and when it was sent.
struct LastCall {
    fingerprint: Fingerprint,
    at: Instant,
}

/// A session's model calls this process has seen: each model's last request, and which model
/// made the session's last call.
struct SessionCalls {
    last_model: String,
    calls: HashMap<String, LastCall>,
}

/// The calls of the sessions this process has seen, and those sessions oldest first.
#[derive(Default)]
struct Sessions {
    known: HashMap<String, SessionCalls>,
    order: VecDeque<String>,
}

fn sessions() -> &'static Mutex<Sessions> {
    static SESSIONS: OnceLock<Mutex<Sessions>> = OnceLock::new();
    SESSIONS.get_or_init(Default::default)
}

/// The key a model's calls are kept under (`provider/model`), from a provider selection's
/// JSON (`{"provider", "model"}`).
pub fn model_key(selection: &Value) -> String {
    format!(
        "{}/{}",
        selection["provider"].as_str().unwrap_or(""),
        selection["model"].as_str().unwrap_or("")
    )
}

/// Whether the provider cache still holds a session's history for its next call on a model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Warmth {
    /// That model made the session's last call, within its cache timeout.
    Warm,
    /// The cache is gone: `idle` (past the timeout) or `switch` (another model called last).
    Lost(&'static str),
    /// No call to lose: a new chat, or the first call after a reorder.
    Cold,
    /// Neither a stored last call nor one this process has seen.
    Unknown,
}

/// The session's cache for its next call on `model`. Its stored last call decides when there
/// is one, since every loop process writes and reads it; otherwise the calls this process has
/// seen.
pub fn decide(
    stored: Option<&Value>,
    session: &str,
    model: &str,
    now: u64,
    timeout: Duration,
) -> Warmth {
    match stored {
        Some(stored) => stored_warmth(stored, model, now, timeout),
        None => warmth(session, model, timeout),
    }
}

/// The session's cache for its next call on `model`, from the calls this process has seen.
pub fn warmth(session: &str, model: &str, timeout: Duration) -> Warmth {
    let guard = sessions()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(known) = guard.known.get(session) else {
        return Warmth::Unknown;
    };
    if known.last_model != model {
        return Warmth::Lost("switch");
    }
    match known.calls.get(model) {
        Some(last) if last.at.elapsed() > timeout => Warmth::Lost("idle"),
        Some(_) => Warmth::Warm,
        None => Warmth::Cold,
    }
}

/// Store key of a session's last model call (`{"model", "at"}`), kept across restarts and
/// shared by every loop process.
pub fn stored_key(session: &str) -> String {
    format!("model_cache:{session}")
}

/// The stored record of a model call made at `at` (Unix seconds).
pub fn stored_call(model: &str, at: u64) -> Value {
    json!({"model":model,"at":at})
}

/// The stored record after a reorder: the next call, on `model`, starts cold with no loss
/// pending.
pub fn stored_reset(model: &str) -> Value {
    json!({ "model": model })
}

/// The session's cache for its next call on `model` from its stored last call.
pub fn stored_warmth(stored: &Value, model: &str, now: u64, timeout: Duration) -> Warmth {
    match (stored["model"].as_str(), stored["at"].as_u64()) {
        (None, _) => Warmth::Cold,
        (Some(last), _) if last != model => Warmth::Lost("switch"),
        (Some(_), None) => Warmth::Cold,
        (Some(_), Some(at)) if now.saturating_sub(at) > timeout.as_secs() => Warmth::Lost("idle"),
        (Some(_), Some(_)) => Warmth::Warm,
    }
}

// doc: message-policy#cache
/// After a Fork or Undo (the chat module adds `history_change` to the stored record): the
/// cache is lost (`fork`, `undo`) when the rewritten history cannot reuse it, else `None` and
/// the record's call decides as usual. A rebuilt summary changes the request's beginning;
/// a bridge reuses its harness session only for a fork from the newest reply on a harness
/// whose client copies the session (`ProviderId::bridge_session_copy`: Claude Code, Codex);
/// any other move starts a fresh harness session. API and subscription
/// requests keep their cached beginning.
pub fn history_change(stored: &Value, bridge: bool, session_copy: bool) -> Option<Warmth> {
    let change = match stored["history_change"].as_str()? {
        "fork" => "fork",
        "undo" => "undo",
        _ => return None,
    };
    let carries = stored["checkpoint_reset"] != true
        && (!bridge || (change == "fork" && stored["at_latest"] == true && session_copy));
    (!carries).then_some(Warmth::Lost(change))
}

/// A fold on a bridge whose client keeps no checkpoint session (`bridge_checkpoints`) starts
/// a fresh harness session, so nothing cached is left: the next call does the major reorder.
pub fn fold_loses_cache(bridge: bool, checkpoints: bool) -> bool {
    bridge && !checkpoints
}

/// For a session with no stored last call (a chat older than that record): the cache is gone
/// when its other runs' last activity (Unix seconds) is older than the cache timeout.
pub fn stored_idle(last_at: Option<i64>, now: u64, timeout: Duration) -> Option<&'static str> {
    let last_at = u64::try_from(last_at?).ok()?;
    (now.saturating_sub(last_at) > timeout.as_secs()).then_some("idle")
}

/// Whether the tool definitions changed since this session's last call on `model`, which
/// loses the cache too.
pub fn tools_changed(session: &str, model: &str, schemas: &[Value]) -> bool {
    let guard = sessions()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    guard
        .known
        .get(session)
        .and_then(|known| known.calls.get(model))
        .is_some_and(|last| last.fingerprint.tools != Some(part(&encoded(&schemas))))
}

/// After a reorder: the session's next call, on `model`, starts a fresh comparison with no
/// loss pending.
pub fn reset(session: &str, model: &str) {
    let mut guard = sessions()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let Sessions { known, order } = &mut *guard;
    let fresh = SessionCalls {
        last_model: model.to_owned(),
        calls: HashMap::new(),
    };
    if known.insert(session.to_owned(), fresh).is_none() {
        remember(order, known, session);
    }
}

/// A keep-alive ping on `model` answered: the model's cache is warm as of now and it made the
/// session's last call. Only a request this process already saw is refreshed.
pub fn touch(session: &str, model: &str) {
    let mut guard = sessions()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(known) = guard.known.get_mut(session) {
        if let Some(last) = known.calls.get_mut(model) {
            last.at = Instant::now();
            known.last_model = model.to_owned();
        }
    }
}

/// Note a newly seen session, dropping the oldest beyond [`MAX_SESSIONS`].
fn remember(
    order: &mut VecDeque<String>,
    known: &mut HashMap<String, SessionCalls>,
    session: &str,
) {
    order.push_back(session.to_owned());
    while order.len() > MAX_SESSIONS {
        if let Some(oldest) = order.pop_front() {
            known.remove(&oldest);
        }
    }
}

/// What the loop did between a session's model reply and its next request: when the reply
/// arrived, and how many run saves it made since and how long they took.
struct Between {
    reply: Instant,
    saves: u32,
    save_time: Duration,
}

fn between() -> &'static Mutex<HashMap<String, Between>> {
    static BETWEEN: OnceLock<Mutex<HashMap<String, Between>>> = OnceLock::new();
    BETWEEN.get_or_init(Default::default)
}

/// A model reply arrived for the session: start timing the work before its next request.
pub fn reply_received(session: &str) {
    let mut guard = between().lock().unwrap_or_else(|p| p.into_inner());
    if guard.len() >= MAX_SESSIONS {
        guard.clear();
    }
    guard.insert(
        session.to_owned(),
        Between {
            reply: Instant::now(),
            saves: 0,
            save_time: Duration::ZERO,
        },
    );
}

/// One run save of the session took `took`; counted only between a reply and the next request.
pub fn run_saved(session: &str, took: Duration) {
    let mut guard = between().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(entry) = guard.get_mut(session) {
        entry.saves += 1;
        entry.save_time += took;
    }
}

/// Log the time from the previous model reply to this request, and the saves inside it.
fn log_between(session: &str) {
    let entry = between()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .remove(session);
    if let Some(entry) = entry {
        tracing::info!(session_id=%session, between_ms=entry.reply.elapsed().as_millis() as u64,
            saves=entry.saves, save_ms=entry.save_time.as_millis() as u64, "between model calls");
    }
}

/// Estimate this session's request on `model` against that model's previous one and remember
/// it, and that `model` made the session's last call.
pub fn observe(session: &str, model: &str, current: Fingerprint) -> Value {
    log_between(session);
    let mut guard = sessions()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let Sessions { known, order } = &mut *guard;
    if !known.contains_key(session) {
        remember(order, known, session);
    }
    let calls = known
        .entry(session.to_owned())
        .or_insert_with(|| SessionCalls {
            last_model: model.to_owned(),
            calls: HashMap::new(),
        });
    let estimate = current.estimate(calls.calls.get(model).map(|last| &last.fingerprint));
    calls.last_model = model.to_owned();
    calls.calls.insert(
        model.to_owned(),
        LastCall {
            fingerprint: current,
            at: Instant::now(),
        },
    );
    estimate
}

/// Log one line per model call with the provider's cache figures beside the estimate.
pub fn log_call(session: &str, run_id: &str, run: &Value) {
    let (latest, estimate) = (&run["usage"]["latest"], &run["usage"]["cache_estimate"]);
    tracing::info!(session_id=%session, run_id=%run_id,
        input_tokens=latest["input_tokens"].as_u64(), cached_tokens=latest["cached_input_tokens"].as_u64(),
        cache_write_tokens=latest["cache_write_tokens"].as_u64(),
        matched_bytes=estimate["matched_bytes"].as_u64(), sent_bytes=estimate["sent_bytes"].as_u64(),
        first_change=estimate["first_change"].as_str().unwrap_or(""),
        first_change_entry=estimate["first_change_entry"].as_u64(),
        compactions=run["compactions"].as_u64().unwrap_or(0), "model call cache");
}

/// Log a major reorder in this module, whose info lines the app shows (engine logs are
/// otherwise filtered to warnings).
pub fn log_reorder(session: &str, run_id: &str, reason: &str) {
    tracing::info!(session_id=%session, run_id=%run_id, reason, "context reordered");
}

/// The activity row for one model call: the provider's input and cache figures beside the
/// estimate, shown as a "Model call" row in the chat's activity.
pub fn activity_item(run: &Value) -> Value {
    let (latest, estimate) = (&run["usage"]["latest"], &run["usage"]["cache_estimate"]);
    json!({"type":"model_usage","input_tokens":latest["input_tokens"],
        "output_tokens":latest["output_tokens"],"limits":latest["limits"],
        "cached_input_tokens":latest["cached_input_tokens"],
        "cache_write_tokens":latest["cache_write_tokens"],
        "matched_bytes":estimate["matched_bytes"],"sent_bytes":estimate["sent_bytes"],
        "first_change":estimate["first_change"],"first_change_entry":estimate["first_change_entry"]})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(instructions: &str, history: &[&str]) -> Fingerprint {
        let input: Vec<Value> = history
            .iter()
            .map(|text| json!({"role":"user","content":text}))
            .collect();
        Fingerprint::of(&[json!({"name":"file_read"})], instructions, &input)
    }

    /// Only a bridge without checkpoint sessions loses its cache to a fold.
    #[test]
    fn a_fold_loses_the_cache_only_on_a_bridge_without_checkpoints() {
        assert!(super::fold_loses_cache(true, false));
        assert!(!super::fold_loses_cache(true, true));
        assert!(!super::fold_loses_cache(false, false));
    }

    #[test]
    fn history_change_loses_the_cache_only_when_it_cannot_carry_over() {
        let fork = json!({"model":"m","at":1,"history_change":"fork","at_latest":true});
        assert_eq!(history_change(&fork, false, false), None);
        assert_eq!(history_change(&fork, true, true), None);
        assert_eq!(
            history_change(&fork, true, false),
            Some(Warmth::Lost("fork"))
        );
        let earlier = json!({"history_change":"fork","at_latest":false});
        assert_eq!(
            history_change(&earlier, true, true),
            Some(Warmth::Lost("fork"))
        );
        assert_eq!(history_change(&earlier, false, false), None);
        let undo = json!({"history_change":"undo","checkpoint_reset":false});
        assert_eq!(history_change(&undo, false, false), None);
        assert_eq!(
            history_change(&undo, true, true),
            Some(Warmth::Lost("undo"))
        );
        let rebuilt = json!({"history_change":"undo","checkpoint_reset":true});
        assert_eq!(
            history_change(&rebuilt, false, false),
            Some(Warmth::Lost("undo"))
        );
        assert_eq!(history_change(&json!({"model":"m"}), true, true), None);
    }

    #[test]
    fn appended_history_matches_the_whole_previous_request() {
        let before = request("prompt", &["a", "b"]);
        let now = request("prompt", &["a", "b", "c"]);
        let estimate = now.estimate(Some(&before));
        assert_eq!(estimate["first_change"], "appended");
        assert_eq!(estimate["matched_bytes"], before.sent_bytes());
        assert_eq!(estimate["sent_bytes"], now.sent_bytes());
    }

    #[test]
    fn first_change_names_the_part_that_differs() {
        let before = request("prompt", &["a", "b"]);
        let changed_history = request("prompt", &["a", "summary"]).estimate(Some(&before));
        assert_eq!(changed_history["first_change"], "history");
        assert_eq!(changed_history["first_change_entry"], 1);
        let changed_prompt = request("new prompt", &["a", "b"]).estimate(Some(&before));
        assert_eq!(changed_prompt["first_change"], "instructions");
        assert!(changed_prompt["matched_bytes"].as_u64().unwrap() > 0);
        assert_eq!(
            request("prompt", &[]).estimate(None)["first_change"],
            "no_previous_call"
        );
    }

    #[test]
    fn the_cache_is_lost_after_the_timeout_a_model_switch_or_a_tool_change() {
        let session = format!("cache-reorder-test-{}", uuid::Uuid::new_v4());
        let tools = [json!({"name":"file_read"})];
        let long = Duration::from_secs(3600);
        assert_eq!(warmth(&session, "a/m", long), Warmth::Unknown);
        observe(&session, "a/m", request("p", &["a"]));
        assert_eq!(warmth(&session, "a/m", long), Warmth::Warm);
        assert!(!tools_changed(&session, "a/m", &tools));
        assert!(tools_changed(&session, "a/m", &[]));
        // Another model, or the same one past its timeout, finds no cache.
        assert_eq!(warmth(&session, "b/n", long), Warmth::Lost("switch"));
        std::thread::sleep(Duration::from_millis(5));
        assert_eq!(
            warmth(&session, "a/m", Duration::from_millis(1)),
            Warmth::Lost("idle")
        );
        // After a reorder the next call starts cold, with no loss pending.
        reset(&session, "b/n");
        assert_eq!(warmth(&session, "b/n", Duration::ZERO), Warmth::Cold);
        assert!(!tools_changed(&session, "b/n", &[]));
        observe(&session, "b/n", request("p", &["a"]));
        assert_eq!(warmth(&session, "b/n", long), Warmth::Warm);
        assert_eq!(warmth(&session, "a/m", long), Warmth::Lost("switch"));
    }

    #[test]
    fn after_a_restart_the_stored_last_call_decides() {
        let hour = Duration::from_secs(3600);
        let stored = stored_call("a/m", 1_000);
        assert_eq!(
            stored_warmth(&stored, "a/m", 1_000 + 3600, hour),
            Warmth::Warm
        );
        assert_eq!(
            stored_warmth(&stored, "a/m", 1_000 + 3601, hour),
            Warmth::Lost("idle")
        );
        assert_eq!(
            stored_warmth(&stored, "b/n", 1_000 + 1, hour),
            Warmth::Lost("switch")
        );
        assert_eq!(stored_warmth(&json!({}), "a/m", 5_000, hour), Warmth::Cold);
        // After a reorder the model starts cold; another model still finds the cache lost.
        let reset = stored_reset("a/m");
        assert_eq!(stored_warmth(&reset, "a/m", 5_000, hour), Warmth::Cold);
        assert_eq!(
            stored_warmth(&reset, "b/n", 5_000, hour),
            Warmth::Lost("switch")
        );
        assert_eq!(stored_idle(Some(1_000), 1_000 + 3601, hour), Some("idle"));
        assert_eq!(stored_idle(Some(1_000), 1_000 + 3600, hour), None);
        assert_eq!(stored_idle(None, 5_000, hour), None);
        assert_eq!(stored_idle(Some(-1), 5_000, hour), None);
        assert_eq!(
            model_key(&json!({"provider":"deepseek","model":"flash"})),
            "deepseek/flash"
        );
    }

    /// With several loop processes, this process's memory of a session can be older than a
    /// call another process made since: the stored last call decides whenever there is one.
    #[test]
    fn the_stored_last_call_wins_over_this_process_memory() {
        let session = format!("cache-shared-test-{}", uuid::Uuid::new_v4());
        let short = Duration::from_millis(1);
        observe(&session, "a/m", request("p", &["a"]));
        std::thread::sleep(Duration::from_millis(5));
        assert_eq!(warmth(&session, "a/m", short), Warmth::Lost("idle"));
        // Another process called the same model a moment ago.
        let now = 10_000;
        let other = stored_call("a/m", now);
        let hour = Duration::from_secs(3600);
        assert_eq!(
            decide(Some(&other), &session, "a/m", now, hour),
            Warmth::Warm
        );
        // ...or another model: this process still remembers a/m as the last caller.
        let switched = stored_call("b/n", now);
        assert_eq!(
            decide(Some(&switched), &session, "a/m", now, hour),
            Warmth::Lost("switch")
        );
        // A keep-alive ping refreshes this process's memory of the model's call.
        touch(&session, "a/m");
        assert_eq!(warmth(&session, "a/m", hour), Warmth::Warm);
        // Without a stored record this process's memory decides.
        std::thread::sleep(Duration::from_millis(5));
        assert_eq!(
            decide(None, &session, "a/m", now, short),
            Warmth::Lost("idle")
        );
        let unseen = format!("cache-unseen-test-{}", uuid::Uuid::new_v4());
        assert_eq!(decide(None, &unseen, "a/m", now, hour), Warmth::Unknown);
    }

    #[test]
    fn observe_compares_each_model_with_its_own_previous_request() {
        let session = format!("cache-estimate-test-{}", uuid::Uuid::new_v4());
        assert_eq!(
            observe(&session, "a/m", request("p", &["a"]))["first_change"],
            "no_previous_call"
        );
        assert_eq!(
            observe(&session, "b/n", request("p", &["a", "b"]))["first_change"],
            "no_previous_call"
        );
        assert_eq!(
            observe(&session, "a/m", request("p", &["a", "b"]))["first_change"],
            "appended"
        );
    }
}
