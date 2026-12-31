//! Engine call orchestration over actual Models services and the original owner admission fences.
use crate::ports::{AgentMetadata, Records};
use anyhow::{anyhow, Result};
use serde_json::Value;
use std::{future::Future, sync::Arc};
use tokio::sync::{Mutex, RwLock};
use tokio_util::sync::CancellationToken;
use webagent_models::{
    model_selection::{Candidate, SelectionPlan},
    provider::ProviderSelection,
    runtime::{Runtime, SessionAuthority},
    storage::{Repository, RuntimeStorage},
    transport::Provider,
};
/// Borrow the existing application/agent resources; keys, routing and codec stay with Storage.
pub trait ModelRecords: Records + AgentMetadata + RuntimeStorage {
    fn application_pool(&self) -> &sqlx::SqlitePool;
    fn accounts_pool(&self) -> &sqlx::SqlitePool;
    fn agent_id(&self) -> &str;
}
/// Original Modules admission binding, rechecked at the same call points as root orchestration.
pub trait ModuleAuthority: Sync {
    fn binding_valid<'a>(
        &'a self,
        run: &'a Value,
    ) -> impl Future<Output = Result<bool>> + Send + 'a;
}
pub struct ModelServices<'a, S: ModelRecords, M, Q> {
    store: &'a S,
    provider: &'a Provider,
    gate: &'a Arc<webagent_gate::Gate>,
    refresh: &'a Arc<Mutex<()>>,
    login: &'a Arc<RwLock<Option<Value>>>,
    stop: &'a CancellationToken,
    modules: M,
    authority: Q,
}
impl<'a, S: ModelRecords, M: ModuleAuthority, Q: SessionAuthority> ModelServices<'a, S, M, Q> {
    pub fn new(
        store: &'a S,
        provider: &'a Provider,
        gate: &'a Arc<webagent_gate::Gate>,
        refresh: &'a Arc<Mutex<()>>,
        login: &'a Arc<RwLock<Option<Value>>>,
        stop: &'a CancellationToken,
        modules: M,
        authority: Q,
    ) -> Self {
        Self {
            store,
            provider,
            gate,
            refresh,
            login,
            stop,
            modules,
            authority,
        }
    }
    fn repository(&self) -> Repository<'_, S> {
        Repository::new(
            AgentMetadata::root(self.store),
            ModelRecords::application_pool(self.store),
            ModelRecords::accounts_pool(self.store),
            AgentMetadata::agent_pool(self.store),
            ModelRecords::agent_id(self.store),
            Records::current_user_id(self.store),
            self.store,
        )
    }
    fn models_runtime(&self) -> Runtime<'_, S> {
        Runtime::new(
            self.repository(),
            self.provider,
            self.gate,
            self.refresh,
            self.login,
            self.stop,
        )
    }
    /// The models `agent` can use: its owner's partition and its roster (never the caller's).
    pub async fn agent_model_catalog(
        &self,
        agent: &str,
    ) -> Result<webagent_models::model_selection::Catalog> {
        self.repository().agent_model_catalog(agent).await
    }
    pub async fn pin_model_plan(
        &self,
        plan: &mut SelectionPlan,
        actor: &str,
        session: Option<&str>,
    ) -> Result<()> {
        self.models_runtime()
            .pin_model_plan(plan, actor, session, &self.authority)
            .await
    }
    pub async fn run_candidate(&self, run: &Value) -> Result<Option<Candidate>> {
        if !self.modules.binding_valid(run).await? {
            return Err(anyhow!("Module admission revoked"));
        }
        self.models_runtime()
            .run_candidate(run, &self.authority)
            .await
    }
    pub async fn tokens_for(&self, selection: &ProviderSelection, run: &Value) -> Result<Value> {
        if !self.modules.binding_valid(run).await? {
            return Err(anyhow!("Module admission revoked"));
        }
        self.models_runtime()
            .tokens_for(selection, run, &self.authority)
            .await
    }
    pub async fn tokens_at(&self, owner: &str, reference: &str) -> Result<Value> {
        self.models_runtime().tokens_at(owner, reference).await
    }
    /// Credentials for one model health probe.
    pub async fn probe_tokens(&self, candidate: &Candidate) -> Result<Value> {
        self.models_runtime().probe_tokens(candidate).await
    }
    /// Every target in the published roster of a non-stopped agent.
    pub async fn probe_targets(&self) -> Result<Vec<(String, Candidate)>> {
        self.repository().probe_targets().await
    }
    /// Inactive targets whose next probe is due now.
    pub async fn due_probes(&self, at: u64) -> Result<Vec<webagent_models::health::HealthRecord>> {
        self.repository().due_probes(at).await
    }
    /// Targets with a manual probe requested now.
    pub async fn due_probe_requests(&self, at: u64) -> Result<Vec<String>> {
        self.repository().due_probe_requests(at).await
    }
    /// Claim one manual probe request; one caller gets it.
    pub async fn take_probe_request(&self, target: &str, at: u64) -> Result<bool> {
        self.repository().take_probe_request(target, at).await
    }
    /// One target's health record.
    pub async fn model_health(
        &self,
        target: &str,
    ) -> Result<Option<webagent_models::health::HealthRecord>> {
        self.repository().model_health(target).await
    }
    /// Take the server-wide probe worker lease.
    pub async fn acquire_probe_worker(&self, owner: &str, at: u64, ttl: u64) -> Result<bool> {
        self.repository().acquire_probe_worker(owner, at, ttl).await
    }
    /// Claim one target for a probe.
    pub async fn claim_probe(
        &self,
        target: &str,
        expected_version: u64,
        owner: &str,
        at: u64,
        lease_until: u64,
    ) -> Result<bool> {
        self.repository()
            .claim_probe(target, expected_version, owner, at, lease_until)
            .await
    }
    /// Apply a version-checked probe result.
    pub async fn apply_probe_result(
        &self,
        target: &str,
        expected_version: u64,
        success: bool,
        manual: bool,
        at: u64,
    ) -> Result<bool> {
        self.repository()
            .apply_probe_result(target, expected_version, success, manual, at)
            .await
    }
    /// Record that one model target failed, in the shared health record.
    pub async fn record_model_failure(
        &self,
        target: &str,
        reason: webagent_models::health::HealthReason,
    ) -> Result<()> {
        self.repository()
            .record_model_failure(target, reason, crate::now())
            .await
            .map(|_| ())
    }
}

/// Short-lived adapters bind each existing authority call to the Runtime's current Store scope.
pub struct ModuleView<'a, M, S>(pub &'a M, pub &'a S);
impl<S: Sync, M: super::ports::ModuleBindings<S>> ModuleAuthority for ModuleView<'_, M, S> {
    fn binding_valid<'a>(
        &'a self,
        run: &'a Value,
    ) -> impl Future<Output = Result<bool>> + Send + 'a {
        self.0.binding_valid(self.1, run)
    }
}
/// The step's `CallContext` access answers for its own caller, session and agent; any other
/// identity is read live, so it never answers for someone else.
pub struct ContextView<'a, H, S> {
    pub chat: &'a H,
    pub store: &'a S,
    pub access: &'a webagent_access::authority::LiveAccess,
    pub session: &'a str,
}
impl<S: Sync, H: super::ports::ChatAuthority<S>> SessionAuthority for ContextView<'_, H, S> {
    fn live_access<'a>(
        &'a self,
        user: &'a str,
        session: &'a str,
        agent: &'a str,
    ) -> impl Future<Output = Result<webagent_access::authority::LiveAccess>> + Send + 'a {
        async move {
            if user == self.access.principal.user_id
                && agent == self.access.agent_id
                && session == self.session
            {
                return Ok(self.access.clone());
            }
            self.chat
                .live_access(self.store, user, session, agent)
                .await
        }
    }
}
pub struct SessionView<'a, H, S>(pub &'a H, pub &'a S);
impl<S: Sync, H: super::ports::ChatAuthority<S>> SessionAuthority for SessionView<'_, H, S> {
    fn live_access<'a>(
        &'a self,
        user: &'a str,
        session: &'a str,
        agent: &'a str,
    ) -> impl Future<Output = Result<webagent_access::authority::LiveAccess>> + Send + 'a {
        self.0.live_access(self.1, user, session, agent)
    }
}
