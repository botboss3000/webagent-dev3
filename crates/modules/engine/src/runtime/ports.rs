//! Borrowed existing owner resources; no Engine state transition is delegated here.
use crate::ports::{AgentMetadata, Records};
use anyhow::Result;
use serde_json::Value;
use sqlx::SqlitePool;
use std::future::Future;
pub trait ScopedStorage:
    Records + AgentMetadata<Agent = Self> + Clone + Send + Sync + 'static
{
    fn user_pool(&self) -> &SqlitePool;
    fn application_pool(&self) -> &SqlitePool;
    /// The account records, only for the revision counters of [`super::revision_shadow`].
    fn accounts_pool(&self) -> &SqlitePool;
    /// The Model Catalog database (`db/models.db`).
    fn models_pool(&self) -> &SqlitePool;
    /// `owner`'s own model database (`user_data/<uid>/models.db`), for its revision counter;
    /// `None` when it cannot be opened (read as changed).
    fn owner_models_pool<'a>(
        &'a self,
        _owner: &'a str,
    ) -> impl Future<Output = Option<SqlitePool>> + Send + 'a {
        async { None }
    }
    fn agent_id(&self) -> &str;
    /// The state root holding the shared databases (`db/issues.db`); `None` for a store
    /// without files.
    fn state_root(&self) -> Option<&std::path::Path> {
        None
    }
    fn configure_cache(&self, contexts: usize);
    fn for_user<'a>(&'a self, user: &'a str) -> impl Future<Output = Result<Self>> + Send + 'a;
    fn all_user_ids(&self) -> impl Future<Output = Result<Vec<String>>> + Send;
    /// Accounts a periodic scan must visit now; idle, unchanged accounts are left closed.
    fn scan_user_ids(&self) -> impl Future<Output = Result<Vec<String>>> + Send;
    /// The accounts the shared database names for chat `sid`: a hint of where to look, never
    /// an authority (the caller still reads the chat there). Empty: not known.
    fn session_accounts<'a>(
        &'a self,
        _sid: &'a str,
    ) -> impl Future<Output = Result<Vec<String>>> + Send + 'a {
        async { Ok(Vec::new()) }
    }
    /// C7: a mark of `user`'s stored contents read without opening the account (its database
    /// file and log), equal while nothing was written or checkpointed. `None`: unknown, which
    /// always counts as changed.
    fn contents_mark(&self, _user: &str) -> Option<u64> {
        None
    }
    fn get<'a>(&'a self, key: &'a str) -> impl Future<Output = Result<Option<Value>>> + Send + 'a;
    /// RUN-SAVE A4: run `id`'s write counter read from the database now (one statement), or
    /// `None` when it cannot be read. The default reads nothing, so a store without counters
    /// never lets a step reuse its own copy.
    fn run_counter<'a>(&'a self, _id: &'a str) -> impl Future<Output = Option<i64>> + Send + 'a {
        async { None }
    }
    /// [`Self::get`] for a reader that only looks at the document (RUN-SAVE A6): a counted
    /// document that this process keeps at the counter now stored is shared, not copied. The
    /// counter is still read fresh, so the answer is the same committed document `get` returns.
    /// The default copies, as `get` does.
    fn get_shared<'a>(
        &'a self,
        key: &'a str,
    ) -> impl Future<Output = Result<Option<std::sync::Arc<Value>>>> + Send + 'a {
        async move { Ok(self.get(key).await?.map(std::sync::Arc::new)) }
    }
    /// LONG-RUN S2: the run's fields without its history (`StoreCore::run_fields`) for a
    /// reader that only looks and reads no `input`. The default shares or copies the whole
    /// run, as [`Self::get_shared`] does.
    fn run_fields<'a>(
        &'a self,
        key: &'a str,
    ) -> impl Future<Output = Result<Option<std::sync::Arc<Value>>>> + Send + 'a {
        self.get_shared(key)
    }
    fn put<'a>(
        &'a self,
        key: &'a str,
        value: &'a Value,
    ) -> impl Future<Output = Result<()>> + Send + 'a;
    /// Delete a document (absent: nothing changes).
    fn delete<'a>(&'a self, key: &'a str) -> impl Future<Output = Result<()>> + Send + 'a;
    /// Whether a run of `person` may read the message `run_id` of chat `sid`.
    fn message_readable<'a>(
        &'a self,
        sid: &'a str,
        run_id: &'a str,
        person: &'a str,
    ) -> impl Future<Output = Result<bool>> + Send + 'a;
    /// An attachment record with its file bytes filled into `data`, in memory only.
    fn attachment_with_data(
        &self,
        record: Value,
    ) -> impl Future<Output = Result<Value>> + Send + '_;
    /// Fails unless the run is still the session's live, leased dispatch of `pending`.
    fn native_fence<'a>(
        &'a self,
        sid: &'a str,
        rid: &'a str,
        pending: &'a str,
        generation: &'a str,
    ) -> impl Future<Output = Result<()>> + Send + 'a;
}
/// Existing public API projection remains with its Usage/Abilities privacy owners.
pub trait RunPresentation: Sync {
    fn present_run(&self, run: &Value) -> Value;
}
/// The existing diagnostics observer is notified only for an actually committed revision.
pub trait RunObservation: Sync {
    fn committed(&self, run: &Value, kind: &str, override_save: bool);
}

/// A resolved Chat binding keeps its original concrete owner type; no JSON conversion or cached live grant.
pub trait SessionBinding: Clone + Send + Sync + 'static {
    fn session_id(&self) -> &str;
}
pub trait ChatAuthority<S>: Clone + Send + Sync + 'static {
    type Binding: SessionBinding;
    fn resolve<'a>(
        &'a self,
        store: &'a S,
        sid: &'a str,
        user: &'a str,
    ) -> impl Future<Output = Result<Self::Binding>> + Send + 'a;
    fn live_access<'a>(
        &'a self,
        store: &'a S,
        user: &'a str,
        sid: &'a str,
        agent: &'a str,
    ) -> impl Future<Output = Result<webagent_access::authority::LiveAccess>> + Send + 'a;
    fn operation<'a, T: Send + 'a, F: Future<Output = Result<T>> + Send + 'a>(
        &'a self,
        store: &'a S,
        sid: &'a str,
        cancel: tokio_util::sync::CancellationToken,
        operation: F,
    ) -> impl Future<Output = Result<T>> + Send + 'a;
    fn agent_id<'a>(
        &'a self,
        store: &'a S,
        sid: &'a str,
    ) -> impl Future<Output = Result<String>> + Send + 'a;
    /// The record of the active chat `sid`: the kept copy [`Self::agent_id`] reads.
    fn session<'a>(
        &'a self,
        store: &'a S,
        sid: &'a str,
    ) -> impl Future<Output = Result<std::sync::Arc<Value>>> + Send + 'a;
    fn messaging_owns(name: &str) -> bool;
    /// Whether the outside agent that started `run` (`run.outside`) may still have it done:
    /// its switches, its connection and its chat, read live. `access` is the person's own live
    /// access. An owner that does not answer allows nothing.
    fn outside_allowed<'a>(
        &'a self,
        _store: &'a S,
        _run: &'a Value,
        _access: &'a webagent_access::authority::LiveAccess,
    ) -> impl Future<Output = Result<bool>> + Send + 'a {
        std::future::ready(Ok(false))
    }

    fn run_chat_exists<'a>(
        &'a self,
        store: &'a S,
        run: &'a Value,
    ) -> impl Future<Output = Result<bool>> + Send + 'a;
}

/// Agents owns named execution mode definitions and encrypted agent capability settings.
pub trait AgentPolicy<S>: Clone + Send + Sync + 'static {
    fn default_model() -> &'static str;
    fn selection<'a>(
        &'a self,
        store: &'a S,
    ) -> impl Future<Output = Result<webagent_models::provider::ProviderSelection>> + Send + 'a;
    fn modes<'a>(
        &'a self,
        store: &'a S,
        agent: &'a str,
    ) -> impl Future<Output = Result<Value>> + Send + 'a;
    fn resolve_mode(config: &Value, id: &str) -> Result<Value>;
    fn removed_mode() -> Value;
    /// The id of the mode a new chat of `agent` starts in, given its [`Self::modes`] `config`.
    fn new_chat_mode<'a>(
        &'a self,
        store: &'a S,
        agent: &'a str,
        config: &'a Value,
    ) -> impl Future<Output = Result<String>> + Send + 'a;
    fn abilities<'a>(
        &'a self,
        store: &'a S,
        agent: &'a str,
    ) -> impl Future<Output = Result<Value>> + Send + 'a;
    /// Role keys (for example `image`) the agent's model roster cannot resolve now.
    fn unresolved_model_roles<'a>(
        &'a self,
        store: &'a S,
        agent: &'a str,
        roles: &'a [String],
    ) -> impl Future<Output = Result<Vec<String>>> + Send + 'a;
    /// The agent's Main Chat scheduling-approval setting when `sid` is its Main Chat.
    fn main_chat_schedule_approval<'a>(
        &'a self,
        store: &'a S,
        agent: &'a str,
        sid: &'a str,
    ) -> impl Future<Output = Result<Option<String>>> + Send + 'a;
}
/// Native owner handle Engine composes with its other policy ports.
pub trait NativePolicy: Clone + Send + Sync + 'static {}

/// Modules retains its current admission and package lease authority.
pub trait ModuleBindings<S>: Clone + Send + Sync + 'static {
    /// An error is a failed read, never a revoked binding.
    fn binding_valid<'a>(
        &'a self,
        store: &'a S,
        run: &'a Value,
    ) -> impl Future<Output = Result<bool>> + Send + 'a;
    fn binding_lease<'a>(
        &'a self,
        store: &'a S,
        run: &'a Value,
    ) -> impl Future<Output = Result<Option<std::fs::File>>> + Send + 'a;
}

pub trait CredentialBindings<S>: Clone + Send + Sync + 'static {
    fn declares(name: &str) -> bool;
    fn valid<'a>(
        &'a self,
        store: &'a S,
        run: &'a Value,
        pending: &'a Value,
    ) -> impl Future<Output = Result<bool>> + Send + 'a;
    fn resolve<'a>(
        &'a self,
        store: &'a S,
        run: &'a Value,
        name: &'a str,
        args: &'a Value,
    ) -> impl Future<Output = Result<Option<Value>>> + Send + 'a;
}

/// Current immutable Abilities selection/body sources; no grant decisions cross this boundary.
pub trait SkillSources<S>: Clone + Send + Sync + 'static {
    fn own_skills<'a>(&'a self, store: &'a S) -> impl Future<Output = Result<Value>> + Send + 'a;
    fn tool_marker(name: &str) -> String;
    fn apply_skill_selection(run: &mut Value, result: &Value);
}
pub trait PromptSlots<S>: Clone + Send + Sync + 'static {
    /// What the agent's instructions start with, in order: its profile, then its saved prompts.
    fn prompt_slots<'a>(
        &'a self,
        store: &'a S,
        agent: &'a str,
    ) -> impl Future<Output = Result<Vec<Value>>> + Send + 'a;
}
/// One model call's session task list context: snapshot definitions, guidance lines and the
/// user's edits not yet in the history.
pub type TaskContext = (Vec<(String, String)>, Vec<String>, Vec<(u64, String)>);
pub trait MainGuidance<S>: Clone + Send + Sync + 'static {
    fn main_guidance<'a>(
        &'a self,
        store: &'a S,
        agent: &'a str,
        sid: &'a str,
    ) -> impl Future<Output = Result<Option<String>>> + Send + 'a;
    /// Main Notes context for one model call of `requester` in session `sid` at history
    /// `basis`: section definitions `(id, body)` and updates (diffs) not yet in the history.
    /// `access` is the step's own read, if there is one; it answers only for the same person and
    /// agent, otherwise the access is read here.
    fn main_notes<'a>(
        &'a self,
        store: &'a S,
        agent: &'a str,
        sid: &'a str,
        requester: &'a str,
        basis: &'a str,
        access: Option<&'a webagent_access::authority::LiveAccess>,
    ) -> impl Future<Output = Result<(Vec<(String, String)>, Vec<(u64, String)>)>> + Send + 'a;
    /// Session task list context for one model call in session `sid` at
    /// history `basis`: the snapshot definition `(id, body)`, the step's guidance line (the
    /// one-line state) and the user's and the gate's changes not yet in the history, one
    /// `(revision, text)` each.
    fn session_tasks<'a>(
        &'a self,
        store: &'a S,
        sid: &'a str,
        basis: &'a str,
    ) -> impl Future<Output = Result<TaskContext>> + Send + 'a;
    /// The task gate for tool call `pending_id` of run `rid` (generation `generation`) in
    /// session `sid`. It never refuses: unfiled user requests are filed on the newest open
    /// section, or a new one, and the call runs. `batch_writes` are the arguments of
    /// `task_list_write` calls in the same model step, which the gate counts as made;
    /// `every_tool` says the gate covers every tool call, so a newest request set aside is
    /// cited too.
    #[allow(clippy::too_many_arguments)]
    fn session_task_gate<'a>(
        &'a self,
        store: &'a S,
        sid: &'a str,
        rid: &'a str,
        pending_id: &'a str,
        generation: &'a str,
        batch_writes: &'a [Value],
        every_tool: bool,
    ) -> impl Future<Output = Result<()>> + Send + 'a;
    /// Settle session `sid`'s task list when run `rid` publishes its final reply: requests
    /// still unfiled were answered without tool work and are set aside, and given `reply`
    /// (`None` while the run's own background work continues) finished open sections close.
    fn session_tasks_end<'a>(
        &'a self,
        store: &'a S,
        sid: &'a str,
        rid: &'a str,
        reply: Option<&'a str>,
    ) -> impl Future<Output = Result<()>> + Send + 'a;
    /// What a final reply in session `sid` would leave undone in the task list
    /// (docs/task-progress.md): `None` when nothing is left, else turn-end nudge `n` of `of`
    /// and the run status line for work left after the last nudge. `worked` says the run
    /// made enough tool calls that an open section with no steps counts as undone.
    fn session_tasks_left<'a>(
        &'a self,
        store: &'a S,
        sid: &'a str,
        worked: bool,
        n: u64,
        of: u64,
    ) -> impl Future<Output = Result<Option<(String, String)>>> + Send + 'a;
    /// The user's newest `count` requests in session `sid` for the critical tool guard, oldest
    /// first, as `(label, text)`. For a run `rid` of an automation whose prompt the user wrote or
    /// accepted, that prompt comes first, labelled `task`, then only requests typed since: one
    /// more than `count` when some are left out.
    fn guard_messages<'a>(
        &'a self,
        store: &'a S,
        sid: &'a str,
        rid: &'a str,
        count: usize,
    ) -> impl Future<Output = Result<Vec<(String, String)>>> + Send + 'a;
    /// Report a broker steward event `kind` for session `sid` with `detail`; fire and forget,
    /// so it never fails or delays the run. The default reports nothing.
    fn steward_event(&self, _store: &S, _sid: &str, _kind: &str, _detail: Value) {}
}

pub trait ModelDiagnostics<S>: Clone + Send + Sync + 'static {
    fn provider_enabled(&self, store: &S) -> bool;
    fn failure(&self, store: &S, evidence: &Value, error: &anyhow::Error, action: &str);
    /// Run `run` stopped for good on provider error `error`; fire and forget. The default
    /// reports nothing.
    fn provider_stop(&self, _store: &S, _run: &Value, _error: &anyhow::Error) {}
}

/// Access remains the owner of fresh installation/account/agent authority.
pub trait InstallationAccess<S>: Clone + Send + Sync + 'static {
    fn installation_access<'a>(
        &'a self,
        store: &'a S,
        user: &'a str,
        agent: &'a str,
    ) -> impl Future<Output = Result<webagent_access::authority::LiveAccess>> + Send + 'a;
}

/// Diagnostics is an optional external observer; it neither validates nor authorizes Engine transitions.
pub trait ContextDiagnostics<S>: Clone + Send + Sync + 'static {
    fn assembly(
        &self,
        store: &S,
        run: &Value,
        request: &crate::context_input::Request<'_>,
        result: &anyhow::Result<crate::context_assembly::Prepared<'_>>,
    ) -> Option<Value>;
    fn validation(
        &self,
        store: &S,
        run: &Value,
        code: &'static str,
        stage: &'static str,
    ) -> Option<Value>;
    fn summary(
        &self,
        store: &S,
        run: &Value,
        request: &crate::context_input::Request<'_>,
        result: &anyhow::Result<()>,
    ) -> Option<Value>;
}

/// Usage retains normalized response accounting; Engine only chooses when a completed response is recorded.
pub trait ProviderUsage: Clone + Send + Sync + 'static {
    fn record_usage(run: &mut Value, response: &Value);
}

/// Services owns the existing optional boot resume setting.
pub trait StartupPolicy<S>: Clone + Send + Sync + 'static {
    fn startup_resume<'a>(&'a self, store: &'a S)
        -> impl Future<Output = Result<bool>> + Send + 'a;
}

/// Storage/Chat retain canonical history and physical queue/retirement infrastructure.
pub trait SessionRecords: Sync {
    fn context<'a>(&'a self, sid: &'a str) -> impl Future<Output = Result<Vec<Value>>> + Send + 'a;
    /// The public messages of chat `sid` that `person` sees, for the start of their run.
    fn shared_model_context<'a>(
        &'a self,
        sid: &'a str,
        person: &'a str,
    ) -> impl Future<Output = Result<Vec<Value>>> + Send + 'a;
    /// Returns whether any session had queued messages to act on.
    fn drain_message_queues(&self) -> impl Future<Output = Result<bool>> + Send;
    /// Whether the follow-up tick or the message-queue drain may have anything to do in this
    /// account, from plain key presence (no decrypt). `true` (the default) keeps the account
    /// visited on every pass.
    fn dispatch_work_pending(&self) -> impl Future<Output = Result<bool>> + Send {
        async { Ok(true) }
    }
    fn cleanup_one_reasoning(&self) -> impl Future<Output = Result<bool>> + Send;
    /// Whether the account is at its storage limit: new runs do not start.
    fn storage_full(&self) -> impl Future<Output = Result<bool>> + Send {
        async { Ok(false) }
    }
}
/// Existing publication provenance is observed by its owner, with no Engine state decision.
pub trait PublicationObservation<S, B>: Clone + Send + Sync + 'static {
    fn record_source_adoption(&self, store: &S, catalog: &std::sync::Arc<B>);
}

pub use super::followup::FollowupQueue;
