//! Manager reviews and scheduling compose concrete Models services with exact owner effects.
use crate::{
    decision_settings, incoming_message, limits, settings,
    storage::{RecordEffects, Repository},
    verdict, Verdict,
};
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use sqlx::SqlitePool;
use std::{
    future::Future,
    path::PathBuf,
    sync::{atomic::AtomicBool, Arc},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::sync::{Mutex, RwLock};
use tokio_util::sync::CancellationToken;
use webagent_models::{
    decision, model_selection, provider,
    runtime::{Runtime as Models, SessionAuthority},
    storage::{Repository as ModelRepository, RuntimeStorage},
    transport::{CallDraft, Projection, Provider},
};
// rustc #100013: retain the same statically dispatched future behind its promised Send contract.
pub(crate) fn send_future<F: Future + Send>(future: F) -> impl Future<Output = F::Output> + Send {
    future
}
/// One model, while a backup is left to ask.
const MODEL_TIME: Duration = Duration::from_secs(17);
/// The longest wait before asking the same model again.
const RETRY_WAIT: Duration = Duration::from_secs(4);
/// No further call starts with less time left than this.
const LEAST_TIME: Duration = Duration::from_secs(3);
/// No model of the job answered; also the reason kept with the review.
pub(crate) const NO_VERDICT: &str = "No review model gave a verdict";
pub(crate) const TIMED_OUT: &str = "Manager operation timed out";
/// `record["by"]`: which model of the job is asked now, and in the end which one decided.
const BY_DECISION: &str = "decision";
const BY_TEXT: &str = "text";
/// The job `record` now asks, with the fields holding its pinned plan and the model asked. A
/// record without `by` asks the text model.
fn asked_job(record: &Value) -> (model_selection::ModelRole, &'static str, &'static str) {
    if record["by"] == BY_DECISION {
        (
            model_selection::ModelRole::ReviewDecision,
            "decision_plan",
            "decision_state",
        )
    } else {
        (
            model_selection::ModelRole::Manager,
            "selection_plan",
            "failover_state",
        )
    }
}
/// Polls `call` once while `guard` still fences authority writers, then lets them go on.
async fn start_under<G, T>(guard: G, call: impl Future<Output = T>) -> T {
    let mut call = Box::pin(call);
    let mut immediate = None;
    futures_util::future::poll_fn(|cx| {
        if let std::task::Poll::Ready(result) = call.as_mut().poll(cx) {
            immediate = Some(result);
        }
        std::task::Poll::Ready(())
    })
    .await;
    drop(guard);
    match immediate {
        Some(result) => result,
        None => call.await,
    }
}
pub(crate) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
/// Actual Chat-scoped resources, returned by the existing owner after resolving the trusted requester.
pub struct SessionScope<C, A> {
    pub storage: C,
    pub user_pool: SqlitePool,
    pub agent_pool: SqlitePool,
    pub owner_id: String,
    pub agent_id: String,
    pub actor: String,
    pub session: String,
    pub can_write: bool,
    pub authority: A,
}
/// Existing Chat/Modules owner operations only; no Manager or Models decisions live here.
pub trait ReviewAuthority<C: RuntimeStorage + RecordEffects>:
    SessionAuthority + Clone + Send + Sync + 'static
{
    fn session_scope<'a>(
        &'a self,
        sid: &'a str,
        requester: &'a str,
    ) -> impl Future<Output = Result<SessionScope<C, Self>>> + Send + 'a;
    fn modules_binding<'a>(
        &'a self,
        run: &'a Value,
    ) -> impl Future<Output = Result<()>> + Send + 'a;
    fn session_operation<'a, T: Send + 'a>(
        &'a self,
        sid: &'a str,
        cancel: CancellationToken,
        operation: impl Future<Output = Result<T>> + Send + 'a,
    ) -> impl Future<Output = Result<T>> + Send + 'a;
}
pub trait Engine: Projection + Clone + Send + Sync + 'static {
    fn snapshot(&self) -> Result<(String, u64)>;
    fn current(&self, snapshot: &(String, u64)) -> Result<bool>;
}
/// Trusted composition clones existing handles; construction grants no authority and creates no resources.
#[derive(Clone)]
pub struct Runtime<C: RuntimeStorage + RecordEffects, A: ReviewAuthority<C>, P: Engine> {
    pub root: PathBuf,
    pub user_pool: SqlitePool,
    pub app_pool: SqlitePool,
    pub agent_pool: SqlitePool,
    pub owner: String,
    pub agent: String,
    pub actor: String,
    pub session: Option<String>,
    pub storage: C,
    pub authority: A,
    pub engine: P,
    pub provider: Provider,
    pub gate: Arc<webagent_gate::Gate>,
    pub refresh: Arc<Mutex<()>>,
    pub login: Arc<RwLock<Option<Value>>>,
    pub stop: CancellationToken,
    pub ready: Arc<AtomicBool>,
    /// Set only for [`Self::try_message`]: what was said before, as its caller gives it. There is
    /// then no stored review or saved setting to hold the call against.
    pub trial: Option<Vec<incoming_message::Earlier>>,
}
impl<C: RuntimeStorage + RecordEffects, A: ReviewAuthority<C>, P: Engine> Runtime<C, A, P> {
    pub fn repository(&self) -> Repository<'_, C> {
        Repository::new(&self.user_pool, &self.storage)
    }
    pub(crate) fn model_repository(&self) -> ModelRepository<'_, C> {
        ModelRepository::new(
            &self.root,
            &self.app_pool,
            &self.agent_pool,
            &self.agent,
            &self.owner,
            &self.storage,
        )
    }
    fn models(&self) -> Models<'_, C> {
        Models::new(
            self.model_repository(),
            &self.provider,
            &self.gate,
            &self.refresh,
            &self.login,
            &self.stop,
        )
    }
    pub(crate) async fn shutoff(&self) -> Result<bool> {
        Ok(self
            .storage
            .read_document("control")
            .await?
            .unwrap_or(json!({"shutoff":true}))["shutoff"]
            .as_bool()
            .unwrap_or(true))
    }
    pub(crate) async fn run_candidate(
        &self,
        run: &Value,
    ) -> Result<Option<model_selection::Candidate>> {
        self.authority.modules_binding(run).await?;
        {
            let models = self.models();
            send_future(models.run_candidate(run, &self.authority)).await
        }
    }
    async fn tokens_for(
        &self,
        selection: &provider::ProviderSelection,
        run: &Value,
    ) -> Result<Value> {
        self.authority.modules_binding(run).await?;
        {
            let models = self.models();
            send_future(models.tokens_for(selection, run, &self.authority)).await
        }
    }
    fn requester<'a>(&'a self, record: &'a Value) -> &'a str {
        record["run"]["requester_user_id"]
            .as_str()
            .unwrap_or(&self.owner)
    }
    pub(crate) async fn review_scope(&self, record: &Value) -> Result<Self> {
        let sid = record["session_id"]
            .as_str()
            .ok_or_else(|| anyhow!("Review session missing"))?;
        if record["run"]["session_id"].as_str() != Some(sid)
            || record["run"]["agent_id"] != record["agent_id"]
        {
            return Err(anyhow!("Review identity mismatch"));
        }
        // On the built-in Designer the person it works for pays (`billing_link::payer`). Without
        // a recorded one the review would run as the account that keeps the chat.
        if record["agent_id"] == webagent_configuration::designer::AGENT
            && record["run"]["requester_user_id"]
                .as_str()
                .is_none_or(str::is_empty)
        {
            return Err(anyhow!("Review requester missing"));
        }
        let access = self
            .authority
            .session_scope(sid, self.requester(record))
            .await?;
        if !access.can_write
            || access.agent_id != record["agent_id"].as_str().unwrap_or("")
            || access.owner_id != self.owner
        {
            return Err(anyhow!("Review authority changed"));
        }
        Ok(Self {
            root: self.root.clone(),
            user_pool: access.user_pool,
            app_pool: self.app_pool.clone(),
            agent_pool: access.agent_pool,
            owner: access.owner_id,
            agent: access.agent_id,
            actor: access.actor,
            session: Some(access.session),
            storage: access.storage,
            authority: access.authority,
            engine: self.engine.clone(),
            provider: self.provider.clone(),
            gate: self.gate.clone(),
            refresh: self.refresh.clone(),
            login: self.login.clone(),
            stop: self.stop.clone(),
            ready: self.ready.clone(),
            trial: self.trial.clone(),
        })
    }
    pub(crate) async fn participation_authorized(&self, record: &Value) -> Result<()> {
        if !self
            .storage
            .participation_allows_run(&record["run"])
            .await?
        {
            return Err(anyhow!("Agent participation changed"));
        }
        if !self.storage.requester_claim_ready(&record["run"]).await? {
            return Err(anyhow!("Requester run quota changed"));
        }
        self.review_scope(record).await?;
        Ok(())
    }
    /// A model call's identity for the review model `record` now points at.
    pub fn system_proxy(&self, record: &Value) -> Value {
        let (_, plan, state) = asked_job(record);
        json!({"agent_id":record["agent_id"],"session_id":record["session_id"],
  "requester_user_id":record["run"]["requester_user_id"].as_str().unwrap_or(&self.actor),"participation_generation":record["run"]["participation_generation"],"selection_plan":record[plan],"failover_state":record[state]})
    }
    pub async fn prepare(&self, agent: &str) -> Result<Option<Value>> {
        let (settings, settings_revision) = settings::snapshot(&self.repository(), agent).await?;
        if !settings.enabled {
            return Ok(None);
        }
        let plan = self
            .pinned_plan(agent, model_selection::ModelRole::Manager)
            .await?;
        Ok(Some(
            json!({"settings":settings,"settings_revision":settings_revision,"selection_plan":plan,"failover_state":model_selection::FailoverState::default(),"decision_plan":self.decision_plan(agent).await}),
        ))
    }
    /// The decision model and backups asked first; none when the job has none this review may use.
    async fn decision_plan(&self, agent: &str) -> Option<model_selection::SelectionPlan> {
        self.pinned_plan(agent, model_selection::ModelRole::ReviewDecision)
            .await
            .ok()
    }
    /// The model and backups `agent`'s reviews use now for `role`.
    async fn pinned_plan(
        &self,
        agent: &str,
        role: model_selection::ModelRole,
    ) -> Result<model_selection::SelectionPlan> {
        let mut plan = self
            .model_repository()
            .agent_model_catalog(agent)
            .await?
            .resolve_role(agent, role)?;
        self.models()
            .pin_model_plan(
                &mut plan,
                &self.actor,
                self.session.as_deref(),
                &self.authority,
            )
            .await?;
        Ok(plan)
    }
    /// What a review with `criteria` decides about `message` after the `trial` conversation, with
    /// the live request, models, backups and time limits, and what its decision model said (see
    /// [`Self::decide`]). Nothing is stored. A message no model answers never passes.
    pub async fn try_message(
        &self,
        agent: &str,
        id: &str,
        criteria: &str,
        limits: limits::Chosen,
        message: &str,
    ) -> Result<(Verdict, Value)> {
        if self.trial.is_none() {
            return Err(anyhow!("Not a trial review"));
        }
        let settings = crate::configuration::IncomingMessage {
            enabled: true,
            criteria: criteria.to_owned(),
            limits,
            ..Default::default()
        };
        settings.validate()?;
        let plan = self
            .pinned_plan(agent, model_selection::ModelRole::Manager)
            .await?;
        let mut record = json!({"id":id,"agent_id":agent,"session_id":self.session.as_deref().unwrap_or(""),"run":{"requester_user_id":self.actor},
            "message":{"content":message},"settings":settings,"selection_plan":plan,"failover_state":model_selection::FailoverState::default(),"decision_plan":self.decision_plan(agent).await});
        let verdict = self.review(&mut record).await?;
        Ok((verdict, record["decision"].take()))
    }
    /// The review's settings are still the agent's, and its sender may still write.
    pub(crate) async fn unchanged(&self, record: &Value) -> Result<()> {
        if self.trial.is_some() {
            if self.shutoff().await? {
                return Err(anyhow!("Manager settings or authority changed"));
            }
            return Ok(());
        }
        self.participation_authorized(record).await?;
        let pinned = crate::configuration::IncomingMessage::stored(&record["settings"])?;
        let (current, revision) = settings::snapshot(
            &self.repository(),
            record["agent_id"].as_str().unwrap_or(""),
        )
        .await?;
        if self.shutoff().await?
            || current != pinned
            || revision != record["settings_revision"].as_u64().unwrap_or(0)
        {
            return Err(anyhow!("Manager settings or authority changed"));
        }
        Ok(())
    }
    /// The model the review now asks still serves the job; other Models page edits do not matter.
    pub(crate) async fn assigned(&self, record: &Value) -> Result<()> {
        let agent = record["agent_id"].as_str().unwrap_or("");
        let (role, plan, state) = asked_job(record);
        let plan: model_selection::SelectionPlan = serde_json::from_value(record[plan].clone())?;
        let state: model_selection::FailoverState = serde_json::from_value(record[state].clone())?;
        let live = self
            .model_repository()
            .agent_model_catalog(agent)
            .await?
            .resolve_role(agent, role)?;
        let asked = plan.candidates.get(state.candidate_index);
        if asked.is_none_or(|asked| !live.offers(&asked.entry_id)) {
            return Err(anyhow!("Manager model assignment changed"));
        }
        Ok(())
    }
    /// [`Self::judge`] within the review's time. When no model answered at all and the owner
    /// chose to pass such messages on, the message is acceptable with `not_reviewed` set.
    ///
    /// A refused, unreadable or broken-off answer never passes, nor a message a model could not
    /// take (too long): the message can cause that itself.
    pub async fn review(&self, record: &mut Value) -> Result<Verdict> {
        let limit = Duration::from_secs(45);
        let judged = tokio::time::timeout(limit, Box::pin(self.judge(record))).await;
        let error = match judged {
            Ok(Ok(verdict)) => return Ok(verdict),
            Ok(Err(error)) => error,
            Err(_) => anyhow!(TIMED_OUT),
        };
        let unanswered = [NO_VERDICT, TIMED_OUT].contains(&error.to_string().as_str());
        let own_doing = record["answered"] == true || record["not_taken"] == true;
        if !unanswered || own_doing || record["settings"]["allow_unreviewed"] != true {
            return Err(error);
        }
        self.unchanged(record).await?;
        self.assigned(record).await?;
        self.run_candidate(&record["run"]).await?;
        record["failure"] = json!(crate::scheduler::note_failure(record, &error));
        record["not_reviewed"] = json!(true);
        Ok(Verdict::Acceptable)
    }
    /// Asks the job's decision model first ([`Self::decide`]). When that leaves the message open,
    /// asks the text model, then its backups when one gives no usable verdict.
    /// `record` keeps the model asked last (`failover_state`) and the usage of every answer.
    pub fn judge<'a>(
        &'a self,
        record: &'a mut Value,
    ) -> impl Future<Output = Result<Verdict>> + Send + 'a + use<'a, C, A, P> {
        async move {
            // At most 38 seconds, inside the 45 its callers allow.
            let limits = limits::of(record);
            let until = tokio::time::Instant::now() + Duration::from_secs(limits.seconds.into());
            self.unchanged(record).await?;
            let pinned = crate::configuration::IncomingMessage::stored(&record["settings"])?;
            let mut earlier = {
                let id = record["id"].as_str().unwrap_or("");
                let sid = record["session_id"].as_str().unwrap_or("");
                let writer = record["message"]["author_id"].as_str().unwrap_or("");
                match &self.trial {
                    Some(typed) => typed.clone(),
                    None => send_future(self.storage.earlier_messages(sid, id, writer)).await?,
                }
            };
            incoming_message::keep_newest(&mut earlier, limits.earlier as usize);
            if let Some(verdict) = self
                .decide(record, &pinned.criteria, &earlier, &limits)
                .await
            {
                return Ok(verdict);
            }
            let plan: model_selection::SelectionPlan =
                serde_json::from_value(record["selection_plan"].clone())?;
            let mut state: model_selection::FailoverState =
                serde_json::from_value(record["failover_state"].clone())?;
            let mut policy = plan.policy();
            policy.same_model_retries = policy.same_model_retries.min(1);
            let instructions = incoming_message::instructions(&pinned.criteria, record);
            let pictures = if incoming_message::has_pictures(record) {
                send_future(self.storage.review_pictures(record)).await?
            } else {
                Vec::new()
            };
            let input = incoming_message::input(record, &earlier, &pictures);
            let mut calls = 0;
            loop {
                record["failover_state"] = json!(state);
                let left = until.saturating_duration_since(tokio::time::Instant::now());
                let backup = state.candidate_index + 1 < plan.candidates.len();
                let limit = if backup { left.min(MODEL_TIME) } else { left };
                // A folder name on a bridge computer, so it has no `:`.
                let mut call_id = format!("manager-{}", record["id"].as_str().unwrap_or(""));
                if calls > 0 {
                    call_id.push_str(&format!("-{calls}"));
                }
                calls += 1;
                let answer = {
                    let asked = &*record;
                    let call = self.ask(asked, input.clone(), &instructions, &call_id);
                    tokio::time::timeout(limit, Box::pin(send_future(call))).await
                };
                // Why this model gave no verdict, when the answer itself says so.
                let mut unreadable = None;
                // Which failures end the review, and which let another call try.
                let (kind, asked_wait, wait) = match answer {
                    Ok(Ok(response)) => {
                        self.storage.record_usage(record, &response);
                        let asked = &plan.candidates[state.candidate_index];
                        // The text only: pictures are no text tokens.
                        let sent = instructions.len() + incoming_message::text_len(&input);
                        self.used(record, asked, &response, sent).await;
                        match verdict::read(&response) {
                            Err(error) => unreadable = Some(error),
                            Ok(verdict) => {
                                self.still_valid(record, verdict).await?;
                                return Ok(verdict);
                            }
                        }
                        record["answered"] = json!(true);
                        (model_selection::FailureKind::Transient, None, false)
                    }
                    Ok(Err(error)) => {
                        use model_selection::FailureKind as Kind;
                        let failure = error
                            .downcast_ref::<webagent_models::transport::ProviderFailure>()
                            .map(|failure| match (failure.kind, failure.http_status) {
                                // The account may not use this model. No model read the message.
                                (Kind::PolicyRejected, Some(403)) => {
                                    (Kind::InvalidCredentials, failure.retry_after)
                                }
                                (kind, _) => {
                                    // It started to answer and broke off, as at its output limit.
                                    if kind == Kind::Protocol && failure.response_started {
                                        record["answered"] = json!(true);
                                    }
                                    (kind, failure.retry_after)
                                }
                            });
                        match failure {
                            // Access, settings or the app changed.
                            None => return Err(error),
                            Some((Kind::PolicyRejected, _)) => {
                                record["answered"] = json!(true);
                                return Err(error);
                            }
                            Some((Kind::Cancelled, _)) => return Err(error),
                            // Another model may read what this one could not.
                            Some((
                                Kind::Protocol | Kind::MalformedRequest | Kind::ContextLimit,
                                _,
                            )) => {
                                record["not_taken"] = json!(true);
                                (Kind::ModelUnavailable, None, false)
                            }
                            Some((kind, retry_after)) => (kind, retry_after, true),
                        }
                    }
                    Err(_) => (model_selection::FailureKind::ModelUnavailable, None, false),
                };
                let mut pause = Duration::ZERO;
                let mut next = state.failed(&plan, kind, &policy);
                if next == model_selection::NextAction::Retry && wait {
                    pause = Duration::from_secs(policy.delay(state.retries, asked_wait, now()));
                    if pause > RETRY_WAIT {
                        // Too long for someone waiting for a verdict: on to a backup.
                        pause = Duration::ZERO;
                        next = state.failed(&plan, kind, &policy);
                    }
                }
                let left = until.saturating_duration_since(tokio::time::Instant::now());
                if next == model_selection::NextAction::Terminal || left < pause + LEAST_TIME {
                    return Err(unreadable.unwrap_or_else(|| anyhow!(NO_VERDICT)));
                }
                tokio::time::sleep(pause).await;
            }
        }
    }
    /// A late result never grants access after revocation or a criteria edit.
    async fn still_valid(&self, record: &Value, verdict: Verdict) -> Result<()> {
        self.unchanged(record).await?;
        self.assigned(record).await?;
        self.run_candidate(&self.system_proxy(record)).await?;
        if verdict == Verdict::Acceptable && self.trial.is_none() {
            self.run_candidate(&record["run"]).await?;
        }
        Ok(())
    }
    /// The verdict of the job's decision model, or of its first backup that answers, when it is
    /// sure enough; `None` leaves the message to the text model. `record["decision"]` keeps the
    /// model, what it said and how sure it was, the milliseconds this took and, when the text
    /// model has to decide, why.
    async fn decide(
        &self,
        record: &mut Value,
        criteria: &str,
        earlier: &[incoming_message::Earlier],
        limits: &limits::Limits,
    ) -> Option<Verdict> {
        let plan: model_selection::SelectionPlan =
            serde_json::from_value(record["decision_plan"].clone()).ok()?;
        let seconds = decision_settings::Settings::live().seconds;
        let started = tokio::time::Instant::now();
        let until = started + Duration::from_secs(seconds.min(limits.seconds.into()));
        record["by"] = json!(BY_DECISION);
        record["decision"] = json!({});
        let mut open = "the decision model did not answer";
        let mut decided = None;
        for index in 0..plan.candidates.len() {
            record["decision_state"] = json!(model_selection::FailoverState {
                candidate_index: index,
                ..Default::default()
            });
            let answer = {
                let call = self.ask_decision(record, criteria, earlier, until);
                tokio::time::timeout_at(until, Box::pin(send_future(call))).await
            };
            let choice = match answer {
                Err(_) => {
                    open = "the decision model took too long";
                    break;
                }
                // Its backup may answer. What changed for the review stops the text model too.
                Ok(Err(_)) => continue,
                Ok(Ok(None)) => {
                    open = "the message is too long for the decision model";
                    continue;
                }
                Ok(Ok(Some(choice))) => choice,
            };
            // Read by a model: what follows is no outage that lets it pass unreviewed.
            record["answered"] = json!(true);
            record["decision"] = json!({"model":plan.candidates[index].upstream_model,
                "choice":choice.choice,"confidence":choice.confidence});
            decided = match verdict::sure(&choice, limits) {
                Some(verdict) if self.still_valid(record, verdict).await.is_ok() => Some(verdict),
                Some(_) => {
                    open = "the review's settings or access changed";
                    None
                }
                None => {
                    open = "the decision model was not sure";
                    None
                }
            };
            break;
        }
        record["decision"]["elapsed_ms"] = json!(started.elapsed().as_millis() as u64);
        if decided.is_none() {
            record["decision"]["left_open"] = json!(open);
            record["by"] = json!(BY_TEXT);
        }
        decided
    }
    /// One question to the decision model `record` now points at; `None` when the message does
    /// not fit it.
    async fn ask_decision(
        &self,
        record: &Value,
        criteria: &str,
        earlier: &[incoming_message::Earlier],
        until: tokio::time::Instant,
    ) -> Result<Option<decision::Choice>> {
        let proxy = self.system_proxy(record);
        self.assigned(record).await?;
        let candidate = self
            .run_candidate(&proxy)
            .await?
            .ok_or_else(|| anyhow!("Decision model required"))?;
        let selection = provider::ProviderSelection {
            provider: candidate.transport.provider_id(),
            model: candidate.upstream_model.clone(),
        };
        let tokens = self.tokens_for(&selection, &proxy).await?;
        // May wait on the self-hosted models' relay, so before the app-wide gate is taken.
        let reads = decision::request_limit(&selection).await?;
        let Some(body) =
            incoming_message::question(&selection.model, criteria, record, earlier, reads)
        else {
            return Ok(None);
        };
        let call = async {
            let dispatch_guard = self.gate.lock().await;
            self.unchanged(record).await?;
            self.assigned(record).await?;
            let current = self.run_candidate(&proxy).await?;
            if current.is_none_or(|now| {
                now.transport.provider_id() != selection.provider
                    || now.upstream_model != selection.model
            }) {
                return Err(anyhow!("Manager settings or authority changed"));
            }
            let limit = until.saturating_duration_since(tokio::time::Instant::now());
            let asked = decision::ask_selected(&self.provider, &selection, &tokens, &body, limit);
            let mut choices = start_under(dispatch_guard, asked).await?;
            // Decision models report no usage.
            self.used(record, &candidate, &Value::Null, body.to_string().len())
                .await;
            choices
                .remove(incoming_message::QUESTION)
                .map(Some)
                .ok_or_else(|| anyhow!("Decision answer missing"))
        };
        if self.trial.is_some() {
            return send_future(call).await;
        }
        let cancel = self.stop.child_token();
        let _ended = cancel.clone().drop_guard();
        send_future(self.authority.session_operation(
            record["session_id"].as_str().unwrap_or(""),
            cancel.clone(),
            send_future(call),
        ))
        .await
    }
    /// Counts one answered call of `candidate` for the agent's owner.
    async fn used(
        &self,
        record: &Value,
        candidate: &model_selection::Candidate,
        response: &Value,
        sent: usize,
    ) {
        let call = crate::ReviewCall {
            entry: &candidate.entry_id,
            model: &candidate.upstream_model,
            response,
            sent,
        };
        let agent = record["agent_id"].as_str().unwrap_or("");
        send_future(self.storage.review_used(agent, &call)).await;
    }
    /// One call to the text model `record` now points at.
    async fn ask(
        &self,
        record: &Value,
        input: Vec<Value>,
        instructions: &str,
        call_id: &str,
    ) -> Result<Value> {
        let proxy = self.system_proxy(record);
        // A role removal/reassignment withdraws the pending gate even if its connection survives.
        self.assigned(record).await?;
        let candidate = self
            .run_candidate(&proxy)
            .await?
            .ok_or_else(|| anyhow!("System model required"))?;
        let selection = provider::ProviderSelection {
            provider: candidate.transport.provider_id(),
            model: candidate.upstream_model.clone(),
        };
        let tokens = self.tokens_for(&selection, &proxy).await?;
        let cancel = self.stop.child_token();
        // Ends the provider call when this one is dropped by its time limit.
        let _ended = cancel.clone().drop_guard();
        let (tx, mut rx) = tokio::sync::mpsc::channel(8);
        // Deltas are private and discarded; a judge cannot publish a working message.
        let drain = tokio::spawn(async move { while rx.recv().await.is_some() {} });
        let result = {
            let call_candidate = &candidate;
            let call_selection = &selection;
            let call_tokens = &tokens;
            let call_proxy = &proxy;
            let call_cancel = &cancel;
            let call = async move {
                let candidate = call_candidate;
                let selection = call_selection;
                let tokens = call_tokens;
                let proxy = call_proxy;
                let cancel = call_cancel.clone();
                // Complete pure projection before the final admission fence and network poll.
                let engine_snapshot = self.engine.snapshot()?;
                let prepared = CallDraft::new(selection, input, Vec::new(), call_id, instructions)
                    .with_fresh_history()
                    .prepare(&self.engine, &cancel)
                    .await?;
                let dispatch_guard = self.gate.lock().await;
                self.unchanged(record).await?;
                self.assigned(record).await?;
                let current = self
                    .run_candidate(proxy)
                    .await?
                    .ok_or_else(|| anyhow!("System model required"))?;
                if current.transport.provider_id() != selection.provider
                    || current.upstream_model != selection.model
                    || current.entry_id != candidate.entry_id
                {
                    return Err(anyhow!("Manager settings or authority changed"));
                }
                if cancel.is_cancelled() || !self.engine.current(&engine_snapshot)? {
                    return Err(anyhow!("Provider component or authority changed"));
                }
                let completion = async {
                    let ready = prepared
                        .bind_credentials(tokens, &cancel)?
                        .with_response_start(
                            webagent_models::backup_policy::response_start_seconds(proxy),
                        );
                    self.provider.dispatch(ready, tx, cancel).await
                };
                start_under(dispatch_guard, completion).await
            };
            if self.trial.is_some() {
                send_future(call).await
            } else {
                send_future(self.authority.session_operation(
                    record["session_id"].as_str().unwrap_or(""),
                    cancel.clone(),
                    send_future(call),
                ))
                .await
            }
        };
        drain.abort();
        result
    }

    pub(crate) async fn pending(&self) -> Result<Vec<Value>> {
        self.storage.list_documents("manager_pending:").await
    }
}
