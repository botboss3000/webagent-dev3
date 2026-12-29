//! Engine-owned execution handles. Root roles supply existing resources and distinct owner adapters.
use self::ports::*;
use crate::ports::*;
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{atomic::AtomicBool, Arc},
};
use tokio::sync::{Mutex, RwLock, Semaphore};
use tokio_util::sync::CancellationToken;
pub mod actions;
pub mod auto_plus;
pub mod background;
pub mod background_compaction;
pub mod background_followup;
pub mod batch;
mod block_compaction;
pub mod board_delivery;
pub mod build_tasks;
pub mod cache_estimate;
pub mod call_context;
pub mod components;
pub mod config;
pub mod critical_guard;
pub mod dispatch_timing;
pub mod failure;
pub mod followup;
pub mod health;
pub mod held_write;
pub mod images;
pub mod keep_alive;
pub mod lane;
pub mod local_time;
pub mod model_health;
pub mod models;
pub mod native;
pub mod offered;
pub mod outside;
pub mod parked;
pub mod policy;
pub mod ports;
pub mod recovery;
pub mod resume;
pub mod revision_shadow;
pub mod run;
pub mod scheduler;
pub mod scope;
pub mod scout;
pub mod shadow_sampling;
pub mod skill_sync;
pub mod speakers;
pub mod step_counters;
mod turn_flag;
pub mod watchdog;
#[cfg(any(test, feature = "test-support"))]
pub mod window_probe;

/// RUN-SAVE A4: a step's own copy of its run, held from the moment its save committed, with
/// the run counter that save's transaction read right after the write. Only
/// [`HeldRun::after_save`] makes one, from the value the save just left in the caller's hands
/// (exactly the committed document), and the value cannot be changed while held. Spent only by
/// [`Runtime::run_reusing`], which checks the counter afresh.
pub struct HeldRun {
    value: Value,
    counter: i64,
}

impl HeldRun {
    /// Hold `run` right after a counted save that returned `counter`
    /// (`Repository::save_run_counted`: `Some` only when `run` equals the stored document and
    /// the run is not finished; `None`: nothing to hold).
    pub fn after_save(run: Value, counter: Option<i64>) -> Option<Self> {
        counter.map(|counter| Self {
            value: run,
            counter,
        })
    }

    /// The held copy when `counter`, the run's counter read afresh, is the one its save read;
    /// `None` (the copy is dropped) for any other counter or an unreadable one.
    pub fn if_current(self, counter: Option<i64>) -> Option<Value> {
        (counter == Some(self.counter)).then_some(self.value)
    }
}
pub use scope::Scope;
/// These are the existing shared identities, created once by root composition.
#[derive(Clone)]
pub struct Handles<C: config::SchemaCatalog> {
    pub control_dir: PathBuf,
    pub runtime: Arc<RwLock<config::Config<C>>>,
    pub runtime_path: PathBuf,
    pub compaction_config_path: PathBuf,
    pub gate: Arc<webagent_gate::Gate>,
    pub active: Arc<Mutex<HashMap<String, CancellationToken>>>,
    pub slots: Arc<Semaphore>,
    pub ready: Arc<AtomicBool>,
    pub stop: CancellationToken,
}
#[derive(Clone)]
pub struct Runtime<S, C: config::SchemaCatalog, B, A, H: ChatAuthority<S>, M, X> {
    pub(crate) handles: Handles<C>,
    pub(crate) store: Scope<S>,
    pub(crate) abilities: Arc<B>,
    pub(crate) provider: crate::model_client::Provider,
    pub(crate) refresh: Arc<Mutex<()>>,
    pub(crate) login: Arc<RwLock<Option<Value>>>,
    pub(crate) chat_actor: Option<String>,
    pub(crate) chat_access: Option<H::Binding>,
    pub(crate) actions: A,
    pub(crate) chat: H,
    pub(crate) modules: M,
    pub(crate) native: X,
    pub(crate) tool_socket: PathBuf,
    pub(crate) build_socket: PathBuf,
}
impl<S, C: config::SchemaCatalog, B, A, H: ChatAuthority<S>, M, X> std::ops::Deref
    for Runtime<S, C, B, A, H, M, X>
{
    type Target = Handles<C>;
    fn deref(&self) -> &Self::Target {
        &self.handles
    }
}
impl<
        S: ScopedStorage
            + ChatEffects
            + AdmissionEffects
            + NotificationEffects
            + UsageEffects
            + RunObservation
            + RunPresentation,
        C: config::SchemaCatalog,
        B,
        A,
        H: ChatAuthority<S>,
        M,
        X,
    > Runtime<S, C, B, A, H, M, X>
{
    /// The loop gate's hold for a step of run `id` (account-locks R1, [`webagent_gate::Gate::lock_step`]).
    /// Every step lock goes through here or [`Self::step_hold_on`].
    #[track_caller]
    pub fn step_hold<'a>(
        &'a self,
        id: &'a str,
    ) -> impl std::future::Future<Output = webagent_gate::StepHold<'a>> + Send + 'a {
        let site = std::panic::Location::caller();
        self.step_hold_at(&self.handles.gate, id, site)
    }
    /// [`Self::step_hold`] on `gate` (a step that keeps its own handle to this runtime's gate).
    #[track_caller]
    pub fn step_hold_on<'g, 'a>(
        &'a self,
        gate: &'g webagent_gate::Gate,
        id: &'a str,
    ) -> impl std::future::Future<Output = webagent_gate::StepHold<'g>> + Send + 'a
    where
        'g: 'a,
    {
        self.step_hold_at(gate, id, std::panic::Location::caller())
    }
    /// The one place a step's accounts are worked out. The owner is this scope's account (the
    /// database the run lives in); the requester is the run's own `requester_user_id`, read now
    /// (the owner when the run has none). When the run cannot be read, the step takes the gate
    /// exclusively: it never runs with only its owner locked. At step parallelism 1 nothing is
    /// read and the hold is today's exclusive one. Only who the run belongs to is used: access,
    /// permissions and tool availability are still read afresh under the hold.
    fn step_hold_at<'g, 'a>(
        &'a self,
        gate: &'g webagent_gate::Gate,
        id: &'a str,
        site: &'static std::panic::Location<'static>,
    ) -> impl std::future::Future<Output = webagent_gate::StepHold<'g>> + Send + 'a
    where
        'g: 'a,
    {
        // Only the store is taken into the future (the runtime itself need not be `Sync`).
        let store = &self.store;
        async move {
            let owner = store.current_user_id();
            if gate.step_parallelism() == 1 {
                return gate.lock_step_at(site, owner, owner).await;
            }
            let key = format!("run:{id}");
            match crate::send_future(store.run_fields(&key)).await {
                Ok(Some(run)) => {
                    let requester = run["requester_user_id"].as_str().unwrap_or(owner);
                    gate.lock_step_at(site, owner, requester).await
                }
                Ok(None) | Err(_) => gate.lock_step_alone_at(site).await,
            }
        }
    }
    pub async fn run(&self, id: &str) -> Result<Value> {
        self.store
            .get(&format!("run:{id}"))
            .await?
            .ok_or_else(|| anyhow!("Run not found"))
    }
    /// LONG-RUN S1/S2: the run's fields for a reader that only looks and reads no `input`. The
    /// run's counter is read now, exactly as [`Self::run`] reads it; a run this process keeps at
    /// that counter is shared whole (read-only by type); otherwise the run without its history
    /// (`ScopedStorage::run_fields`: one statement, no history row; it can never be saved).
    pub async fn run_fields(&self, id: &str) -> Result<std::sync::Arc<Value>> {
        self.store
            .run_fields(&format!("run:{id}"))
            .await?
            .ok_or_else(|| anyhow!("Run not found"))
    }
    /// RUN-SAVE A4: [`Self::run`] for a step that may hold its own copy from its last save.
    /// The run's counter is read from the database now; only when it equals the counter that
    /// save's transaction read right after its write (so nobody has written the run since) is
    /// the held copy returned, without copying the stored run. Any other counter, an
    /// unreadable one, or no held copy reads the run fresh exactly as [`Self::run`]. The held
    /// copy is run data the step already had; access, permissions and tool availability are
    /// read fresh by the checks that follow, as before.
    pub async fn run_reusing(&self, id: &str, held: Option<HeldRun>) -> Result<Value> {
        if let Some(held) = held {
            if let Some(run) = held.if_current(self.store.run_counter(id).await) {
                step_counters::note(step_counters::Event::RunReused);
                return Ok(run);
            }
            step_counters::note(step_counters::Event::RunReread);
        }
        self.run(id).await
    }
    pub async fn shutoff(&self) -> Result<bool> {
        Ok(self
            .store
            .get("control")
            .await?
            .unwrap_or(json!({"shutoff":true}))["shutoff"]
            .as_bool()
            .unwrap_or(true))
    }
    pub async fn save(&self, run: &mut Value) -> Result<()> {
        self.save_as(run, false).await.map(|_| ())
    }
    /// LONG-RUN S3: [`Self::save`], returning the counter of the committed write when the
    /// caller's copy equals what was stored and the run is not finished
    /// (`Repository::save_run_counted`), for [`HeldRun::after_save`].
    pub async fn save_counted(&self, run: &mut Value) -> Result<Option<i64>> {
        self.save_as(run, true).await
    }
    async fn save_as(&self, run: &mut Value, counted: bool) -> Result<Option<i64>> {
        // A notice that sends the user to the agent administrator names their contact, read
        // once when the run stops on it. A failed read leaves the notice without an address.
        if run["error"].as_str().is_some_and(failure::needs_admin)
            && run.get("admin_contact").is_none()
        {
            let agent = run["agent_id"]
                .as_str()
                .unwrap_or("shared_default")
                .to_owned();
            let contact = failure::admin_contact(self.store.records(), &agent).await;
            run["admin_contact"] = json!(contact.ok().flatten());
        }
        if !matches!(
            run["status"].as_str(),
            Some("completed" | "cancelled" | "failed")
        ) || run["updated_at"].is_null()
        {
            run["updated_at"] = json!(crate::now());
        }
        let public = self.store.records().present_run(run);
        let started = std::time::Instant::now();
        let saved = if counted {
            self.store
                .save_run_observed_counted(run, "run_status", &public)
                .await
        } else {
            self.store
                .save_run_observed(run, "run_status", &public)
                .await
                .map(|_| None)
        };
        if let Some(session) = run["session_id"].as_str() {
            cache_estimate::run_saved(session, started.elapsed());
        }
        saved
    }
    pub async fn save_override(&self, run: &mut Value) -> Result<()> {
        run["updated_at"] = json!(crate::now());
        let public = self.store.records().present_run(run);
        self.store
            .save_run_override_observed(run, "run_status", &public)
            .await
    }
    pub fn session_operation<
        'a,
        T: Send + 'a,
        F: std::future::Future<Output = Result<T>> + Send + 'a,
    >(
        &'a self,
        sid: &'a str,
        cancel: CancellationToken,
        operation: F,
    ) -> impl std::future::Future<Output = Result<T>> + Send + 'a {
        self.chat
            .operation(self.store.records(), sid, cancel, operation)
    }
}

impl<
        S: ScopedStorage,
        C: config::SchemaCatalog,
        B: Sync,
        A,
        H: ChatAuthority<S>,
        M,
        X: native::NativeDispatch<S, C, B, H::Binding>,
    > Runtime<S, C, B, A, H, M, X>
{
    pub async fn call_raw(
        self,
        sid: String,
        run_id: String,
        generation: String,
        name: String,
        args: Value,
        pending_id: String,
        policy_version: u64,
        cancel: CancellationToken,
    ) -> Result<Value> {
        let view = self.native_view();
        Box::pin(self.native.call(
            view,
            native::Call {
                sid,
                run_id,
                generation,
                name,
                args,
                pending_id,
                policy_version,
                cancel,
            },
        ))
        .await
    }
}

impl<
        S: ScopedStorage + models::ModelRecords,
        C: config::SchemaCatalog,
        B,
        A,
        H: ChatAuthority<S>,
        M: ModuleBindings<S>,
        X: AgentPolicy<S>,
    > Runtime<S, C, B, A, H, M, X>
{
    fn models(
        &self,
    ) -> models::ModelServices<'_, S, models::ModuleView<'_, M, S>, models::SessionView<'_, H, S>>
    {
        models::ModelServices::new(
            self.store.records(),
            self.provider.transport(),
            &self.gate,
            &self.refresh,
            &self.login,
            &self.stop,
            models::ModuleView(&self.modules, self.store.records()),
            models::SessionView(&self.chat, self.store.records()),
        )
    }
    /// As `models`, with the step's access read answering for its own caller (`ContextView`).
    fn models_with<'b>(
        &'b self,
        access: &'b webagent_access::authority::LiveAccess,
        session: &'b str,
    ) -> models::ModelServices<'b, S, models::ModuleView<'b, M, S>, models::ContextView<'b, H, S>>
    {
        models::ModelServices::new(
            self.store.records(),
            self.provider.transport(),
            &self.gate,
            &self.refresh,
            &self.login,
            &self.stop,
            models::ModuleView(&self.modules, self.store.records()),
            models::ContextView {
                chat: &self.chat,
                store: self.store.records(),
                access,
                session,
            },
        )
    }
    pub async fn pin_model_plan(
        &self,
        plan: &mut webagent_models::model_selection::SelectionPlan,
    ) -> Result<()> {
        self.pin_model_plan_in(plan, None).await
    }
    /// [`Self::pin_model_plan`] checked against chat `sid`'s own access (a hidden Designer chat
    /// lifts its owner) whether or not this app is scoped to it; `None` uses the scoped chat.
    pub async fn pin_model_plan_in(
        &self,
        plan: &mut webagent_models::model_selection::SelectionPlan,
        sid: Option<&str>,
    ) -> Result<()> {
        self.models()
            .pin_model_plan(
                plan,
                self.chat_actor
                    .as_deref()
                    .unwrap_or(self.store.records().current_user_id()),
                sid.or_else(|| self.chat_access.as_ref().map(|a| a.session_id())),
            )
            .await
    }
    pub async fn run_candidate(
        &self,
        run: &Value,
    ) -> Result<Option<webagent_models::model_selection::Candidate>> {
        self.models().run_candidate(run).await
    }
    pub async fn tokens_for(
        &self,
        selection: &webagent_models::provider::ProviderSelection,
        run: &Value,
    ) -> Result<Value> {
        self.models().tokens_for(selection, run).await
    }
    pub async fn tokens_at(&self, owner: &str, reference: &str) -> Result<Value> {
        self.models().tokens_at(owner, reference).await
    }
    pub async fn selection(&self) -> Result<webagent_models::provider::ProviderSelection> {
        self.native.selection(self.store.records()).await
    }
    pub async fn run_model_authorized(&self, run: &Value) -> bool {
        self.run_model_grant(run).await.unwrap_or_else(|error| {
            // An unreadable grant is logged as a refusal is.
            Self::model_authorization(run, Err(error))
        })
    }
    /// [`Self::run_model_authorized`], with an error when the grant could not be read
    /// ([`access_unreadable`]), which is neither a grant nor a refusal (#605).
    ///
    /// A run an outside agent started is asked about first, live; one that is a direct call has
    /// no model and needs no more than that.
    pub async fn run_model_grant(&self, run: &Value) -> Result<bool> {
        if outside::started(run) && !self.outside_grant(run, None).await? {
            return Ok(false);
        }
        if outside::call(run) {
            return Ok(true);
        }
        let mut result = self.run_candidate(run).await;
        if Self::read_again(&result) {
            result = self.run_candidate(run).await;
        }
        match result {
            Err(error) if access_unreadable(&error) => Err(error),
            result => Ok(Self::model_authorization(run, result)),
        }
    }
    /// The stop text for `run` refused on access: [`failure::AGENT_UNAVAILABLE`] when its agent
    /// is refused to everyone but its owner (#432), else `otherwise`. Read only on a stop path.
    pub async fn access_stop_text(&self, run: &Value, otherwise: &'static str) -> &'static str {
        let access = self
            .chat
            .live_access(
                self.store.records(),
                run["requester_user_id"]
                    .as_str()
                    .unwrap_or(self.store.current_user_id()),
                run["session_id"].as_str().unwrap_or(""),
                run["agent_id"].as_str().unwrap_or("shared_default"),
            )
            .await;
        match access {
            Ok(access) if access.blocked.is_some() => failure::AGENT_UNAVAILABLE,
            _ => otherwise,
        }
    }
    /// A busy database says nothing about access: it is read once more before refusing (#537).
    fn read_again<T>(result: &Result<T>) -> bool {
        matches!(result, Err(error) if webagent_storage::fault::busy(error))
    }
    /// [`Self::run_model_grant`] with the access the step already read (stream B4 `CallContext`)
    /// instead of a second `live_access`; the catalog, grants and roster are read as before.
    pub async fn run_model_grant_with(
        &self,
        run: &Value,
        access: &webagent_access::authority::LiveAccess,
    ) -> Result<bool> {
        if outside::started(run) && !self.outside_grant(run, Some(access)).await? {
            return Ok(false);
        }
        if outside::call(run) {
            return Ok(true);
        }
        let session = run["session_id"].as_str().unwrap_or("");
        match self.models_with(access, session).run_candidate(run).await {
            Err(error) if access_unreadable(&error) => Err(error),
            result => Ok(Self::model_authorization(run, result)),
        }
    }
    /// Whether the outside agent that started `run` may still have it done, asked live. `access`
    /// is this step's read, used only for the person and agent it was made for. An error means
    /// the answer could not be read; any other failure is a refusal.
    async fn outside_grant(
        &self,
        run: &Value,
        access: Option<&webagent_access::authority::LiveAccess>,
    ) -> Result<bool> {
        let records = self.store.records();
        let user = run["requester_user_id"]
            .as_str()
            .unwrap_or(self.store.current_user_id());
        let agent = run["agent_id"].as_str().unwrap_or("shared_default");
        let answer = async {
            let read;
            let access = match access.filter(|a| a.principal.user_id == user && a.agent_id == agent)
            {
                Some(access) => access,
                None => {
                    let session = run["session_id"].as_str().unwrap_or("");
                    read = self.chat.live_access(records, user, session, agent).await?;
                    &read
                }
            };
            anyhow::Ok(access.admitted() && self.chat.outside_allowed(records, run, access).await?)
        };
        match answer.await {
            Err(error) if access_unreadable(&error) => Err(error),
            Err(error) => {
                tracing::warn!(
                    run_id = run["id"].as_str().unwrap_or("unknown"),
                    %error,
                    "Outside agent check failed"
                );
                Ok(false)
            }
            allowed => allowed,
        }
    }
    fn model_authorization(
        run: &Value,
        result: Result<Option<webagent_models::model_selection::Candidate>>,
    ) -> bool {
        match result {
            Ok(_) => true,
            Err(error) => {
                tracing::warn!(
                    run_id = run["id"].as_str().unwrap_or("unknown"),
                    stage = bounded_model_authorization_failure_stage(&error),
                    "Pinned model authorization failed"
                );
                false
            }
        }
    }
}
/// Whether an access check failed because the app's database could not be read (busy or
/// failing), so it says nothing about access. A record that is not there is an answer.
pub(crate) fn access_unreadable(error: &anyhow::Error) -> bool {
    webagent_storage::fault::database(error)
        && !error.chain().any(|cause| {
            matches!(
                cause.downcast_ref::<sqlx::Error>(),
                Some(sqlx::Error::RowNotFound)
            )
        })
}

/// Access checks in a row, [`UNREAD_ACCESS_WAIT`] apart, that may be unreadable before the
/// run or the tool call gives up.
pub(crate) const UNREAD_ACCESS_TRIES: u32 = 5;
pub(crate) const UNREAD_ACCESS_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

/// Count one more unreadable access check of `run`. At the limit the run is stopped, unsaved,
/// with the database text and the Resume button, and the answer is true.
fn unread_access_stop(run: &mut Value, error: &anyhow::Error, tries: &mut u32) -> bool {
    *tries += 1;
    *tries >= UNREAD_ACCESS_TRIES && failure::database_stop(run, error, "stopped")
}

fn bounded_model_authorization_failure_stage(error: &anyhow::Error) -> &'static str {
    if error.downcast_ref::<serde_json::Error>().is_some()
        || error.chain().any(|cause| cause.is::<serde_json::Error>())
    {
        return "plan_decode";
    }
    if error.downcast_ref::<sqlx::Error>().is_some()
        || error.chain().any(|cause| cause.is::<sqlx::Error>())
        || error.downcast_ref::<std::io::Error>().is_some()
        || error.chain().any(|cause| cause.is::<std::io::Error>())
    {
        return "storage";
    }
    const KNOWN: &[(&str, &str)] = &[
        (
            "Legacy run has no pinned role; start a new message after choosing a Text model",
            "plan_missing",
        ),
        ("Invalid pinned model plan identity", "plan_identity"),
        ("Candidate missing", "candidate_missing"),
        ("Selection candidates exhausted", "candidate_missing"),
        ("Model entry removed", "candidate_missing"),
        ("Model connection removed", "candidate_missing"),
        (
            "Pinned model is no longer available to this caller",
            "model_grant",
        ),
        ("Model grant revoked", "model_grant"),
        ("Candidate grant revoked", "candidate_grant"),
        (
            "Pinned model candidate is no longer authorized",
            "candidate_grant",
        ),
        ("Model candidate is not authorized", "candidate_grant"),
        ("Platform provenance removed", "platform"),
        ("Platform provenance changed", "platform"),
        ("Platform provenance missing from plan", "platform"),
        ("Published model lacks role capability", "platform"),
        (
            "Selected model connection is unavailable",
            "candidate_grant",
        ),
        ("Agent model roster required", "candidate_grant"),
        ("Invalid agent model roster", "candidate_grant"),
        ("Invalid model aliases", "candidate_grant"),
        ("Text model required", "model_grant"),
        ("Image model required", "model_grant"),
        ("System model required", "model_grant"),
        ("Voice model required", "model_grant"),
        ("Decision model required", "model_grant"),
        ("BYO model outside tier", "model_grant"),
        ("Adopted platform transport changed", "platform"),
        ("Selected model is outside agent roster", "candidate_grant"),
        ("Role entry missing", "candidate_grant"),
        ("Model connection missing", "candidate_grant"),
        (
            "Role model is incompatible or not authorized",
            "candidate_grant",
        ),
        ("Account not found", "account"),
        ("Account identity conflict", "account"),
        ("Invalid access identity", "account"),
        ("Guest access is not enabled", "account"),
        ("Entitlement tier not found", "tier"),
        ("Tier identity conflict", "tier"),
        ("Invalid entitlement tier", "tier"),
        ("Invalid entitlement grant", "tier"),
        ("Membership identity or revision conflict", "membership"),
        ("Membership capability level is missing", "membership"),
        ("Agent directory entry missing", "agent_owner"),
        ("Agent owner conflict", "agent_owner"),
        ("Invalid agent metadata", "agent_owner"),
    ];
    for cause in error.chain() {
        // Compare only exact internal messages; never return or log message text.
        let message = cause.to_string();
        if let Some((_, stage)) = KNOWN.iter().find(|(known, _)| *known == message.as_str()) {
            return stage;
        }
    }
    "unknown"
}

impl<S, C: config::SchemaCatalog, B, A, H: ChatAuthority<S>, M, X> Runtime<S, C, B, A, H, M, X> {
    pub fn new(
        handles: Handles<C>,
        store: S,
        abilities: Arc<B>,
        provider: crate::model_client::Provider,
        refresh: Arc<Mutex<()>>,
        login: Arc<RwLock<Option<Value>>>,
        chat_actor: Option<String>,
        chat_access: Option<H::Binding>,
        actions: A,
        chat: H,
        modules: M,
        native: X,
        tool_socket: PathBuf,
        build_socket: PathBuf,
    ) -> Self {
        Self {
            handles,
            store: Scope::new(store),
            abilities,
            provider,
            refresh,
            login,
            chat_actor,
            chat_access,
            actions,
            chat,
            modules,
            native,
            tool_socket,
            build_socket,
        }
    }
}

impl<S, C: config::SchemaCatalog, B, A, H: ChatAuthority<S>, M, X> Runtime<S, C, B, A, H, M, X> {
    pub(crate) fn native_view(&self) -> native::View<'_, S, C, B, H::Binding> {
        native::View {
            store: self.store.records(),
            catalog: &self.abilities,
            actor: self.chat_actor.as_deref(),
            binding: self.chat_access.as_ref(),
            handles: &self.handles,
            provider: &self.provider,
            refresh: &self.refresh,
            login: &self.login,
            tool_socket: &self.tool_socket,
            build_socket: &self.build_socket,
        }
    }
}

impl<
        S: ScopedStorage,
        C: config::SchemaCatalog,
        B,
        A,
        H: ChatAuthority<S>,
        M,
        X: PromptSlots<S>,
    > Runtime<S, C, B, A, H, M, X>
{
    pub async fn assembled_agent_instructions(&self, store: &S, agent: &str) -> Result<String> {
        crate::context_assembly::pinned_instructions(
            crate::provider::DEFAULT_INSTRUCTIONS,
            &self.native.prompt_slots(store, agent).await?,
        )
    }
    pub fn actor(&self) -> &str {
        self.chat_actor
            .as_deref()
            .unwrap_or(self.store.records().current_user_id())
    }
}

impl<S, C: config::SchemaCatalog, B, A, H: ChatAuthority<S>, M, X> Runtime<S, C, B, A, H, M, X> {
    pub async fn current_workflow_policy(&self) -> Result<crate::workflow::Policy> {
        config::Config::<C>::read(&self.runtime_path)?.policy()
    }
}

#[cfg(test)]
mod access_unreadable_tests {
    use super::access_unreadable;
    use anyhow::{anyhow, Error};

    #[test]
    fn only_a_failed_read_leaves_access_unknown() {
        assert!(access_unreadable(&Error::new(sqlx::Error::PoolTimedOut)));
        let wrapped = Error::new(sqlx::Error::PoolTimedOut).context("Access check");
        assert!(access_unreadable(&wrapped));
        assert!(access_unreadable(&Error::new(webagent_storage::pool::Busy)));
        assert!(!access_unreadable(&Error::new(sqlx::Error::RowNotFound)));
        assert!(!access_unreadable(&anyhow!("Account not found")));
        assert!(!access_unreadable(&anyhow!("Model grant revoked")));
    }
}
