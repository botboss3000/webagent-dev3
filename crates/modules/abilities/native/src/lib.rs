//! Native tool handlers over the shared host core.
//!
//! Each family module exposes its tool names (`TOOLS`), `owns` and `execute`. What belongs
//! to other modules (run authority, session identity, uploads and model lanes) comes
//! through [`NativeHost`], which the root implements; a trait object keeps the handlers
//! compiled here rather than instantiated in the root crate.
use anyhow::Result;
use serde_json::Value;
use std::future::Future;
use std::pin::Pin;
use tokio_util::sync::CancellationToken;
pub use webagent_access::personal_reach::PersonalReach;
use webagent_access::{authority::LiveAccess, Relationship, ToolDecision};
use webagent_assets_contracts as assets;
use webagent_chat::shared::SharedChatPolicy;
use webagent_context_contracts::context_compaction::Config as CompactionConfig;
use webagent_files::uploads::AttachmentLimits;
use webagent_host_core::StoreCore;
use webagent_models::account_catalog::PlatformPin;
use webagent_models::model_selection::{Catalog, ModelRole, SelectionPlan};

#[path = "../../../../../abilities/Core/app_control/tools/set_app_view/set_app_view.rs"]
pub mod app_control;
#[path = "../../../../../abilities/Core/base/tools/shared/base_extras.rs"]
pub mod base_extras;
#[path = "../../../../../abilities/Core/base/tools/context_assets/context_assets.rs"]
pub mod context_assets;
#[path = "../../../../../abilities/Core/decision/tools/decide_with_jev/decide_with_jev.rs"]
pub mod decision;
#[path = "../../../../../abilities/Core/decision/tools/score_directory_with_jev/score_directory_with_jev.rs"]
pub mod directory_decision;
#[path = "../../../../../abilities/Core/human_escalation/tools/shared/human_escalation.rs"]
pub mod human_escalation;
#[path = "../../../../../abilities/Core/issue_reporting/tools/shared/issue_reporting.rs"]
pub mod issue_reporting;
#[path = "../../../../../abilities/Memory/managed_knowledge_files/tools/shared/knowledge_files.rs"]
pub mod knowledge_files;
#[path = "../../../../../abilities/Core/main_notes/tools/shared/main_notes.rs"]
pub mod main_notes;
#[path = "../../../../../abilities/Core/base/tools/set_execution_mode/set_execution_mode.rs"]
pub mod mode;
#[path = "../../../../../abilities/Core/agent_management/tools/shared/orchestration.rs"]
pub mod orchestration;
#[path = "../../../../../abilities/Core/self_editing/tools/read_own_prompt/read_own_prompt.rs"]
pub mod prompt;
#[path = "../../../../../abilities/Core/base/tools/recall_compacted/recall_compacted.rs"]
pub mod recall;
#[path = "../../../../../abilities/Core/reply_buttons/tools/offer_choices/offer_choices.rs"]
pub mod reply_buttons;
#[path = "../../../../../abilities/Core/sandbox/tools/shared/sandbox.rs"]
pub mod sandbox;
#[path = "../../../../../abilities/Core/self_editing/tools/shared/self_edit.rs"]
pub mod self_edit;
#[path = "../../../../../abilities/Core/base/tools/shared/session.rs"]
pub mod session;
#[path = "../../../../../abilities/Commerce/shop/tools/shared/shop.rs"]
pub mod shop;
#[path = "../../../../../abilities/Core/base/tools/shared/task.rs"]
pub mod task;
#[path = "../../../../../abilities/Core/task_progress/tools/shared/task_list.rs"]
pub mod task_list;
#[path = "../../../../../abilities/Core/base/tools/shared/text_search.rs"]
pub mod text_search;
#[path = "../../../../../abilities/Core/user_files/tools/shared/user_files.rs"]
pub mod user_files;
#[path = "../../../../../abilities/Core/utilities/tools/shared/utilities.rs"]
pub mod utilities;
#[path = "../../../../../abilities/Core/credentials/tools/shared/vault.rs"]
pub mod vault;
#[path = "../../../../../abilities/Web/web_access/tools/shared/web_access.rs"]
pub mod web_access;
#[path = "../../../../../abilities/Core/webhooks/tools/shared/webhooks.rs"]
pub mod webhooks;
#[path = "../../../../../abilities/Memory/wiki_context/tools/shared/wiki.rs"]
pub mod wiki;
#[path = "../../../../../abilities/Memory/wiki_context/tools/shared/wiki_markdown.rs"]
pub mod wiki_markdown;

/// A boxed `Send` future borrowed from the host.
pub type Pending<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// PERSONAL-REACH: what tools of session `sid`'s agent may reach of the actor's own things
/// (`webagent_access::personal_reach`), and that agent's owner, which a tool records on what
/// it saves for the actor so later calls can tell which owner's agents it came through.
pub async fn personal_reach(host: &dyn NativeHost, sid: &str) -> Result<(PersonalReach, String)> {
    let agent = host.session_agent_id(sid).await?;
    let access = host.live_access(host.actor(), &agent).await?;
    Ok((access.personal_reach(), access.agent_owner_id))
}

/// Whether `agent`'s owner is within `reach`: the actor's chats, webhooks and automation
/// events that belong to `agent` are in reach exactly when this holds. An agent that does not
/// exist is outside every reach but the whole one; a failed read is an error, so a busy
/// database never hides what is in reach.
pub async fn agent_owner_in_reach(
    host: &dyn NativeHost,
    reach: &PersonalReach,
    agent: &str,
) -> Result<bool> {
    if reach.all() {
        return Ok(true);
    }
    let owner = host.agent_owner(agent).await?;
    Ok(reach.admits(owner.as_deref()))
}

/// The run position of one native tool call.
#[derive(Clone, Copy, Debug)]
pub struct Call<'a> {
    pub sid: &'a str,
    pub run_id: &'a str,
    pub generation: &'a str,
    /// The pending tool call's ID; retries of one call reuse it.
    pub pending_id: &'a str,
}

/// What native tools need from the rest of the application for one caller.
pub trait NativeHost: Sync {
    /// The caller's storage handle.
    fn store(&self) -> &StoreCore;
    /// Storage scoped to `agent`'s database plane.
    fn agent_store<'a>(&'a self, agent: &'a str) -> Pending<'a, Result<StoreCore>>;
    /// Storage scoped to `user`'s private plane.
    fn user_store<'a>(&'a self, user: &'a str) -> Pending<'a, Result<StoreCore>>;
    /// The application's write gate; state changes that must not interleave with a run's
    /// dispatch are made under it.
    fn gate(&self) -> &webagent_gate::Gate;
    /// The user a session acts for: the caller, or a shared chat's owner.
    fn actor(&self) -> &str;
    /// Fresh run authority for tool `name` with `args` at `call`'s position: the current
    /// run, or an error when the call may no longer run. A refusal is reported as having had
    /// no effect, so call it before the tool changes anything; a later recheck must replace
    /// the error with its own.
    fn authorize<'a>(
        &'a self,
        call: Call<'a>,
        name: &'a str,
        args: &'a Value,
        cancel: &'a CancellationToken,
    ) -> Pending<'a, Result<Value>>;
    /// The actor's live relationship to `agent` in session `sid`.
    fn relationship<'a>(
        &'a self,
        sid: &'a str,
        agent: &'a str,
    ) -> Pending<'a, Result<Relationship>>;
    /// The actor's live capability level id for `agent` in session `sid`, read now (so a right
    /// removed while a call waited for approval is seen): `operator` for the owner and an
    /// appointed agent administrator only.
    fn capability_level<'a>(&'a self, sid: &'a str, agent: &'a str) -> Pending<'a, Result<String>>;
    /// Run `name` on the isolated tool worker for session `sid` in `run`, the caller's run
    /// record (it decides grants such as Codebase Admin's live-checkout reads).
    fn worker<'a>(
        &'a self,
        name: &'a str,
        args: &'a Value,
        sid: &'a str,
        run: &'a Value,
        cancel: CancellationToken,
    ) -> Pending<'a, Result<Value>>;
    /// Write session artifact `kind`/`id` at `call`'s position under a stable receipt, so a
    /// retried call is harmless; fails unless the stored revision is `expected_revision`.
    fn write_artifact<'a>(
        &'a self,
        call: Call<'a>,
        kind: &'a str,
        id: &'a str,
        expected_revision: u64,
        artifact: &'a Value,
    ) -> Pending<'a, Result<Value>>;
    /// Save session artifact `id` of `kind` (agent output kept with the session, such as the
    /// agreed plan) at `call`'s position under a stable receipt; a later save of the same id
    /// replaces it.
    fn write_session_artifact<'a>(
        &'a self,
        call: Call<'a>,
        kind: &'a str,
        id: &'a str,
        body: &'a Value,
    ) -> Pending<'a, Result<Value>>;
    /// The Main Notes state for session `sid`, when the caller owns the session and has
    /// live access to its agent.
    fn main_notes_state<'a>(&'a self, sid: &'a str) -> Pending<'a, Result<Value>>;
    /// Apply Main Notes contribution `contribution` for session `sid` at revision `expected`
    /// under `request` (a retry with the same `fingerprint` replays), under the same checks.
    fn main_notes_contribute<'a>(
        &'a self,
        sid: &'a str,
        expected: u64,
        request: &'a str,
        fingerprint: &'a str,
        contribution: webagent_chat::main_chat::Contribution,
    ) -> Pending<'a, Result<Value>>;
    /// Session `sid`'s artifact `id` (its title and sections), or `None`.
    fn session_artifact<'a>(
        &'a self,
        sid: &'a str,
        id: &'a str,
    ) -> Pending<'a, Result<Option<Value>>>;
    /// The attachment limits of session `sid`'s agent.
    fn attachment_limits<'a>(&'a self, sid: &'a str) -> Pending<'a, Result<AttachmentLimits>>;
    /// Attach a file to session `sid` as the actor's upload; `body` is an upload request
    /// (`client_upload_id`, `name`, `media_type`, `data`). Returns the upload record.
    fn upload<'a>(&'a self, sid: &'a str, body: Value) -> Pending<'a, Result<Value>>;
    /// The upload record `id` in session `sid`; "Attachment not found" otherwise.
    fn attachment<'a>(&'a self, sid: &'a str, id: &'a str) -> Pending<'a, Result<Value>>;
    /// The upload record `id` in session `sid` or another session of the same conversation
    /// tree; "Attachment not found" otherwise.
    fn attachment_in_tree<'a>(&'a self, sid: &'a str, id: &'a str) -> Pending<'a, Result<Value>>;
    /// A media lane pinned to `role` for session `sid`.
    fn media_lane<'a>(&'a self, sid: &'a str, role: ModelRole) -> Pending<'a, Result<Value>>;
    /// The bounded private answer of one call on `lane`.
    fn media_answer<'a>(
        &'a self,
        lane: &'a Value,
        input: Vec<Value>,
        instructions: &'a str,
    ) -> Pending<'a, Result<String>>;
    /// The agent session `sid` belongs to; fails for a missing or archived session.
    fn session_agent_id<'a>(&'a self, sid: &'a str) -> Pending<'a, Result<String>>;
    /// `user`'s live access to `agent`.
    fn live_access<'a>(&'a self, user: &'a str, agent: &'a str) -> Pending<'a, Result<LiveAccess>>;
    /// `agent`'s owner from the agent directory; `None` when there is no such agent. A read
    /// that fails is an error, never an unknown owner.
    fn agent_owner<'a>(&'a self, agent: &'a str) -> Pending<'a, Result<Option<String>>>;
    /// The models `agent` can use: its owner's partition and its roster.
    fn agent_model_catalog<'a>(&'a self, agent: &'a str) -> Pending<'a, Result<Catalog>>;
    /// Credential `reference` of a model connection, read only from `owner`'s own model
    /// database (the agent owner's, from `agent_model_catalog`).
    fn model_credential<'a>(
        &'a self,
        owner: &'a str,
        reference: &'a str,
    ) -> Pending<'a, Result<Option<Value>>>;
    /// Rehydrate `plan`'s platform metadata for the actor's session and freeze it.
    fn pin_model_plan<'a>(&'a self, plan: &'a mut SelectionPlan) -> Pending<'a, Result<()>>;
    /// Dispatch tokens of platform model `pin` for `user` and `agent`.
    fn dispatch_tokens<'a>(
        &'a self,
        user: &'a str,
        agent: &'a str,
        pin: &'a PlatformPin,
    ) -> Pending<'a, Result<Value>>;
    /// Ask TypeSafe's decision model `body` with the authorized `tokens` and return its answer,
    /// which `check` must accept; a Model catalog call is recorded.
    fn decide<'a>(
        &'a self,
        tokens: &'a Value,
        body: &'a Value,
        check: &'a (dyn Fn(&Value) -> Result<()> + Sync),
    ) -> Pending<'a, Result<Value>>;
    /// Session `sid`'s mode revision, ability visibility and ability state.
    fn ability_controls<'a>(&'a self, sid: &'a str) -> Pending<'a, Result<(u64, Value, Value)>>;
    /// `ability_controls` for discovery: abilities whose required model role `agent` cannot
    /// resolve are turned Off, so the model cannot load a tool it cannot run.
    fn discovery_controls<'a>(
        &'a self,
        sid: &'a str,
        agent: &'a str,
    ) -> Pending<'a, Result<(u64, Value, Value)>>;
    /// Session `sid`'s validated capability mode.
    fn session_mode<'a>(&'a self, sid: &'a str) -> Pending<'a, Result<Value>>;
    /// The engine's live permission decision for tool `name` under these controls.
    #[allow(clippy::too_many_arguments)]
    fn live_tool_decision(
        &self,
        access: &LiveAccess,
        name: &str,
        visibility: &Value,
        state: &Value,
        loaded: &Value,
    ) -> ToolDecision;
    /// The model a provider selection without one falls back to.
    fn default_agent_model(&self) -> &'static str;
    /// Live dependency authority: the wrapper run `run` in `sid` may still use `tool`.
    fn dependency<'a>(
        &'a self,
        sid: &'a str,
        run: &'a Value,
        tool: &'a str,
    ) -> Pending<'a, Result<()>>;
    /// Send a fixed management API request as the actor.
    fn agent_request<'a>(
        &'a self,
        method: &'a str,
        path: String,
        body: Value,
    ) -> Pending<'a, Result<Value>>;
    /// `agent`'s shared-conversation policy.
    fn shared_chat_policy<'a>(&'a self, agent: &'a str) -> Pending<'a, Result<SharedChatPolicy>>;
    /// Prompt slot `slot` of `agent` as `user` stores it, if any.
    fn prompt_slot<'a>(
        &'a self,
        user: &'a str,
        agent: &'a str,
        slot: &'a str,
    ) -> Pending<'a, Result<Option<Value>>>;
    /// Run installed module tool `tool` for session `sid` at run `run_id`'s pending call.
    fn module_tool_call<'a>(
        &'a self,
        sid: &'a str,
        run_id: &'a str,
        tool: &'a str,
        args: &'a Value,
        pending_id: &'a str,
        cancel: CancellationToken,
    ) -> Pending<'a, Result<Value>>;
    /// Session `sid`'s nonterminal run views in admission order, read for that session
    /// only, so other conversations' runs cannot push its live run out of view.
    fn active_runs_for<'a>(&'a self, sid: &'a str) -> Pending<'a, Result<Vec<Value>>>;
    /// Session `sid`'s follow-up queue.
    fn followup_queue<'a>(&'a self, sid: &'a str) -> Pending<'a, Result<Value>>;
    /// Whether run `status` is terminal in the Engine's run lifecycle.
    fn terminal(&self, status: &str) -> bool;
    /// The actor's live access to `agent` in session `sid`, shared-chat membership included.
    fn session_access<'a>(
        &'a self,
        sid: &'a str,
        agent: &'a str,
    ) -> Pending<'a, Result<LiveAccess>>;
    /// The abilities catalog's ability state with conversation selections `loaded` applied.
    fn selected_state(&self, visibility: &Value, state: &Value, loaded: &Value) -> Value;
    /// The abilities catalog's entries under `policy`, `visibility` and `state`.
    fn catalog_with(&self, visibility: &Value, state: &Value) -> Vec<Value>;
    /// Every tool schema the abilities catalog knows.
    fn all_schemas(&self) -> Vec<Value>;
    /// Whether tool `name` is (available, visible) in the abilities catalog.
    fn tool_gate(
        &self,
        name: &str,
        visibility: &Value,
        state: &Value,
        loaded: &Value,
    ) -> (bool, bool);
    /// Change session `call.sid` in `agent`'s plane to `mode` for the tool call at `call`; the
    /// outer error is the agent scope, the inner one the rejected change.
    fn change_session_mode<'a>(
        &'a self,
        agent: &'a str,
        call: Call<'a>,
        mode: &'a str,
        expected_revision: u64,
    ) -> Pending<'a, Result<Result<Value>>>;
    /// The agent that owns session `sid`, read through agent store `store`'s planes.
    fn scoped_session_agent_id<'a>(
        &'a self,
        store: &'a StoreCore,
        sid: &'a str,
    ) -> Pending<'a, Result<String>>;
    /// Session `sid`'s mode revision, ability visibility and ability state,
    /// read through agent store `store`'s planes.
    fn scoped_ability_controls<'a>(
        &'a self,
        store: &'a StoreCore,
        sid: &'a str,
    ) -> Pending<'a, Result<(u64, Value, Value)>>;
    /// Session `sid`'s validated capability mode, read through agent store `store`'s planes.
    fn scoped_session_mode<'a>(
        &'a self,
        store: &'a StoreCore,
        sid: &'a str,
    ) -> Pending<'a, Result<Value>>;
    /// `user`'s live access to `agent` on agent store `store`'s plane, admitting a shared
    /// chat's participant in `sid`.
    fn scoped_live_access<'a>(
        &'a self,
        store: &'a StoreCore,
        user: &'a str,
        sid: &'a str,
        agent: &'a str,
    ) -> Pending<'a, Result<LiveAccess>>;
    /// The live abilities catalog version.
    fn abilities_version(&self) -> String;
    /// The run that produced tool result `call_id` in session `sid`, with the result.
    fn tool_result_origin<'a>(
        &'a self,
        store: &'a StoreCore,
        sid: &'a str,
        call_id: &'a str,
    ) -> Pending<'a, Result<Option<(String, Value)>>>;
    /// The tool result `call_id` of run `rid` in session `sid`.
    fn tool_result<'a>(
        &'a self,
        store: &'a StoreCore,
        sid: &'a str,
        rid: &'a str,
        call_id: &'a str,
    ) -> Pending<'a, Result<Option<Value>>>;
    /// The tool name the model called as `call_id` in run `rid` of session `sid`.
    fn tool_call_name<'a>(
        &'a self,
        store: &'a StoreCore,
        sid: &'a str,
        rid: &'a str,
        call_id: &'a str,
    ) -> Pending<'a, Result<Option<String>>>;
    /// A page of session `sid`'s public chat after `after` as `person` sees it, context-excluded
    /// rows withheld.
    fn model_chat_page<'a>(
        &'a self,
        store: &'a StoreCore,
        sid: &'a str,
        after: i64,
        limit: i64,
        person: &'a str,
    ) -> Pending<'a, Result<Value>>;
    /// A bounded literal search of `store`'s caller-owned sessions.
    fn search_private_sessions<'a>(
        &'a self,
        store: &'a StoreCore,
        query: &'a str,
        status: &'a str,
        limit: usize,
        continuation: Option<&'a str>,
    ) -> Pending<'a, Result<Value>>;
    /// Whether search `hit` may be shown to the model.
    fn model_search_hit_allowed<'a>(
        &'a self,
        store: &'a StoreCore,
        hit: &'a Value,
    ) -> Pending<'a, Result<bool>>;
    /// The bounded summary of session `sid` in `store`; an error when absent.
    fn session_summary<'a>(
        &'a self,
        store: &'a StoreCore,
        sid: &'a str,
    ) -> Pending<'a, Result<Value>>;
    /// Whether the message of run `rid` in session `sid` may enter the context of a run of `person`.
    fn model_message_allowed<'a>(
        &'a self,
        store: &'a StoreCore,
        sid: &'a str,
        rid: &'a str,
        person: &'a str,
    ) -> Pending<'a, Result<bool>>;
    /// Agent store `store`'s ordered prompt slots.
    fn prompt_slots<'a>(&'a self, store: &'a StoreCore) -> Pending<'a, Result<Vec<Value>>>;
    /// Edit agent store `store`'s unlocked prompt slot under receipt `pending` bound to
    /// `scope`.
    #[allow(clippy::too_many_arguments)]
    fn self_edit_prompt_slot<'a>(
        &'a self,
        store: &'a StoreCore,
        slot: &'a str,
        content: &'a str,
        mode: &'a str,
        expected_revision: i64,
        pending: &'a str,
        scope: &'a str,
    ) -> Pending<'a, Result<Value>>;
    /// Save or (`remove`) delete agent store `store`'s own skill under receipt `pending`
    /// bound to `scope`.
    #[allow(clippy::too_many_arguments)]
    fn mutate_own_skill<'a>(
        &'a self,
        store: &'a StoreCore,
        name: &'a str,
        description: Option<&'a str>,
        instructions: Option<&'a str>,
        mode: Option<&'a str>,
        expected_revision: i64,
        remove: bool,
        pending: &'a str,
        scope: &'a str,
    ) -> Pending<'a, Result<Value>>;
    /// The storage owner of session `sid` as `user` may reach it.
    fn shared_chat_owner<'a>(&'a self, sid: &'a str, user: &'a str) -> Pending<'a, Result<String>>;
    /// `call` asks for a person from the agent's staff, for `actor` and with `reason`, in its
    /// session in owner store `store`: `{outcome, status}` of the chat's request.
    fn shared_help_request<'a>(
        &'a self,
        store: &'a StoreCore,
        call: Call<'a>,
        actor: &'a str,
        reason: &'a str,
    ) -> Pending<'a, Result<Value>>;
    /// The chat components of session `sid` in `store`.
    fn chat_components<'a>(
        &'a self,
        store: &'a StoreCore,
        sid: &'a str,
    ) -> Pending<'a, Result<Vec<Value>>>;
    /// The live context compaction policy.
    fn compaction_config(&self) -> Result<CompactionConfig>;
    /// The requester-owned action statuses of `run`.
    fn action_statuses<'a>(&'a self, run: &'a Value) -> Pending<'a, Result<Vec<Value>>>;
    /// The saved result of action `id` in `run`.
    fn action_lookup<'a>(&'a self, run: &'a Value, id: &'a str) -> Pending<'a, Result<Value>>;
    /// Session `sid`'s task list document in `store` at `revision` (the current one when
    /// `None`), fenced to run `rid`; `None` before the first write or for an unknown revision.
    fn task_list<'a>(
        &'a self,
        store: &'a StoreCore,
        sid: &'a str,
        rid: &'a str,
        revision: Option<u64>,
    ) -> Pending<'a, Result<Option<Value>>>;
    /// Save `list` as the session's task list at `call`'s position under the call's
    /// `receipt`, with the sections the write created, started or closed (`marks`); fails
    /// unless the stored revision is `expected_revision`.
    fn write_task_list<'a>(
        &'a self,
        call: Call<'a>,
        receipt: &'a str,
        expected_revision: u64,
        list: &'a Value,
        changes: &'a Value,
        marks: &'a Value,
    ) -> Pending<'a, Result<Value>>;
    /// `requester`'s context asset selections in session `sid` on agent store `store`'s plane.
    fn context_assets<'a>(
        &'a self,
        store: &'a StoreCore,
        sid: &'a str,
        agent: &'a str,
        requester: &'a str,
    ) -> Pending<'a, Result<assets::State>>;
    /// The Engine's context fingerprint of these selections on agent store `store`'s plane.
    #[allow(clippy::too_many_arguments)]
    fn context_fingerprint<'a>(
        &'a self,
        store: &'a StoreCore,
        sid: &'a str,
        agent: &'a str,
        loaded: &'a Value,
        selected: &'a Value,
        skills: &'a Value,
        optimization: &'a Value,
        requester: &'a str,
    ) -> Pending<'a, Result<String>>;
    /// The Engine assets component's bounded plan for `request`.
    fn assets_plan<'a>(
        &'a self,
        request: &'a assets::Request,
        cancel: &'a CancellationToken,
    ) -> Pending<'a, Result<assets::Plan>>;
}

/// Whether tool `name` only reads, from its tool folder's `effect`; an unknown tool counts
/// as a write.
#[must_use]
pub fn is_read(name: &str) -> bool {
    webagent_abilities::tool_definitions::get(name).is_some_and(|d| d.is_read())
}

/// Schemas for `names` from their tool folders. A tool whose folder is missing or invalid
/// is left out, so the model never sees it and the catalog marks it unsupported.
#[must_use]
pub fn schemas(names: &[&str]) -> Vec<Value> {
    use webagent_abilities::tool_definitions as definitions;
    names
        .iter()
        .filter_map(|name| definitions::get(name))
        .map(definitions::ToolDefinition::schema)
        .collect()
}

/// Every argument type this crate registers; a family adds its list when it converts.
pub fn argument_types(
) -> impl Iterator<Item = &'static webagent_abilities::tool_arguments::ArgumentType> {
    [
        app_control::ARGUMENT_TYPES,
        base_extras::ARGUMENT_TYPES,
        context_assets::ARGUMENT_TYPES,
        decision::ARGUMENT_TYPES,
        directory_decision::ARGUMENT_TYPES,
        human_escalation::ARGUMENT_TYPES,
        issue_reporting::ARGUMENT_TYPES,
        knowledge_files::ARGUMENT_TYPES,
        mode::ARGUMENT_TYPES,
        orchestration::ARGUMENT_TYPES,
        prompt::ARGUMENT_TYPES,
        recall::ARGUMENT_TYPES,
        reply_buttons::ARGUMENT_TYPES,
        sandbox::ARGUMENT_TYPES,
        self_edit::ARGUMENT_TYPES,
        session::ARGUMENT_TYPES,
        shop::ARGUMENT_TYPES,
        task::ARGUMENT_TYPES,
        main_notes::ARGUMENT_TYPES,
        task_list::ARGUMENT_TYPES,
        user_files::ARGUMENT_TYPES,
        utilities::ARGUMENT_TYPES,
        vault::ARGUMENT_TYPES,
        web_access::ARGUMENT_TYPES,
        webhooks::ARGUMENT_TYPES,
        wiki::ARGUMENT_TYPES,
    ]
    .into_iter()
    .flatten()
}

#[cfg(test)]
mod argument_type_tests {
    #[test]
    fn argument_types_accept_their_tool_json() {
        assert_eq!(
            webagent_abilities::tool_arguments::registry_problems(super::argument_types()),
            Vec::<String>::new()
        );
    }
}
