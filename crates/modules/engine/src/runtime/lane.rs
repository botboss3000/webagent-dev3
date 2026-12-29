//! Bounded ephemeral specialized-model calls (voice, image and prompt proposals). No answer
//! enters durable chat: deltas are discarded and only the bounded final text is returned.
use super::models::ModelRecords;
use super::ports::{
    AgentPolicy, ChatAuthority, ModuleBindings, RunObservation, RunPresentation, ScopedStorage,
};
use super::{config, Runtime};
use crate::ports::{AdmissionEffects, ChatEffects, NotificationEffects, UsageEffects};
use anyhow::anyhow;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;
use tokio::sync::mpsc;
use webagent_models::catalog_switch::CatalogBlocked;
use webagent_models::model_selection::{
    FailoverState, FailureKind, ModelRole, NextAction, SelectionPlan,
};
use webagent_models::provider::{ProviderFailure, ProviderSelection};

/// HTTP-facing class of a lane rejection; the API layer maps it to a status code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LaneStatus {
    BadRequest,
    NotFound,
    Conflict,
    GatewayTimeout,
    BadGateway,
}

#[derive(Debug)]
pub enum LaneError {
    /// A rejection with a public message.
    Rejected(LaneStatus, &'static str),
    /// The model call did not complete. The error may mark a archived session.
    Dispatch(anyhow::Error),
    /// Storage or authority failure outside the model call.
    Internal(anyhow::Error),
}

impl From<anyhow::Error> for LaneError {
    fn from(error: anyhow::Error) -> Self {
        Self::Internal(error)
    }
}

/// A model that cannot be used now, with `general` as its public message unless the agent
/// owner's catalog switch refused it, which has its own text for the reader.
fn refused(error: &anyhow::Error, general: &'static str) -> LaneError {
    let text = CatalogBlocked::in_error(error).map_or(general, CatalogBlocked::text);
    LaneError::Rejected(LaneStatus::Conflict, text)
}

const SESSION_NOT_FOUND: &str = "Session not found";
const DEADLINE: Duration = Duration::from_secs(90);
const MAX_ANSWER_BYTES: usize = 32768;

/// The bridge sessions this process's lane calls run in now.
static IN_FLIGHT: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

/// The bridge session of one lane call, its own while the call runs (#658): in the chat's session
/// the harness would lose the chat's state and the tool calls of a reply in progress. Calls of
/// one chat can overlap (voice, attachments, Scout, the critical guard), so each takes the
/// lowest free number; later calls reuse the few names, as a harness may keep a server per
/// session. The name is a folder on the bridge computer, so it has no `:`.
struct SideSession(String);

impl SideSession {
    fn take(sid: &str) -> Self {
        // The API and the account's loop each count their own calls.
        let process = crate::partition::own().map_or("api", |_| "loop");
        let mut taken = IN_FLIGHT.lock().unwrap_or_else(PoisonError::into_inner);
        let mut slot = 0_usize;
        loop {
            let name = format!("{sid}-side-{process}-{slot}");
            if taken.insert(name.clone()) {
                return Self(name);
            }
            slot += 1;
        }
    }
}

impl Drop for SideSession {
    fn drop(&mut self) {
        IN_FLIGHT
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.0);
    }
}

impl<
        S: ScopedStorage
            + ChatEffects
            + AdmissionEffects
            + NotificationEffects
            + UsageEffects
            + RunObservation
            + RunPresentation
            + ModelRecords,
        C: config::SchemaCatalog,
        B: Send + Sync,
        A: Send + Sync,
        H: ChatAuthority<S>,
        M: ModuleBindings<S>,
        X: AgentPolicy<S>,
    > Runtime<S, C, B, A, H, M, X>
{
    /// Pins the requested media role to an active session's execution epoch and agent after
    /// checking shutdown and model availability.
    pub async fn lane_run(&self, sid: &str, role: ModelRole) -> Result<Value, LaneError> {
        if self.shutoff().await? {
            return Err(LaneError::Rejected(
                LaneStatus::Conflict,
                "Global shutoff is active",
            ));
        }
        let session =
            self.store
                .get(&format!("session:{sid}"))
                .await?
                .ok_or(LaneError::Rejected(
                    LaneStatus::BadRequest,
                    SESSION_NOT_FOUND,
                ))?;
        if session["status"] != "active" {
            return Err(LaneError::Rejected(LaneStatus::NotFound, SESSION_NOT_FOUND));
        }
        let agent = self.chat.agent_id(self.store.records(), sid).await?;
        let mut plan = self
            .models()
            .agent_model_catalog(&agent)
            .await?
            .resolve_role(&agent, role)
            .map_err(|_| {
                LaneError::Rejected(
                    LaneStatus::Conflict,
                    "Configure and connect the required model role for this agent",
                )
            })?;
        self.pin_model_plan_in(&mut plan, Some(sid))
            .await
            .map_err(|error| refused(&error, "Required model is unavailable"))?;
        let mut run = json!({
            "agent_id": agent,
            "session_id": sid,
            "session_execution_epoch": session["execution_epoch"].as_u64().unwrap_or(0),
            "selection_plan": plan,
            "failover_state": FailoverState::default(),
        });
        // These models also write replies; here they help a tool or an upload.
        if matches!(role, ModelRole::Standard | ModelRole::Voice) {
            run["call_kind"] = json!("helper");
        }
        Ok(run)
    }

    /// Rechecks session/agent identity and the pinned epoch, then the current candidate. Asks
    /// nothing that decides only over a new call (the owner's catalog switch), so it is the
    /// check for an answer already received.
    async fn lane_candidate(&self, run: &Value) -> Result<ProviderSelection, LaneError> {
        let sid = run["session_id"].as_str().unwrap_or("");
        self.chat.agent_id(self.store.records(), sid).await?;
        if let Some(epoch) = run["session_execution_epoch"].as_u64() {
            let current = self.store.get(&format!("session:{sid}")).await?;
            if !current.is_some_and(|s| s["execution_epoch"].as_u64().unwrap_or(0) == epoch) {
                return Err(LaneError::Rejected(LaneStatus::NotFound, SESSION_NOT_FOUND));
            }
        }
        let candidate = self
            .run_candidate(run)
            .await
            .map_err(|_| LaneError::Rejected(LaneStatus::Conflict, "Model access changed"))?
            .ok_or(LaneError::Rejected(
                LaneStatus::Conflict,
                "Model unavailable",
            ))?;
        Ok(ProviderSelection {
            provider: candidate.transport.provider_id(),
            model: candidate.upstream_model,
        })
    }

    /// [`Self::lane_candidate`] and its authorized credentials, for a new call.
    pub async fn lane_selection(
        &self,
        run: &Value,
    ) -> Result<(ProviderSelection, Value), LaneError> {
        let selection = self.lane_candidate(run).await?;
        let tokens = self
            .tokens_for(&selection, run)
            .await
            .map_err(|error| refused(&error, "Connect the required model provider"))?;
        Ok((selection, tokens))
    }

    /// Returns bounded private media text under session-epoch supervision and a 90-second
    /// deadline. Prepares the provider projection before admission, then fences current
    /// model/component authority across the first network poll.
    pub fn lane_answer<'a>(
        &'a self,
        run: &'a Value,
        input: Vec<Value>,
        instructions: &'a str,
    ) -> impl std::future::Future<Output = Result<String, LaneError>> + Send + 'a {
        self.lane_answer_gated(run, input, instructions, false)
    }

    /// [`Self::lane_answer`], where `gate_held` leaves the dispatch gate alone: for a caller
    /// that holds it, or must not wait for it (the critical tool guard). A failed model call
    /// follows the pinned plan's backup policy like a chat run: same-model retries after the
    /// standard waits, then the role's Models-page backups, on a cursor local to this call.
    pub fn lane_answer_gated<'a>(
        &'a self,
        run: &'a Value,
        input: Vec<Value>,
        instructions: &'a str,
        gate_held: bool,
    ) -> impl std::future::Future<Output = Result<String, LaneError>> + Send + 'a {
        Box::pin(async move {
            let plan: SelectionPlan = serde_json::from_value(run["selection_plan"].clone())
                .map_err(|error| LaneError::Internal(error.into()))?;
            let policy = plan.policy();
            let mut state: FailoverState =
                serde_json::from_value(run["failover_state"].clone()).unwrap_or_default();
            let mut attempt = run.clone();
            loop {
                attempt["failover_state"] = json!(state);
                let error = match self
                    .lane_attempt(&attempt, input.clone(), instructions, gate_held)
                    .await
                {
                    Err(LaneError::Dispatch(error)) => error,
                    other => return other,
                };
                let typed = error.downcast_ref::<ProviderFailure>();
                let kind = typed.map_or(FailureKind::Protocol, |typed| typed.kind);
                // A provider failure of this call marks its model inactive; a billing refusal,
                // malformed request or cut-off reply never does.
                if CatalogBlocked::in_error(&error).is_none()
                    && !typed.is_some_and(|failure| failure.response_started)
                    && !state.response_started
                {
                    if let Some(reason) = webagent_models::health::failure_health_reason(
                        kind,
                        state.retries >= policy.same_model_retries,
                    ) {
                        if let Some(candidate) = plan.candidates.get(state.candidate_index) {
                            let target = webagent_models::health::candidate_target(candidate);
                            if let Err(error) =
                                self.models().record_model_failure(&target, reason).await
                            {
                                tracing::warn!(%error, "Model health record was not saved");
                            }
                        }
                    }
                }
                // The answer is private text with no effects, so a cut-off call may be retried.
                match state.failed(&plan, kind, &policy) {
                    NextAction::Retry => {
                        let wait = super::failure::retry_delay(
                            &policy,
                            &state,
                            typed.and_then(|typed| typed.retry_after),
                        );
                        tokio::select! {
                            _ = self.stop.cancelled() => return Err(LaneError::Dispatch(error)),
                            _ = tokio::time::sleep(Duration::from_secs(wait)) => {}
                        }
                    }
                    NextAction::Backup => {}
                    NextAction::Terminal => return Err(LaneError::Dispatch(error)),
                }
            }
        })
    }

    /// One media model call on the run's current candidate.
    fn lane_attempt<'a>(
        &'a self,
        run: &'a Value,
        input: Vec<Value>,
        instructions: &'a str,
        gate_held: bool,
    ) -> impl std::future::Future<Output = Result<String, LaneError>> + Send + 'a {
        // Keep the complete media state machine on the heap: callers otherwise embed both
        // credential-selection futures and their dispatch fence. Borrowing preserves
        // session_operation cancellation without a detached task.
        Box::pin(async move {
            let (selection, tokens) = self.lane_selection(run).await?;
            let sid = run["session_id"].as_str().unwrap_or("");
            let root = crate::ports::AgentMetadata::root(self.store.records());
            let (tx, mut rx) = mpsc::channel(16);
            let drain = tokio::spawn(async move { while rx.recv().await.is_some() {} });
            let cancel = self.stop.child_token();
            // Elsewhere the chat's id stays the prompt cache key.
            let side = selection
                .provider
                .is_bridge()
                .then(|| SideSession::take(sid));
            let call = async {
                // Component IPC completes before the final session/model authority check.
                let engine_revision = crate::components::catalog()?.revision.clone();
                let engine_controls = crate::components::controls(root)?.revision;
                let prepared = crate::model_client::CallDraft::new(
                    &selection,
                    input,
                    vec![],
                    side.as_ref().map_or(sid, |side| side.0.as_str()),
                    instructions,
                )
                .with_fresh_history()
                .prepare(root, &cancel)
                .await?;
                let dispatch_guard = if gate_held {
                    None
                } else {
                    Some(self.step_hold(run["id"].as_str().unwrap_or_default()).await)
                };
                let (current, _) = self
                    .lane_selection(run)
                    .await
                    .map_err(|_| anyhow!("Model access changed"))?;
                if current != selection || self.shutoff().await? {
                    return Err(anyhow!("Model access changed"));
                }
                if cancel.is_cancelled()
                    || crate::components::catalog()?.revision != engine_revision
                    || crate::components::controls(root)?.revision != engine_controls
                    || !crate::components::component_available(root, crate::components::PROJECTION)
                {
                    return Err(anyhow!("Provider component or authority changed"));
                }
                // Poll the actual transport once while authority writers remain fenced.
                let mut completion = Box::pin(async {
                    let ready = prepared
                        .bind_credentials(&tokens, &cancel)?
                        .with_response_start(super::failure::response_start(run));
                    self.provider.dispatch(ready, tx, cancel.clone()).await
                });
                let mut immediate = None;
                futures_util::future::poll_fn(|cx| {
                    if let std::task::Poll::Ready(result) =
                        std::future::Future::poll(completion.as_mut(), cx)
                    {
                        immediate = Some(result);
                    }
                    std::task::Poll::Ready(())
                })
                .await;
                drop(dispatch_guard);
                match immediate {
                    Some(result) => result,
                    None => completion.await,
                }
            };
            let result =
                tokio::time::timeout(DEADLINE, self.session_operation(sid, cancel.clone(), call))
                    .await;
            cancel.cancel();
            drain.abort();
            let result = result
                .map_err(|_| {
                    LaneError::Rejected(
                        LaneStatus::GatewayTimeout,
                        "Voice or image model timed out",
                    )
                })?
                .map_err(LaneError::Dispatch)?;
            // The answer is paid for: a catalog switch turned off meanwhile does not discard it.
            self.lane_candidate(run).await?;
            let answer = result["output"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|item| item["type"] == "message")
                .flat_map(|item| item["content"].as_array().into_iter().flatten())
                .filter_map(|part| part["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n");
            if answer.trim().is_empty() || answer.len() > MAX_ANSWER_BYTES {
                return Err(LaneError::Rejected(
                    LaneStatus::BadGateway,
                    "Model returned no bounded answer",
                ));
            }
            Ok(answer)
        })
    }
}
