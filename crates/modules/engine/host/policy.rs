//! Composition of existing Agents and Chat policy data for Engine enforcement.
use crate::model_selection::ModelSelectionStoreExt;
use crate::store::session::FollowupQueueStoreExt;
use crate::store::session::MainNotesStoreExt;
use crate::store::StoreRootExt;
use crate::{abilities, access_policy, tools, App, DEFAULT_AGENT_MODEL};
use anyhow::Result;
use serde_json::{json, Value};
use std::sync::Arc;
use webagent_access_host_storage::AccessPolicyStore;
use webagent_actions_host_storage::ActionStore;
use webagent_chat_host_storage::TaskListStore;
#[derive(Clone)]
pub(crate) struct NativePolicy {
    pub(crate) host: crate::EngineHostState,
}
impl NativePolicy {
    pub(crate) fn new(app: &App) -> Self {
        Self {
            host: crate::EngineHostState::new(app),
        }
    }
}
impl webagent_engine::runtime::ports::AgentPolicy<crate::store::Store> for NativePolicy {
    fn default_model() -> &'static str {
        DEFAULT_AGENT_MODEL
    }
    fn selection<'a>(
        &'a self,
        store: &'a crate::store::Store,
    ) -> impl std::future::Future<Output = Result<webagent_models::provider::ProviderSelection>>
           + Send
           + 'a {
        async move {
            let value = store.agent_model().await?;
            webagent_models::provider::ProviderSelection::parse(&value, DEFAULT_AGENT_MODEL)
        }
    }
    fn modes<'a>(
        &'a self,
        store: &'a crate::store::Store,
        agent: &'a str,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a {
        crate::agents_api::modes_config(store, agent)
    }
    fn resolve_mode(config: &Value, id: &str) -> Result<Value> {
        webagent_agents::modes::resolve(config, id)
    }
    fn removed_mode() -> Value {
        webagent_agents::modes::defaults()[0].clone()
    }
    fn new_chat_mode<'a>(
        &'a self,
        store: &'a crate::store::Store,
        agent: &'a str,
        config: &'a Value,
    ) -> impl std::future::Future<Output = Result<String>> + Send + 'a {
        crate::chat_config::new_chat_mode(store, &self.host.chat_preferences_path, agent, config)
    }
    fn abilities<'a>(
        &'a self,
        store: &'a crate::store::Store,
        agent: &'a str,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a {
        store.agent_abilities_for(agent)
    }
    fn main_chat_schedule_approval<'a>(
        &'a self,
        store: &'a crate::store::Store,
        agent: &'a str,
        sid: &'a str,
    ) -> impl std::future::Future<Output = Result<Option<String>>> + Send + 'a {
        async move {
            let state = Box::pin(store.for_agent(agent).await?.main_chat_state()).await?;
            if !store.main_notes_ability_on(agent).await? {
                return Ok(None);
            }
            Ok(
                (state["settings"]["enabled"] == true && state["session_id"] == sid)
                    .then(|| {
                        state["settings"]["schedule_approval"]
                            .as_str()
                            .map(str::to_owned)
                    })
                    .flatten(),
            )
        }
    }
    fn unresolved_model_roles<'a>(
        &'a self,
        store: &'a crate::store::Store,
        agent: &'a str,
        roles: &'a [String],
    ) -> impl std::future::Future<Output = Result<Vec<String>>> + Send + 'a {
        async move {
            let catalog = store.agent_model_catalog(agent).await?;
            // Unknown role keys fail closed: the ability stays hidden.
            Ok(roles
                .iter()
                .filter(|role| {
                    serde_json::from_value::<webagent_models::model_selection::ModelRole>(json!(
                        role
                    ))
                    .map_or(true, |parsed| catalog.resolve_role(agent, parsed).is_err())
                })
                .cloned()
                .collect())
        }
    }
}
impl webagent_engine::runtime::ports::NativePolicy for NativePolicy {}

impl webagent_engine::runtime::ports::CredentialBindings<crate::store::Store> for NativePolicy {
    fn declares(name: &str) -> bool {
        crate::credential_authorization::declaration(name).is_some()
    }
    fn valid<'a>(
        &'a self,
        store: &'a crate::store::Store,
        run: &'a Value,
        pending: &'a Value,
    ) -> impl std::future::Future<Output = Result<bool>> + Send + 'a {
        crate::credential_authorization::valid(store, run, pending)
    }
    fn resolve<'a>(
        &'a self,
        store: &'a crate::store::Store,
        run: &'a Value,
        name: &'a str,
        args: &'a Value,
    ) -> impl std::future::Future<Output = Result<Option<Value>>> + Send + 'a {
        crate::credential_authorization::resolve(store, run, name, args)
    }
}

impl webagent_engine::runtime::ports::SkillSources<crate::store::Store> for NativePolicy {
    fn own_skills<'a>(
        &'a self,
        store: &'a crate::store::Store,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a {
        store.list_own_skills()
    }
    fn tool_marker(name: &str) -> String {
        webagent_abilities::selection::marker(name)
    }
    fn apply_skill_selection(run: &mut Value, result: &Value) {
        tools::core_skills::apply_selection(run, result)
    }
}
impl webagent_engine::runtime::ports::PromptSlots<crate::store::Store> for NativePolicy {
    fn prompt_slots<'a>(
        &'a self,
        store: &'a crate::store::Store,
        agent: &'a str,
    ) -> impl std::future::Future<Output = Result<Vec<Value>>> + Send + 'a {
        store.instruction_slots(agent)
    }
}
impl webagent_engine::runtime::ports::MainGuidance<crate::store::Store> for NativePolicy {
    fn main_guidance<'a>(
        &'a self,
        store: &'a crate::store::Store,
        agent: &'a str,
        sid: &'a str,
    ) -> impl std::future::Future<Output = Result<Option<String>>> + Send + 'a {
        crate::main_chat::guidance_store(store, agent, sid)
    }
    fn main_notes<'a>(
        &'a self,
        store: &'a crate::store::Store,
        agent: &'a str,
        sid: &'a str,
        requester: &'a str,
        basis: &'a str,
        access: Option<&'a crate::access::authority::LiveAccess>,
    ) -> impl std::future::Future<Output = Result<(Vec<(String, String)>, Vec<(u64, String)>)>> + Send + 'a
    {
        crate::main_chat::notes_context_store(store, agent, sid, requester, basis, access)
    }
    fn session_tasks<'a>(
        &'a self,
        store: &'a crate::store::Store,
        sid: &'a str,
        basis: &'a str,
    ) -> impl std::future::Future<Output = Result<webagent_engine::runtime::ports::TaskContext>>
           + Send
           + 'a {
        store.task_list_context(sid, basis)
    }
    fn session_tasks_end<'a>(
        &'a self,
        store: &'a crate::store::Store,
        sid: &'a str,
        rid: &'a str,
        reply: Option<&'a str>,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a {
        store.task_list_settle(sid, rid, reply)
    }
    fn session_tasks_left<'a>(
        &'a self,
        store: &'a crate::store::Store,
        sid: &'a str,
        worked: bool,
        n: u64,
        of: u64,
    ) -> impl std::future::Future<Output = Result<Option<(String, String)>>> + Send + 'a {
        store.task_list_left(sid, worked, n, of)
    }
    fn guard_messages<'a>(
        &'a self,
        store: &'a crate::store::Store,
        sid: &'a str,
        rid: &'a str,
        count: usize,
    ) -> impl std::future::Future<Output = Result<Vec<(String, String)>>> + Send + 'a {
        store.guard_messages(sid, rid, count)
    }
    fn session_task_gate<'a>(
        &'a self,
        store: &'a crate::store::Store,
        sid: &'a str,
        rid: &'a str,
        pending_id: &'a str,
        generation: &'a str,
        batch_writes: &'a [Value],
        every_tool: bool,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a {
        async move {
            store
                .task_list_gate(sid, rid, pending_id, generation, batch_writes, every_tool)
                .await?;
            Ok(())
        }
    }
    fn steward_event(&self, store: &crate::store::Store, sid: &str, kind: &str, source: Value) {
        // A build without the administrator feature has no broker steward.
        #[cfg(not(feature = "administrator"))]
        let _ = (store, sid, kind, source);
        #[cfg(feature = "administrator")]
        {
            use webagent_administration::steward;
            // Only the bounded fields leave: never the pending call's arguments.
            let detail = match kind {
                "approval_opened" => steward::approval_opened(&source),
                "turn_needs_input" => {
                    steward::turn_needs_input(source["run_id"].as_str().unwrap_or_default())
                }
                _ => return,
            };
            let user = store.current_user_id();
            tools::administrator::steward_event(&self.host.build_socket, user, sid, kind, detail);
        }
    }
}

impl webagent_engine::runtime::ports::ModelDiagnostics<crate::store::Store> for NativePolicy {
    fn provider_enabled(&self, store: &crate::store::Store) -> bool {
        crate::diagnostics::provider_enabled(store)
    }
    fn failure(
        &self,
        store: &crate::store::Store,
        evidence: &Value,
        error: &anyhow::Error,
        action: &str,
    ) {
        crate::diagnostics::failure(store, evidence, error, action)
    }
    fn provider_stop(&self, store: &crate::store::Store, run: &Value, error: &anyhow::Error) {
        // A build without the administrator feature has no broker steward.
        #[cfg(not(feature = "administrator"))]
        let _ = (store, run, error);
        #[cfg(feature = "administrator")]
        {
            use webagent_administration::steward;
            let detail = steward::provider_error_stop(run, &format!("{error:#}"));
            let sid = run["session_id"].as_str().unwrap_or_default();
            let user = store.current_user_id();
            let socket = &self.host.build_socket;
            tools::administrator::steward_event(socket, user, sid, "provider_error_stop", detail);
        }
    }
}

impl webagent_engine::runtime::ports::InstallationAccess<crate::store::Store> for NativePolicy {
    fn installation_access<'a>(
        &'a self,
        store: &'a crate::store::Store,
        user: &'a str,
        agent: &'a str,
    ) -> impl std::future::Future<Output = Result<access_policy::LiveAccess>> + Send + 'a {
        store.live_access(user, agent)
    }
}

impl webagent_engine::runtime::ports::ContextDiagnostics<crate::store::Store> for NativePolicy {
    fn assembly(
        &self,
        store: &crate::store::Store,
        run: &Value,
        request: &crate::context_input::Request<'_>,
        result: &Result<crate::context_assembly::Prepared<'_>>,
    ) -> Option<Value> {
        crate::diagnostics::assembly(store, run, request, result)
    }
    fn validation(
        &self,
        store: &crate::store::Store,
        run: &Value,
        code: &'static str,
        stage: &'static str,
    ) -> Option<Value> {
        crate::diagnostics::validation(store, run, code, stage)
    }
    fn summary(
        &self,
        store: &crate::store::Store,
        run: &Value,
        request: &crate::context_input::Request<'_>,
        result: &Result<()>,
    ) -> Option<Value> {
        crate::diagnostics::summary(store, run, request, result)
    }
}

impl webagent_engine::runtime::ports::ProviderUsage for NativePolicy {
    fn record_usage(run: &mut Value, response: &Value) {
        crate::usage::record(run, response)
    }
}

impl webagent_engine::runtime::ports::StartupPolicy<crate::store::Store> for NativePolicy {
    fn startup_resume<'a>(
        &'a self,
        store: &'a crate::store::Store,
    ) -> impl std::future::Future<Output = Result<bool>> + Send + 'a {
        crate::services::startup_resume_enabled(store)
    }
}

impl
    webagent_engine::runtime::ports::PublicationObservation<crate::store::Store, abilities::Catalog>
    for NativePolicy
{
    fn record_source_adoption(
        &self,
        store: &crate::store::Store,
        catalog: &Arc<abilities::Catalog>,
    ) {
        match crate::live_assets::catalog(catalog) {
            Ok(snapshot) => {
                let _ = crate::live_assets::record_adoption(&store.root, "loop", &snapshot);
            }
            Err(_) => tracing::error!("Ability catalog unavailable; adoption skipped"),
        }
    }
}

impl webagent_engine::runtime::followup::FollowupQueue<crate::store::Store> for NativePolicy {
    fn followup_queue<'a>(
        &'a self,
        store: &'a crate::store::Store,
        sid: &'a str,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a {
        store.followup_queue(sid)
    }
    fn followup_revision<'a>(
        &'a self,
        store: &'a crate::store::Store,
        sid: &'a str,
    ) -> impl std::future::Future<Output = Result<Option<[Option<i64>; 2]>>> + Send + 'a {
        async move { store.followup_revision(sid).await.map(Some) }
    }
    fn followup_consume<'a>(
        &'a self,
        store: &'a crate::store::Store,
        sid: &'a str,
        choice: &'a str,
        run: &'a mut Value,
    ) -> impl std::future::Future<Output = Result<bool>> + Send + 'a {
        store.followup_consume(sid, choice, run)
    }
}
