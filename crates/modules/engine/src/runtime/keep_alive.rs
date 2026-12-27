//! Experimental keep-alive: shortly before a session's provider cache times out, resend its
//! last request with a tiny question appended, so the provider keeps the cached start.
//! Nothing is saved to history. A bridge that can fork answers from a fork of the chat's
//! harness session, so the chat's own session is not changed either; one that cannot takes
//! the ping in the chat's session, which its client keeps out of the conversation it tracks.
//!
//! Three records per session live in its owner's database, so pings survive a restart:
//! `keep_alive:{sid}` (timing), `keep_alive_request:{sid}` (the last request) and
//! `keep_alive_visit:{sid}` (written by the app when the user opens the session). Each holds
//! `session_id`, so deleting the session erases them.
use super::{config, models::ModelRecords, ports::*, Runtime};
use crate::context::abilities::Catalog;
use crate::context_compaction::KeepAlive;
use crate::ports::*;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::time::Duration;
use webagent_models::provider::ProviderSelection;

/// How long before the cache timeout a ping goes out (at most half the timeout).
const LEAD: Duration = Duration::from_secs(120);
/// How often the service looks for sessions due a ping.
pub const TICK: Duration = Duration::from_secs(30);
/// The appended question; its answer is dropped.
const PING: &str = "Keep-alive check: reply with just ok. Do not call tools.";

pub fn timing_key(session: &str) -> String {
    format!("keep_alive:{session}")
}
pub fn request_key(session: &str) -> String {
    format!("keep_alive_request:{session}")
}
pub fn visit_key(session: &str) -> String {
    format!("keep_alive_visit:{session}")
}

/// One session's last request, kept only while its agent has keep-alive on.
pub struct Request {
    pub run_id: String,
    pub agent_id: String,
    pub selection: ProviderSelection,
    pub input: Vec<Value>,
    pub tools: Vec<Value>,
    pub instructions: String,
    pub effort: Option<String>,
    /// The run without its history, for credential lookup.
    pub token_run: Value,
    pub timeout: Duration,
}

/// Held while a session's timing is saved and while the service reads an account's timings and
/// stores its next check, so a timing saved meanwhile is never left without its deadline.
static TIMINGS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Save a real model call's request for later pings. The account's `account_due` row comes
/// first, so the service never misses a saved timing (a crash between leaves only an early
/// look).
pub async fn record(store: &impl ScopedStorage, session: &str, mut request: Request, now: u64) {
    if let Some(run) = request.token_run.as_object_mut() {
        run.remove("input");
        run.remove("_activity_items");
    }
    let saved = json!({"session_id":session,"selection":request.selection,"input":request.input,
        "tools":request.tools,"instructions":request.instructions,"effort":request.effort,
        "token_run":request.token_run});
    let timing = json!({"session_id":session,"run_id":request.run_id,"agent_id":request.agent_id,
        "timeout_seconds":request.timeout.as_secs(),"last_call":now,"real_call":now,"visit":false});
    let due = now.saturating_add(ping_after(request.timeout).as_secs());
    let _timings = TIMINGS.lock().await;
    let result = async {
        crate::due::earlier(
            store.application_pool(),
            store.current_user_id(),
            crate::due::KEEP_ALIVE,
            due,
        )
        .await?;
        store.put(&request_key(session), &saved).await?;
        store.put(&timing_key(session), &timing).await
    }
    .await;
    if let Err(error) = result {
        tracing::warn!(session_id = %session, error = %error, "keep-alive request not saved");
    }
}

/// What the session's state says about pinging.
#[derive(Debug, PartialEq, Eq)]
pub enum State {
    /// The run is live; a real call will refresh the cache.
    Live,
    /// The user dismissed the session's flag: stop for good.
    Dismissed,
    /// Settled; whether this state's switch is on.
    Settled(bool),
}

pub fn state(settings: &KeepAlive, run: &Value, session: &Value) -> State {
    if session["flag_dismissed"] == true {
        return State::Dismissed;
    }
    State::Settled(match run["status"].as_str().unwrap_or("") {
        "completed" => match session["flag"].as_str() {
            Some("needs_input" | "waiting") => settings.needs_input,
            Some("failed") => settings.error,
            _ => settings.completed,
        },
        "waiting_approval" => settings.needs_input,
        "stopped" | "cancelled" => settings.stopped,
        "failed" | "paused" | "rejected" | "unavailable" => settings.error,
        _ => return State::Live,
    })
}

#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    Wait,
    Ping,
    Stop,
}

/// When a ping is due after the last call: the lead before the timeout, at most half of it.
fn ping_after(timeout: Duration) -> Duration {
    timeout.saturating_sub(LEAD.min(timeout / 2))
}

/// Decide one session at `now` (Unix seconds). A visit overrides an off state switch and
/// the limit, never a dismissed flag; nothing pings once the cache is already gone.
pub fn decide(timing: &Value, now: u64, limit: Duration, state: &State) -> Action {
    let timeout = Duration::from_secs(timing["timeout_seconds"].as_u64().unwrap_or(0));
    let since =
        |field: &str| Duration::from_secs(now.saturating_sub(timing[field].as_u64().unwrap_or(0)));
    let idle = since("last_call");
    if timeout.is_zero() || idle >= timeout || *state == State::Dismissed {
        return Action::Stop;
    }
    if idle < ping_after(timeout) {
        return Action::Wait;
    }
    let visit = timing["visit"] == true;
    match state {
        State::Settled(on) if visit || (*on && since("real_call") < limit) => Action::Ping,
        // Live runs refresh the cache themselves; an off switch or a passed limit waits until
        // the cache is gone, so a visit can still ping.
        _ => Action::Wait,
    }
}

fn earliest(next: &mut Option<u64>, at: u64) {
    *next = Some(next.map_or(at, |n| n.min(at)));
}

/// A visit counts while the cache is still warm: it lets the next due ping go out.
pub fn apply_visit(timing: &mut Value, visit_at: u64) {
    let timeout = timing["timeout_seconds"].as_u64().unwrap_or(0);
    let last = timing["last_call"].as_u64().unwrap_or(0);
    if visit_at >= last && visit_at < last.saturating_add(timeout) {
        timing["visit"] = json!(true);
    }
}

/// Whether a ping failed because the bridge cannot fork the chat's harness session.
pub fn unforkable(error: &str) -> bool {
    error.contains("cannot be forked")
}

/// The ping request: the last request with the question appended, so every byte before
/// it matches what the provider cached.
pub fn ping_input(input: &[Value]) -> Vec<Value> {
    let mut input = input.to_vec();
    input.push(json!({"role":"user","content":PING}));
    input
}

/// One line per ping in the server log, beside the `model call cache` lines.
pub fn log_ping(session: &str, run_id: &str, visit: bool, response: &anyhow::Result<Value>) {
    match response {
        Ok(value) => {
            let usage = &value["usage"];
            tracing::info!(
                session_id = %session,
                run_id = %run_id,
                visit,
                input_tokens = usage["input_tokens"]
                    .as_u64()
                    .or_else(|| usage["prompt_tokens"].as_u64())
                    .unwrap_or(0),
                cached_tokens = super::background_compaction::cached_tokens(value).unwrap_or(0),
                "keep-alive ping"
            );
        }
        Err(error) => {
            tracing::info!(session_id = %session, run_id = %run_id, error = %error, "keep-alive ping failed");
        }
    }
}

impl<
        S: ScopedStorage
            + ModelRecords
            + ChatEffects
            + AdmissionEffects
            + NotificationEffects
            + UsageEffects
            + RunObservation
            + RunPresentation,
        C: config::SchemaCatalog,
        B: Catalog,
        A: super::actions::Actions<S> + Clone + PartialEq,
        H: ChatAuthority<S>,
        M: ModuleBindings<S>,
        X: AgentPolicy<S>
            + NativePolicy
            + CredentialBindings<S>
            + super::native::NativeDispatch<S, C, B, H::Binding>,
    > Runtime<S, C, B, A, H, M, X>
{
    /// Ping saved sessions shortly before their cache times out, until the loop stops. The
    /// first pass reads every account (timings saved before deadlines existed); after it, each
    /// tick opens only accounts whose keep-alive deadline in `app.db` has passed.
    pub fn keep_alive_service(self) -> impl std::future::Future<Output = ()> + Send {
        async move {
            let app = self;
            let mut every = true;
            loop {
                tokio::select! {
                    () = app.stop.cancelled() => break,
                    () = tokio::time::sleep(TICK) => {}
                }
                let pool = ScopedStorage::application_pool(app.store.records()).clone();
                let users = if every {
                    app.user_ids(true).await
                } else {
                    crate::due::passed(&pool, crate::due::KEEP_ALIVE, crate::now()).await
                };
                let Ok(users) = users else {
                    continue;
                };
                let mut complete = true;
                // One account at a time, so idle account databases can be closed meanwhile.
                for user in users {
                    let view = match app.for_user_view(&user).await {
                        Ok(view) => view,
                        // A deleted or unreadable account keeps no deadline.
                        Err(_) if !every => {
                            let _ =
                                crate::due::set(&pool, &user, crate::due::KEEP_ALIVE, None).await;
                            continue;
                        }
                        Err(error) => {
                            tracing::warn!(%error, "Account skipped: its storage could not be opened");
                            continue;
                        }
                    };
                    if let Err(error) = view.keep_alive_tick().await {
                        complete = false;
                        tracing::warn!(error = %error, "keep-alive scan failed");
                    }
                }
                every = every && !complete;
            }
        }
    }

    /// One pass over one account's saved sessions, then store when it next needs a look.
    async fn keep_alive_tick(&self) -> anyhow::Result<()> {
        let _timings = TIMINGS.lock().await;
        let next = self.keep_alive_sessions().await;
        // A failed pass looks again on the next tick.
        let at = match &next {
            Ok(next) => *next,
            Err(_) => Some(crate::now()),
        };
        crate::due::set(
            ScopedStorage::application_pool(self.store.records()),
            crate::ports::Records::current_user_id(self.store.records()),
            crate::due::KEEP_ALIVE,
            at,
        )
        .await?;
        next.map(|_| ())
    }

    /// Ping or stop each saved session that is due; returns the earliest next check of the
    /// sessions still kept (`None`: nothing left to ping).
    async fn keep_alive_sessions(&self) -> anyhow::Result<Option<u64>> {
        let mut next: Option<u64> = None;
        let keys: Vec<String> =
            sqlx::query_scalar("SELECT key FROM docs WHERE key >= ? AND key < ?")
                .bind("keep_alive:")
                .bind("keep_alive;")
                .fetch_all(ScopedStorage::user_pool(self.store.records()))
                .await?;
        let mut settings: HashMap<String, Option<KeepAlive>> = HashMap::new();
        let now = crate::now();
        for key in keys {
            let Some(mut timing) = self.store.get(&key).await? else {
                continue;
            };
            // A stub kept by an earlier version: delete it with the rest (C6).
            if timing["stopped"] == true {
                let session = timing["session_id"].as_str().unwrap_or_default().to_owned();
                self.keep_alive_stop(&session).await?;
                continue;
            }
            // Looked at again when its ping is due, or on the next tick once that has passed.
            let timeout = Duration::from_secs(timing["timeout_seconds"].as_u64().unwrap_or(0));
            let session = timing["session_id"].as_str().unwrap_or_default().to_owned();
            let agent = timing["agent_id"].as_str().unwrap_or_default().to_owned();
            if !settings.contains_key(&agent) {
                let value =
                    crate::context_compaction::agent_thresholds(self.store.records(), &agent)
                        .await
                        .ok()
                        .flatten()
                        .and_then(|thresholds| thresholds.keep_alive)
                        .filter(|keep| keep.enabled);
                settings.insert(agent.clone(), value);
            }
            let Some(keep) = settings[&agent] else {
                self.keep_alive_stop(&session).await?;
                continue;
            };
            if let Some(visit) = self.store.get(&visit_key(&session)).await? {
                if let Some(at) = visit["at"].as_u64().filter(|at| *at > 0) {
                    apply_visit(&mut timing, at);
                    self.store
                        .put(&visit_key(&session), &json!({"session_id":session,"at":0}))
                        .await?;
                }
            }
            let run_id = timing["run_id"].as_str().unwrap_or_default().to_owned();
            // The newest run, not the one behind the saved request: a new message's run counts
            // as live from admission, before its first model call saves a new request. Only
            // its status is needed, read from the plain run index (an approval wait the user
            // steered is indexed `parked`).
            let newest = self.store.newest_run_id(&session).await?;
            let status: Option<String> =
                sqlx::query_scalar("SELECT status FROM run_index WHERE id=?")
                    .bind(newest.as_deref().unwrap_or(&run_id))
                    .fetch_optional(ScopedStorage::user_pool(self.store.records()))
                    .await?;
            let run = match status.as_deref() {
                Some("parked") => json!({"status":"waiting_approval"}),
                Some(status) => json!({ "status": status }),
                None => Value::Null,
            };
            let record = self
                .store
                .get(&format!("session:{session}"))
                .await?
                .unwrap_or(Value::Null);
            let limit =
                Duration::from_secs(60 * keep.limit_minutes.min(KeepAlive::MAX_LIMIT_MINUTES));
            let last_call = timing["last_call"].as_u64().unwrap_or(0);
            match decide(&timing, now, limit, &state(&keep, &run, &record)) {
                Action::Stop => self.keep_alive_stop(&session).await?,
                Action::Wait => {
                    earliest(
                        &mut next,
                        last_call
                            .saturating_add(ping_after(timeout).as_secs())
                            .max(now),
                    );
                    if timing["visit"] == true {
                        self.store.put(&key, &timing).await?;
                    }
                }
                Action::Ping => {
                    earliest(&mut next, now.saturating_add(ping_after(timeout).as_secs()));
                    let visit = timing["visit"] == true;
                    timing["last_call"] = json!(now);
                    timing["visit"] = json!(false);
                    self.store.put(&key, &timing).await?;
                    let Some(saved) = self.store.get(&request_key(&session)).await? else {
                        continue;
                    };
                    let app = self.clone();
                    tokio::spawn(async move {
                        let response = app.keep_alive_ping(&session, &saved).await;
                        log_ping(&session, &run_id, visit, &response);
                        if response.is_ok() {
                            app.keep_alive_warmed(&session, &saved).await;
                        }
                        // A bridge that cannot fork the chat (no harness session yet, or the
                        // chat's request has since changed) would fail every later ping too.
                        if let Err(error) = &response {
                            if unforkable(&error.to_string()) {
                                if let Err(error) = app.keep_alive_stop(&session).await {
                                    tracing::warn!(session_id = %session, error = %error, "keep-alive stop failed");
                                }
                            }
                        }
                    });
                }
            }
        }
        Ok(next)
    }

    /// Stop pinging a session: delete its timing, its saved conversation copy and its visit
    /// mark (C6; they used to stay as stubs). A later model call records them again.
    async fn keep_alive_stop(&self, session: &str) -> anyhow::Result<()> {
        for key in [
            timing_key(session),
            request_key(session),
            visit_key(session),
        ] {
            self.store.delete(&key).await?;
        }
        Ok(())
    }

    /// A ping that answered kept its model's cache warm: it counts as the chat's last call, in
    /// this process and in the stored record every loop process reads (D16).
    async fn keep_alive_warmed(&self, session: &str, saved: &Value) {
        let model = super::cache_estimate::model_key(&saved["selection"]);
        super::cache_estimate::touch(session, &model);
        let call = super::cache_estimate::stored_call(&model, crate::now());
        let key = super::cache_estimate::stored_key(session);
        if let Err(error) = self.store.put(&key, &call).await {
            tracing::warn!(session_id = %session, error = %error, "keep-alive warmth not stored");
        }
    }

    /// Send one ping; a bridge answers from a fork of the chat's session where it can fork.
    async fn keep_alive_ping(&self, session: &str, saved: &Value) -> anyhow::Result<Value> {
        let selection: ProviderSelection = serde_json::from_value(saved["selection"].clone())?;
        let input: Vec<Value> = serde_json::from_value(saved["input"].clone())?;
        let tools: Vec<Value> = serde_json::from_value(saved["tools"].clone())?;
        let instructions = saved["instructions"].as_str().unwrap_or_default();
        let cancel = self.stop.child_token();
        let prepared = crate::provider::CallDraft::new(
            &selection,
            ping_input(&input),
            tools,
            session,
            instructions,
        )
        .with_reasoning_effort(saved["effort"].as_str())
        // A harness that can fork answers from a fork of the chat's session; one that cannot
        // takes the ping in the chat's own session, as a closing call it does not record.
        .with_bridge_fork(selection.provider.bridge_forks())
        .with_bridge_closing(selection.provider.is_bridge() && !selection.provider.bridge_forks())
        .prepare(
            crate::ports::AgentMetadata::root(self.store.records()),
            &cancel,
        )
        .await?;
        let mut run = saved["token_run"].clone();
        run["call_kind"] = json!("other");
        let tokens = self.tokens_for(&selection, &run).await?;
        let ready = prepared
            .bind_credentials(&tokens, &cancel)?
            .with_response_start(super::failure::response_start(&run));
        let (sender, mut receiver) = tokio::sync::mpsc::channel::<String>(32);
        let drain = tokio::spawn(async move { while receiver.recv().await.is_some() {} });
        let response = self.provider.dispatch(ready, sender, cancel).await;
        let _ = drain.await;
        response
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> KeepAlive {
        serde_json::from_value(json!({"enabled":true})).unwrap()
    }

    #[test]
    fn defaults_ping_completed_and_waiting_sessions_only() {
        let s = settings();
        assert_eq!(s.limit_minutes, 240);
        let open = json!({});
        let of = |status: &str| state(&s, &json!({"status":status}), &open);
        assert_eq!(of("completed"), State::Settled(true));
        assert_eq!(of("waiting_approval"), State::Settled(true));
        assert_eq!(of("stopped"), State::Settled(false));
        assert_eq!(of("failed"), State::Settled(false));
        assert_eq!(of("running"), State::Live);
        assert_eq!(
            of("queued"),
            State::Live,
            "a new message waits for its own call"
        );
        let flagged = |flag: &str| state(&s, &json!({"status":"completed"}), &json!({"flag":flag}));
        assert_eq!(flagged("needs_input"), State::Settled(true));
        assert_eq!(
            flagged("failed"),
            State::Settled(false),
            "an agent's failed flag is an error"
        );
        let dismissed = json!({"flag":"needs_input","flag_dismissed":true});
        assert_eq!(
            state(&s, &json!({"status":"completed"}), &dismissed),
            State::Dismissed
        );
    }

    #[test]
    fn pings_go_out_before_the_timeout_and_stop_once_the_cache_is_gone() {
        assert_eq!(
            ping_after(Duration::from_secs(3600)),
            Duration::from_secs(3480)
        );
        assert_eq!(ping_after(Duration::from_secs(60)), Duration::from_secs(30));
        let hour = Duration::from_secs(3600);
        let timing =
            json!({"timeout_seconds":3600,"last_call":1000,"real_call":1000,"visit":false});
        let on = State::Settled(true);
        assert_eq!(decide(&timing, 1000 + 3000, hour * 4, &on), Action::Wait);
        assert_eq!(decide(&timing, 1000 + 3500, hour * 4, &on), Action::Ping);
        assert_eq!(
            decide(&timing, 1000 + 3600, hour * 4, &on),
            Action::Stop,
            "cache gone"
        );
        assert_eq!(
            decide(&timing, 1000 + 3500, hour * 4, &State::Live),
            Action::Wait
        );
        assert_eq!(
            decide(&timing, 1000 + 3500, hour * 4, &State::Dismissed),
            Action::Stop
        );
        let old = json!({"timeout_seconds":3600,"last_call":1000,"real_call":0,"visit":false});
        assert_eq!(
            decide(&old, 1000 + 3500, Duration::from_secs(60), &on),
            Action::Wait,
            "past the limit"
        );
        assert_eq!(
            decide(&timing, 1000 + 3500, hour, &State::Settled(false)),
            Action::Wait,
            "switch off"
        );
    }

    #[test]
    fn a_visit_while_warm_allows_one_ping_past_switches_and_limit() {
        let mut timing =
            json!({"timeout_seconds":3600,"last_call":1000,"real_call":0,"visit":false});
        apply_visit(&mut timing, 1000 + 3600);
        assert_eq!(
            timing["visit"], false,
            "after the cache timeout a visit is too late"
        );
        apply_visit(&mut timing, 1000 + 300);
        assert_eq!(timing["visit"], true);
        let limit = Duration::from_secs(60);
        assert_eq!(
            decide(&timing, 1000 + 3500, limit, &State::Settled(false)),
            Action::Ping
        );
        assert_eq!(
            decide(&timing, 1000 + 3500, limit, &State::Dismissed),
            Action::Stop
        );
        assert!(unforkable(
            "Bridge client failed: the chat's session cannot be forked: no harness session yet"
        ));
        assert!(!unforkable("Bridge client failed: upstream timeout"));
        let input = ping_input(&[json!({"role":"user","content":"hi"})]);
        assert_eq!(input.len(), 2);
        assert_eq!(input[1]["content"], PING);
    }
}
