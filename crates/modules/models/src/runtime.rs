//! Models call admission, credential refresh and subscription authorization using existing shared handles.
use crate::{
    account_catalog,
    catalog_switch::{CatalogBlocked, CatalogReason},
    model_selection, provider,
    storage::{Repository, RuntimeStorage},
    transport::meter::FACTS,
};
use anyhow::{anyhow, Result};
use axum::Json;
use serde_json::{json, Value};
use std::{
    future::Future,
    path::PathBuf,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::sync::{Mutex, RwLock};
use tokio_util::sync::CancellationToken;
pub trait SessionAuthority: Sync {
    fn live_access<'a>(
        &'a self,
        user: &'a str,
        session: &'a str,
        agent: &'a str,
    ) -> impl Future<Output = Result<webagent_access::authority::LiveAccess>> + Send + 'a;
}
pub struct Runtime<'a, C: RuntimeStorage> {
    pub(crate) store: Repository<'a, C>,
    pub(crate) provider: &'a provider::Provider,
    pub(crate) gate: &'a Arc<webagent_gate::Gate>,
    pub(crate) refresh: &'a Arc<Mutex<()>>,
    pub(crate) login: &'a Arc<RwLock<Option<Value>>>,
    pub(crate) stop: &'a CancellationToken,
}
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}
/// What a call with `run`'s credential is recorded as: its own `call_kind`, set on the temporary
/// run of a call whose model role says something else, or the role its model was chosen for.
fn call_kind(run: &Value) -> &str {
    use model_selection::ModelRole;
    if let Some(kind) = run["call_kind"].as_str() {
        return kind;
    }
    let role = serde_json::from_value(run["selection_plan"]["role"].clone()).unwrap_or_default();
    match role {
        ModelRole::Standard => "reply",
        ModelRole::Compaction => "summary",
        ModelRole::RunStatus => "status",
        ModelRole::SessionNaming => "naming",
        ModelRole::Manager | ModelRole::ReviewDecision => "safety_check",
        ModelRole::Decision | ModelRole::DecisionDefault | ModelRole::Scout => "decision",
        // Never "other": that is only the call that keeps a chat's cache ready, which its payer
        // reads on a line of its own.
        ModelRole::Helper | ModelRole::SystemDefault | ModelRole::Voice | ModelRole::Dictation => {
            "helper"
        }
        ModelRole::Image => "image",
    }
}
impl<'a, C: RuntimeStorage> Runtime<'a, C> {
    pub fn new(
        store: Repository<'a, C>,
        provider: &'a provider::Provider,
        gate: &'a Arc<webagent_gate::Gate>,
        refresh: &'a Arc<Mutex<()>>,
        login: &'a Arc<RwLock<Option<Value>>>,
        stop: &'a CancellationToken,
    ) -> Self {
        Self {
            store,
            provider,
            gate,
            refresh,
            login,
            stop,
        }
    }
    /// `owner`'s subscription tokens at `reference`, refreshed when about to expire. Read
    /// only from `owner`'s own model database.
    pub async fn tokens_at(&self, owner: &str, reference: &str) -> Result<Value> {
        let _lock = self.refresh.lock().await;
        let db = self.store.user_models(owner).await?;
        let mut tokens = db
            .get(reference)
            .await?
            .ok_or_else(|| anyhow!("Connect your ChatGPT subscription first"))?;
        if tokens["expires_at"].as_f64().unwrap_or(0.) < now() as f64 + 60. {
            tokens = self.provider.refresh(&tokens).await?;
            // Told apart from a failed read (see `tokens_for`): the provider already replaced the
            // old sign-in, so this must not be repeated.
            db.put(reference, &tokens)
                .await
                .map_err(|error| anyhow!("The refreshed sign-in was not saved: {error}"))?;
        }
        Ok(tokens)
    }

    /// Credentials for one model health probe, read from the connection owner's model database
    /// (or the platform's key store for a catalog model). No payer access or billing is asked:
    /// a probe checks the provider's own model health only.
    pub async fn probe_tokens(&self, candidate: &model_selection::Candidate) -> Result<Value> {
        if let Some(pin) = &candidate.platform {
            return self
                .store
                .platform_tokens_pinned(&pin.entry, &pin.credential_generation)
                .await;
        }
        let owner = candidate.connection_owner_id.as_str();
        if candidate.transport == model_selection::Transport::OpenaiSubscription {
            return self
                .tokens_at(owner, &candidate.credential_ref)
                .await
                .map_err(|error| {
                    if error.chain().any(|cause| cause.is::<sqlx::Error>()) {
                        return error;
                    }
                    provider::typed_failure(
                        model_selection::FailureKind::InvalidCredentials,
                        false,
                        "Assigned provider authorization unavailable; reconnect this connection",
                    )
                });
        }
        let mut tokens = self
            .store
            .user_models(owner)
            .await?
            .get(&candidate.credential_ref)
            .await?
            .ok_or_else(|| {
                provider::typed_failure(
                    model_selection::FailureKind::InvalidCredentials,
                    false,
                    "Save an API key for this connection",
                )
            })?;
        if tokens["api_key"].as_str().is_none_or(|s| s.is_empty()) {
            return Err(provider::typed_failure(
                model_selection::FailureKind::InvalidCredentials,
                false,
                "Provider API key unavailable",
            ));
        }
        if !candidate.bridge_clients.is_empty() {
            tokens["bridge_clients"] = json!(candidate.bridge_clients);
        }
        if let Some(route) = &candidate.bridge_route {
            tokens["bridge_route"] = json!(route);
        }
        if candidate.transport.provider_id().is_bridge() {
            tokens["bridge_owner_chat"] = json!(false);
        }
        Ok(tokens)
    }

    pub async fn tokens_for<A: SessionAuthority>(
        &self,
        selection: &provider::ProviderSelection,
        run: &Value,
        authority: &A,
    ) -> Result<Value> {
        let candidate = self.run_candidate(run, authority).await?;
        // RUN-CREDENTIAL GUARD: `run_candidate` admits only the agent owner's own connections
        // (and platform entries, whose keys stay in the Model Catalog database), so the
        // credential is read from the agent owner's model database and nowhere else: never the
        // chatting user's, never a third account's.
        let owner = candidate
            .as_ref()
            .map(|c| c.connection_owner_id.clone())
            .ok_or_else(|| anyhow!("API providers require an explicit connection"))?;
        if let Some(candidate) = &candidate {
            if selection.model != candidate.upstream_model
                || selection.provider != candidate.transport.provider_id()
            {
                return Err(anyhow!("Pinned model selection mismatch"));
            }
        }
        if let Some(pin) = candidate
            .as_ref()
            .and_then(|candidate| candidate.platform.as_ref())
        {
            // Read again with the run's chat right before the credential, so access lost since
            // run_candidate still refuses.
            let requester = run["requester_user_id"]
                .as_str()
                .unwrap_or(self.store.current_user_id());
            let access = authority
                .live_access(
                    requester,
                    run["session_id"].as_str().unwrap_or(""),
                    run["agent_id"].as_str().unwrap_or(""),
                )
                .await?;
            // CATALOG-SWITCH: asked here, right before a new call's credential, and not in
            // `run_candidate`, which also authorizes the tools of an answer already received.
            let mut tokens = self
                .store
                .platform_call_tokens(requester, pin, &access)
                .await?;
            if tokens[FACTS].is_object() {
                tokens[FACTS]["kind"] = json!(call_kind(run));
            }
            if selection.provider.is_bridge() {
                tokens["bridge_agent"] = run["agent_id"].clone();
            }
            return Ok(tokens);
        }
        // Models the owner connected are asked about only on the built-in Designer, where the
        // person pays and such a call would run at the owner's cost.
        if run["agent_id"] == webagent_configuration::designer::AGENT {
            let access = authority
                .live_access(
                    run["requester_user_id"]
                        .as_str()
                        .unwrap_or(self.store.current_user_id()),
                    run["session_id"].as_str().unwrap_or(""),
                    webagent_configuration::designer::AGENT,
                )
                .await?;
            if let Some(blocked) = candidate
                .as_ref()
                .and_then(|c| CatalogBlocked::of_candidate(&access, c))
            {
                return Err(blocked.error());
            }
        }
        let reference = candidate
            .as_ref()
            .map(|c| c.credential_ref.as_str())
            .unwrap_or("provider_tokens");
        if selection.provider == provider::ProviderId::OpenaiSubscription {
            self.tokens_at(&owner, reference).await.map_err(|error| {
                // The app could not read the stored sign-in; the sign-in itself may be fine.
                if error.chain().any(|cause| cause.is::<sqlx::Error>()) {
                    return error;
                }
                provider::typed_failure(
                    model_selection::FailureKind::InvalidCredentials,
                    false,
                    "Assigned provider authorization unavailable; reconnect this connection",
                )
            })
        } else {
            if candidate.is_none() {
                return Err(anyhow!("API providers require an explicit connection"));
            }
            let mut tokens = self
                .store
                .user_models(&owner)
                .await?
                .get(reference)
                .await?
                .ok_or_else(|| {
                    provider::typed_failure(
                        model_selection::FailureKind::InvalidCredentials,
                        false,
                        "Save an API key for this connection",
                    )
                })?;
            if tokens["api_key"].as_str().is_none_or(|s| s.is_empty()) {
                return Err(provider::typed_failure(
                    model_selection::FailureKind::InvalidCredentials,
                    false,
                    "Provider API key unavailable",
                ));
            }
            // A bridge call goes only to the clients its entry names (see `BridgeCall`).
            if let Some(clients) = candidate.as_ref().map(|c| &c.bridge_clients) {
                if !clients.is_empty() {
                    tokens["bridge_clients"] = serde_json::json!(clients);
                }
            }
            if let Some(route) = candidate.as_ref().and_then(|c| c.bridge_route.as_ref()) {
                tokens["bridge_route"] = serde_json::json!(route);
            }
            // Only the link owner's own chats may reach an unsandboxed (personal-use) client;
            // a run without a recorded requester is not the owner's (fail closed).
            if selection.provider.is_bridge() {
                let requester = run["requester_user_id"].as_str().unwrap_or("");
                let owner_chat = candidate.as_ref().is_some_and(|c| c.owner_chat(requester));
                tokens["bridge_owner_chat"] = serde_json::json!(owner_chat);
                // A route that lists agents answers only those.
                tokens["bridge_agent"] = run["agent_id"].clone();
            }
            Ok(tokens)
        }
    }
    pub async fn run_candidate<A: SessionAuthority>(
        &self,
        run: &Value,
        authority: &A,
    ) -> Result<Option<model_selection::Candidate>> {
        // Recovery cannot invent a role for an old run that never pinned one.
        let Some(value) = run.get("selection_plan").filter(|v| !v.is_null()) else {
            return Err(anyhow!(
                "Legacy run has no pinned role; start a new message after choosing a Text model"
            ));
        };
        let plan: model_selection::SelectionPlan = serde_json::from_value(value.clone())?;
        let state: model_selection::FailoverState =
            serde_json::from_value(run["failover_state"].clone())?;
        if plan.version != 2 || plan.agent_id != run["agent_id"].as_str().unwrap_or("") {
            return Err(anyhow!("Invalid pinned model plan identity"));
        }
        // The agent owner's partition: the run's models are the agent owner's, whoever chats.
        let catalog = self.store.agent_model_catalog(&plan.agent_id).await?;
        // Membership, account ceiling and roster revocation remain live even for recovered plans.
        let candidate = plan
            .candidates
            .get(state.candidate_index)
            .ok_or_else(|| anyhow!("Candidate missing"))?;
        let requester = run["requester_user_id"]
            .as_str()
            .unwrap_or(self.store.current_user_id());
        let access = authority
            .live_access(
                requester,
                run["session_id"].as_str().unwrap_or(""),
                &plan.agent_id,
            )
            .await?;
        let model_owner = catalog
            .connections
            .get(&candidate.connection_id)
            .map_or("", |connection| connection.owner_id.as_str());
        if !access.admitted()
            || (candidate.platform.is_none()
                && !access.model_allowed(&candidate.upstream_model, model_owner))
        {
            return Err(anyhow!("Model grant revoked"));
        }
        if catalog
            .agent_models
            .get(&plan.agent_id)
            .is_none_or(|m| !m.entry_ids.contains(&candidate.entry_id))
        {
            return Err(anyhow!("Candidate grant revoked"));
        }
        let mut candidate = plan
            .authorize_candidate(
                state.candidate_index,
                &catalog.entries,
                &catalog.connections,
            )?
            .clone();
        // Only the agent owner's own connection, or an adopted platform entry, may answer
        // (owner decision 2026-12-04): a record of any other account is refused, so no other
        // account's credential is ever read for this run.
        let platform = candidate.platform.is_some()
            || catalog.platform_sources.contains_key(&candidate.entry_id);
        if model_owner != catalog.owner_id
            && !(platform && model_owner == crate::agent_rosters::PLATFORM_OWNER)
        {
            return Err(anyhow!("Model of another owner"));
        }
        // The live owner, not the one recorded when the plan was made (`Candidate::owner_chat`).
        // A bridge model on the agent is answered by the agent owner's link for every caller
        // the agent admits; a member's own link is never used.
        candidate.connection_owner_id = model_owner.to_owned();
        if let Some(pin) = &candidate.platform {
            let live = catalog
                .platform_sources
                .get(&candidate.entry_id)
                .ok_or_else(|| anyhow!("Platform provenance removed"))?;
            if live.entry.id != pin.entry.id {
                return Err(anyhow!("Platform provenance changed"));
            }
            // The access read above with the run's chat, in this same call.
            self.store
                .platform_tokens_with_access(requester, pin, &access)
                .await?;
        } else if catalog.platform_sources.contains_key(&candidate.entry_id) {
            return Err(anyhow!("Platform provenance missing from plan"));
        }
        Ok(Some(candidate))
    }
    /// Pins `plan` for a new use of its models: live catalog entries, the caller's access and
    /// the backup policy. While the agent owner's catalog switch is off, catalog models are left
    /// out: the next allowed backup comes first, then the plan's stand-ins
    /// (`SelectionPlan::stand_ins`), and the saved order does not change. An own model without a
    /// saved key or sign-in does not answer for a refused one. A model for administrators only is
    /// left out the same way for a payer who is none. With no model left the error is
    /// [`CatalogBlocked`]; it names a balance only where one would open a model of the plan.
    pub async fn pin_model_plan<A: SessionAuthority>(
        &self,
        plan: &mut model_selection::SelectionPlan,
        actor: &str,
        session: Option<&str>,
        authority: &A,
    ) -> Result<()> {
        let access = match session {
            Some(session) => authority.live_access(actor, session, &plan.agent_id).await,
            None => self.store.live_access(actor, &plan.agent_id).await,
        }?;
        let refusal = |candidate: &model_selection::Candidate| {
            CatalogBlocked::of_candidate(&access, candidate)
        };
        let inactive = self.store.inactive_model_targets().await?;
        let mut candidates = std::mem::take(&mut plan.candidates);
        crate::health::retain_active_candidates(&mut candidates, &inactive);
        let mut blocked =
            CatalogBlocked::of(&access).or_else(|| candidates.iter().find_map(refusal));
        let mut refused = candidates.first().and_then(refusal).is_some();
        let mut kept = Vec::with_capacity(candidates.len());
        let mut left_out = Vec::new();
        for (index, candidate) in candidates.into_iter().enumerate() {
            if refusal(&candidate).is_some() {
                left_out.push(candidate);
                continue;
            }
            // Whoever answers for the refused model has to be able to.
            if refused && !self.credential_saved(&candidate).await? {
                continue;
            }
            // A backup removed from (or changed in) the published catalog is dropped, as
            // selection drops unusable aliases; only a gone primary fails the plan.
            if let Some(candidate) = self
                .pin_candidate(candidate, plan.role, actor, &access, index > 0)
                .await?
            {
                if let Some(closed) = refused_entry(&access, &candidate) {
                    refused |= index == 0;
                    blocked.get_or_insert(closed);
                    continue;
                }
                kept.push(candidate);
            }
        }
        let stand_ins = std::mem::take(&mut plan.stand_ins);
        if let Some(blocked) = blocked.filter(|_| kept.is_empty()) {
            for candidate in stand_ins {
                if refusal(&candidate).is_some() {
                    left_out.push(candidate);
                    continue;
                }
                if inactive.contains(&crate::health::candidate_target(&candidate)) {
                    continue;
                }
                if !self.credential_saved(&candidate).await? {
                    continue;
                }
                // One that cannot be used either is passed over: the switch is the reason.
                if let Ok(Some(candidate)) = self
                    .pin_candidate(candidate, plan.role, actor, &access, true)
                    .await
                {
                    if refused_entry(&access, &candidate).is_none() {
                        kept.push(candidate);
                    }
                }
            }
            if kept.is_empty() {
                let closed = self.closed_whatever_paid(&access, &left_out).await?;
                return Err(closed.unwrap_or(blocked).error());
            }
            kept.truncate(model_selection::MAX_CANDIDATES);
        }
        plan.candidates = kept;
        // The caller's capability level may set its own retry rules (Runtime settings).
        let level = access.capability_level.runtime.model_backup.as_ref();
        plan.backup_policy = Some(self.backup_policy_for(&plan.agent_id, level).await);
        Ok(())
    }
    /// The refusal of a plan whose catalog models a missing balance `left_out`, when the published
    /// catalog closes all of them to the payer anyway: paying or waiting would not help.
    async fn closed_whatever_paid(
        &self,
        access: &webagent_access::authority::LiveAccess,
        left_out: &[model_selection::Candidate],
    ) -> Result<Option<CatalogBlocked>> {
        let roster = self.store.platform_roster().await?;
        let published = roster.as_ref().and_then(|roster| roster.published());
        let mut refusal = None;
        for pin in left_out.iter().filter_map(|c| c.platform.as_ref()) {
            // One that is gone from the catalog opens for nobody either.
            let Some(entry) = published.and_then(|p| p.entries.get(&pin.entry.id)) else {
                continue;
            };
            let blocked = CatalogBlocked::of_entry(access, entry);
            if blocked.as_ref().map(|b| b.reason) != Some(CatalogReason::AdminsOnly) {
                return Ok(None);
            }
            refusal = blocked;
        }
        Ok(refusal)
    }
    /// Whether an own model's key or sign-in is saved. A catalog entry's is not kept with it.
    async fn credential_saved(&self, candidate: &model_selection::Candidate) -> Result<bool> {
        if candidate.platform.is_some() {
            return Ok(true);
        }
        let models = self
            .store
            .user_models(&candidate.connection_owner_id)
            .await?;
        Ok(models.get(&candidate.credential_ref).await?.is_some())
    }
    /// One candidate of a plan pinned to its live catalog entry; `None` for an `optional` one
    /// that is gone from the published catalog.
    async fn pin_candidate(
        &self,
        mut candidate: model_selection::Candidate,
        role: model_selection::ModelRole,
        actor: &str,
        access: &webagent_access::authority::LiveAccess,
        optional: bool,
    ) -> Result<Option<model_selection::Candidate>> {
        let Some(previous) = candidate.platform.take() else {
            if !access.model_allowed(&candidate.upstream_model, &candidate.connection_owner_id) {
                return Err(anyhow!("BYO model outside tier"));
            }
            return Ok(Some(candidate));
        };
        let capability = match role {
            model_selection::ModelRole::Image => "image",
            model_selection::ModelRole::Voice => "voice",
            model_selection::ModelRole::Decision
            | model_selection::ModelRole::DecisionDefault
            | model_selection::ModelRole::Scout
            | model_selection::ModelRole::ReviewDecision => "decision",
            model_selection::ModelRole::Dictation => "transcription",
            _ => "text",
        };
        let source = account_catalog::Source {
            origin: account_catalog::Origin::Platform,
            entry_id: account_catalog::platform_id(&previous.entry.id),
        };
        let pin = match self.store.pin_platform_source(actor, &source).await {
            Ok(pin)
                if pin.entry.transport == candidate.transport
                    && pin.entry.capabilities.contains(capability) =>
            {
                pin
            }
            _ if optional => return Ok(None),
            _ => {
                return Err(anyhow!(
                    "Model \"{}\" is no longer available in the Model Catalog",
                    previous.entry.display_name
                ))
            }
        };
        candidate.upstream_model = pin.entry.upstream_model.clone();
        // The Model Catalog's effort when the agent sets none for this model.
        if candidate.default_effort.is_none() {
            candidate.default_effort = pin.entry.effort.clone();
        }
        candidate.platform = Some(pin);
        Ok(Some(candidate))
    }
    /// The agent's effective backup policy: the app policy with its valid overlay, if any.
    /// An unreadable overlay never blocks a run; the app policy applies.
    pub async fn backup_policy(&self, agent: &str) -> crate::backup_policy::BackupPolicy {
        self.backup_policy_for(agent, None).await
    }
    /// The agent's backup policy with a capability level's Runtime retry rules over it.
    pub async fn backup_policy_for(
        &self,
        agent: &str,
        level: Option<&serde_json::Value>,
    ) -> crate::backup_policy::BackupPolicy {
        use crate::backup_policy::{overlay_key, BackupPolicy};
        let base = BackupPolicy::live();
        let agent_policy = match self
            .store
            .storage
            .agent_document(agent, &overlay_key(agent))
            .await
        {
            Ok(Some(record)) => BackupPolicy::effective(&base, &record["overlay"]),
            _ => base,
        };
        match level {
            Some(overlay) => BackupPolicy::effective(&agent_policy, overlay),
            None => agent_policy,
        }
    }
    pub async fn provider_start_for(
        &self,
        credential_ref: String,
        connection_id: Option<String>,
    ) -> crate::api::Api {
        let app = self;

        let mut login = app.login.write().await;
        if login.as_ref().is_some_and(|v| v["status"] == "pending") {
            return Err(crate::api::conflict("Authorization already pending"));
        }
        let mut device = app.provider.device_start().await?;
        device["status"] = json!("pending");
        device["connection_id"] = json!(connection_id);
        let expires_at = device["expires_at"].as_u64().unwrap_or_else(|| now() + 900);
        let answer = json!({"verification_url":device["verification_url"],"user_code":device["user_code"],"expires_at":expires_at});
        *login = Some(device.clone());
        drop(login);
        let app = OwnedDeviceFlow::from_runtime(app);
        tokio::spawn(async move {
            let expires = expires_at;
            let interval = device["interval"].as_u64().unwrap_or(5).max(5);
            loop {
                tokio::select! {_=app.stop.cancelled()=>break,_=tokio::time::sleep(Duration::from_secs(interval))=>{}}
                let current = app.login.read().await.clone();
                if current.as_ref().is_none_or(|v| {
                    v["device_auth_id"] != device["device_auth_id"] || v["status"] != "pending"
                }) {
                    break;
                }
                if now() > expires {
                    if let Some(v) = app.login.write().await.as_mut() {
                        finish_login(v, "expired");
                    }
                    break;
                }
                match app.provider.device_poll(&device).await {
                    Ok(Some(tokens)) => {
                        app.publish_device_tokens(
                            &device,
                            &credential_ref,
                            connection_id.as_deref(),
                            &tokens,
                        )
                        .await;
                        break;
                    }
                    Ok(None) => {}
                    Err(_) => {
                        let mut login = app.login.write().await;
                        if let Some(v) = login.as_mut() {
                            if v["device_auth_id"] == device["device_auth_id"] {
                                finish_login(v, "failed");
                            }
                        }
                        break;
                    }
                }
            }
        });
        Ok(Json(answer))
    }
}

/// The refusal of a candidate that was just pinned to its live catalog entry.
fn refused_entry(
    access: &webagent_access::authority::LiveAccess,
    candidate: &model_selection::Candidate,
) -> Option<CatalogBlocked> {
    let pin = candidate.platform.as_ref()?;
    CatalogBlocked::of_entry(access, &pin.entry)
}

/// A finished device login (connected, failed or expired) keeps only what is read after it
/// ends: the status, its connection and the code shown on the Model page. The provider's other
/// device-flow fields (its device id, poll interval, expiry and any device secret) are dropped.
fn finish_login(login: &mut Value, status: &str) {
    *login = json!({
        "status": status,
        "connection_id": login["connection_id"].take(),
        "verification_url": login["verification_url"].take(),
        "user_code": login["user_code"].take(),
    });
}

struct OwnedDeviceFlow<C: RuntimeStorage> {
    root: PathBuf,
    app_pool: sqlx::SqlitePool,
    accounts_pool: sqlx::SqlitePool,
    agent_pool: sqlx::SqlitePool,
    agent_id: String,
    actor: String,
    storage: C,
    provider: provider::Provider,
    gate: Arc<webagent_gate::Gate>,
    refresh: Arc<Mutex<()>>,
    login: Arc<RwLock<Option<Value>>>,
    stop: CancellationToken,
}
impl<C: RuntimeStorage> OwnedDeviceFlow<C> {
    fn from_runtime(app: &Runtime<'_, C>) -> Self {
        Self {
            root: app.store.root.to_owned(),
            app_pool: app.store.app_pool.clone(),
            accounts_pool: app.store.accounts_pool.clone(),
            agent_pool: app.store.agent_pool.clone(),
            agent_id: app.store.agent_id.to_owned(),
            actor: app.store.actor.to_owned(),
            storage: app.store.storage.clone(),
            provider: app.provider.clone(),
            gate: app.gate.clone(),
            refresh: app.refresh.clone(),
            login: app.login.clone(),
            stop: app.stop.clone(),
        }
    }
    fn repo(&self) -> Repository<'_, C> {
        Repository::new(
            &self.root,
            &self.app_pool,
            &self.accounts_pool,
            &self.agent_pool,
            &self.agent_id,
            &self.actor,
            &self.storage,
        )
    }
    async fn publish_device_tokens(
        &self,
        device: &Value,
        credential_ref: &str,
        connection_id: Option<&str>,
        tokens: &Value,
    ) {
        // Serialize with catalog edits: revocation or replacing a connection
        // during OAuth cannot authorize the changed record after the fact.
        let _catalog_guard = self.gate.lock().await;
        let allowed = match connection_id {
            Some(id) => self
                .repo()
                .model_catalog_of(&self.actor)
                .await
                .ok()
                .and_then(|c| c.connections.get(id).cloned())
                .is_some_and(|c| !c.revoked && c.credential_ref == credential_ref),
            None => true,
        };
        let _guard = self.refresh.lock().await;
        let mut login = self.login.write().await;
        if login.as_ref().is_some_and(|v| {
            v["device_auth_id"] == device["device_auth_id"] && v["status"] == "pending"
        }) {
            // Only into the connection owner's own model database, and only when allowed.
            let saved = allowed
                && match self.repo().user_models(&self.actor).await {
                    Ok(db) => db.put(credential_ref, tokens).await.is_ok(),
                    Err(_) => false,
                };
            if saved {
                if let Some(v) = login.as_mut() {
                    finish_login(v, "connected");
                }
            } else if let Some(v) = login.as_mut() {
                finish_login(v, "failed");
            }
        }
    }
}

#[cfg(test)]
mod ownership_tests {
    use super::*;
    use crate::storage::fixtures::{byo_catalog, Fixture};
    use std::sync::atomic::Ordering;

    /// The payer reads what `other` cost as the cost of keeping chats ready, so no role may give it.
    #[test]
    fn only_the_keep_alive_call_names_itself_other() {
        use model_selection::ModelRole::*;
        for role in [
            Standard,
            SystemDefault,
            Image,
            Voice,
            Decision,
            DecisionDefault,
            Scout,
            Helper,
            Dictation,
            Compaction,
            SessionNaming,
            RunStatus,
            Manager,
            ReviewDecision,
        ] {
            let run = json!({"selection_plan":{"role":role}});
            assert_ne!(call_kind(&run), "other", "{}", role.label());
        }
        for role in [SystemDefault, Voice, Dictation] {
            assert_eq!(
                call_kind(&json!({"selection_plan":{"role":role}})),
                "helper"
            );
        }
        let ping = json!({"call_kind":"other","selection_plan":{"role":Standard}});
        assert_eq!(call_kind(&ping), "other");
    }

    #[tokio::test]
    async fn device_publication_rechecks_rotation_and_supersession_under_existing_gate() {
        let f = Fixture::new().await;
        let repo = f.repo_as("alice");
        let alice = f.storage.user_models("alice").await.unwrap();
        let mut catalog = byo_catalog();
        catalog.connections.get_mut("connection").unwrap().transport =
            model_selection::Transport::OpenaiSubscription;
        catalog
            .connections
            .get_mut("connection")
            .unwrap()
            .credential_ref = "provider_credential:old".into();
        repo.save_model_catalog(&catalog, 0).await.unwrap();
        let provider = provider::Provider::new();
        let gate = Arc::new(webagent_gate::Gate::new());
        let refresh = Arc::new(Mutex::new(()));
        let login = Arc::new(RwLock::new(Some(
            json!({"device_auth_id":"device-a","status":"pending","connection_id":"connection"}),
        )));
        let stop = CancellationToken::new();
        let runtime = Runtime::new(
            f.repo_as("alice"),
            &provider,
            &gate,
            &refresh,
            &login,
            &stop,
        );
        let flow = OwnedDeviceFlow::from_runtime(&runtime);
        let device = json!({"device_auth_id":"device-a"});
        let tokens = json!({"access_token":concat!("synthetic-p","rivate-token")});
        let mut rotated = repo.model_catalog_of("alice").await.unwrap();
        rotated
            .connections
            .get_mut("connection")
            .unwrap()
            .credential_ref = "provider_credential:new".into();
        repo.save_model_catalog(&rotated, rotated.revision)
            .await
            .unwrap();
        flow.publish_device_tokens(
            &device,
            "provider_credential:old",
            Some("connection"),
            &tokens,
        )
        .await;
        assert!(alice
            .get("provider_credential:old")
            .await
            .unwrap()
            .is_none());
        assert_eq!(login.read().await.as_ref().unwrap()["status"], "failed");
        assert!(login.read().await.as_ref().unwrap()["device_auth_id"].is_null());
        *login.write().await = Some(
            json!({"device_auth_id":"device-b","status":"pending","connection_id":"connection"}),
        );
        flow.publish_device_tokens(
            &device,
            "provider_credential:new",
            Some("connection"),
            &tokens,
        )
        .await;
        assert!(alice
            .get("provider_credential:new")
            .await
            .unwrap()
            .is_none());
        assert_eq!(
            login.read().await.as_ref().unwrap()["device_auth_id"],
            "device-b"
        );
        let new_device = json!({"device_auth_id":"device-b"});
        flow.publish_device_tokens(
            &new_device,
            "provider_credential:new",
            Some("connection"),
            &tokens,
        )
        .await;
        assert_eq!(
            alice.get("provider_credential:new").await.unwrap().unwrap(),
            tokens
        );
        assert_eq!(login.read().await.as_ref().unwrap()["status"], "connected");
        assert_eq!(
            login.read().await.as_ref().unwrap(),
            &json!({"status":"connected","connection_id":"connection",
                "verification_url":null,"user_code":null})
        );
        let bytes: Vec<u8> =
            sqlx::query_scalar("SELECT value FROM docs WHERE key='provider_credential:new'")
                .fetch_one(&alice.pool)
                .await
                .unwrap();
        assert!(!String::from_utf8_lossy(&bytes).contains("synthetic-private-token"));
    }

    #[tokio::test]
    async fn token_read_waits_for_the_same_refresh_mutex_before_storage_access() {
        let f = Fixture::new().await;
        let provider = provider::Provider::new();
        let gate = Arc::new(webagent_gate::Gate::new());
        let refresh = Arc::new(Mutex::new(()));
        let login = Arc::new(RwLock::new(None));
        let stop = CancellationToken::new();
        let runtime = Runtime::new(f.repo(), &provider, &gate, &refresh, &login, &stop);
        let tokens =
            json!({"access_token":concat!("synthetic-","fresh-token"),"expires_at":now()+3600});
        f.storage
            .user_models("admin")
            .await
            .unwrap()
            .put("provider_credential:fresh", &tokens)
            .await
            .unwrap();
        f.storage.reads.store(0, Ordering::Relaxed);
        let guard = refresh.lock().await;
        let pending = runtime.tokens_at("admin", "provider_credential:fresh");
        tokio::pin!(pending);
        assert!(
            tokio::time::timeout(Duration::from_millis(20), &mut pending)
                .await
                .is_err()
        );
        assert_eq!(f.storage.reads.load(Ordering::Relaxed), 0);
        drop(guard);
        assert_eq!(pending.await.unwrap(), tokens);
        assert_eq!(f.storage.reads.load(Ordering::Relaxed), 1);
    }

    /// Live access for the fixture's accounts, read from its records.
    struct FixtureAuthority<'a>(&'a Fixture);
    impl SessionAuthority for FixtureAuthority<'_> {
        fn live_access<'a>(
            &'a self,
            user: &'a str,
            _session: &'a str,
            agent: &'a str,
        ) -> impl Future<Output = Result<webagent_access::authority::LiveAccess>> + Send + 'a
        {
            async move { self.0.repo().live_access(user, agent).await }
        }
    }

    /// RUN-CREDENTIAL GUARD: another user's chat on a shared agent runs on the agent owner's
    /// key, read from the owner's model database; a credential of the same name in the
    /// chatting user's database is never used, and a plan naming a connection outside the
    /// owner's partition is refused.
    #[tokio::test]
    async fn a_shared_agent_runs_on_its_owners_key_and_nobody_elses() {
        let f = Fixture::new().await;
        let repo = f.repo();
        // Admin's own model on admin's agent; alice is a member.
        let mut catalog = byo_catalog();
        catalog.owner_id = "admin".into();
        for connection in catalog.connections.values_mut() {
            connection.owner_id = "admin".into();
            connection.allowed_agents.insert("shared_default".into());
        }
        for entry in catalog.entries.values_mut() {
            entry.owner_id = "admin".into();
            entry.allowed_agents.insert("shared_default".into());
        }
        catalog.agent_models.insert(
            "shared_default".into(),
            model_selection::AgentModels {
                retired_limits: Default::default(),
                efforts: Default::default(),
                agent_id: "shared_default".into(),
                owner_id: "admin".into(),
                entry_ids: vec!["model".into()],
                roles: [(
                    model_selection::ModelRole::Standard,
                    model_selection::RoleAssignment::new("model"),
                )]
                .into(),
                mode_models: Default::default(),
                aliases: Default::default(),
                compaction: Default::default(),
                revision: 1,
            },
        );
        let saved = repo.save_model_catalog(&catalog, 0).await.unwrap();
        let owner_key = json!({"api_key":concat!("fixture-","owner-value")});
        f.storage
            .user_models("admin")
            .await
            .unwrap()
            .put("provider_credential:synthetic", &owner_key)
            .await
            .unwrap();
        f.storage
            .user_models("alice")
            .await
            .unwrap()
            .put(
                "provider_credential:synthetic",
                &json!({"api_key":concat!("fixture-","member-value")}),
            )
            .await
            .unwrap();
        let plan = saved.resolve("shared_default").unwrap();
        let run = json!({"agent_id":"shared_default","session_id":"","requester_user_id":"alice",
            "selection_plan":plan,"failover_state":model_selection::FailoverState::default()});
        let provider = provider::Provider::new();
        let gate = Arc::new(webagent_gate::Gate::new());
        let refresh = Arc::new(Mutex::new(()));
        let login = Arc::new(RwLock::new(None));
        let stop = CancellationToken::new();
        let runtime = Runtime::new(
            f.repo_as("alice"),
            &provider,
            &gate,
            &refresh,
            &login,
            &stop,
        );
        let selection = provider::ProviderSelection {
            provider: provider::ProviderId::Deepseek,
            model: "model-a".into(),
        };
        let authority = FixtureAuthority(&f);
        let tokens = runtime
            .tokens_for(&selection, &run, &authority)
            .await
            .unwrap();
        assert_eq!(tokens["api_key"], owner_key["api_key"]);
        // A plan naming a connection the owner's partition does not hold is refused.
        let mut forged = plan.clone();
        forged.candidates[0].connection_id = "elsewhere".into();
        let mut run = run.clone();
        run["selection_plan"] = json!(forged);
        assert!(runtime
            .tokens_for(&selection, &run, &authority)
            .await
            .is_err());
    }
}
