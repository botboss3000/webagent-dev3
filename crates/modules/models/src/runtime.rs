//! Models call admission, credential refresh and subscription authorization using existing shared handles.
use crate::{
    account_catalog, model_selection, provider,
    storage::{Repository, RuntimeStorage},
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
    /// Whether `run` serves a hidden Chat designer session: its own mark, or the session's record
    /// as the chat's access reads it (`only_tools`), so a call built from a copy of the run that
    /// dropped the mark (compaction, closing status, naming, keep-alive) is judged the same.
    async fn hidden_designer<A: SessionAuthority>(
        &self,
        run: &Value,
        authority: &A,
    ) -> Result<bool> {
        let sid = run["session_id"].as_str().unwrap_or("");
        if run["designer_hidden"] == true {
            return Ok(true);
        }
        if sid.is_empty() {
            return Ok(false);
        }
        let requester = run["requester_user_id"]
            .as_str()
            .unwrap_or(self.store.current_user_id());
        let agent = run["agent_id"].as_str().unwrap_or("");
        Ok(authority
            .live_access(requester, sid, agent)
            .await?
            .only_tools
            .is_some())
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
            let mut tokens = self
                .store
                .platform_tokens_with_access(requester, pin, &access)
                .await?;
            if selection.provider.is_bridge() {
                tokens["bridge_agent"] = run["agent_id"].clone();
                // A platform call is never the link owner's own chat, so a hidden Chat designer
                // run always needs a sandboxed client (as below).
                let hidden = self.hidden_designer(run, authority).await?;
                tokens["bridge_sandbox_only"] = serde_json::json!(sandbox_only(hidden, false));
            }
            return Ok(tokens);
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
                let hidden = self.hidden_designer(run, authority).await?;
                tokens["bridge_sandbox_only"] = serde_json::json!(sandbox_only(hidden, owner_chat));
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
    pub async fn pin_model_plan<A: SessionAuthority>(
        &self,
        plan: &mut model_selection::SelectionPlan,
        actor: &str,
        session: Option<&str>,
        authority: &A,
    ) -> Result<()> {
        let capability = match plan.role {
            model_selection::ModelRole::Image => "image",
            model_selection::ModelRole::Voice => "voice",
            model_selection::ModelRole::Decision
            | model_selection::ModelRole::DecisionDefault
            | model_selection::ModelRole::Scout => "decision",
            model_selection::ModelRole::Dictation => "transcription",
            _ => "text",
        };
        let mut kept = Vec::with_capacity(plan.candidates.len());
        for (index, mut candidate) in std::mem::take(&mut plan.candidates).into_iter().enumerate() {
            if let Some(previous) = candidate.platform.clone() {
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
                    // A backup removed from (or changed in) the published catalog is dropped,
                    // as selection drops unusable aliases; only a gone primary fails the plan.
                    _ if index > 0 => continue,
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
            } else if !match session {
                Some(session) => {
                    authority
                        .live_access(actor, session, &plan.agent_id)
                        .await?
                }
                None => self.store.live_access(actor, &plan.agent_id).await?,
            }
            .model_allowed(&candidate.upstream_model, &candidate.connection_owner_id)
            {
                return Err(anyhow!("BYO model outside tier"));
            }
            kept.push(candidate);
        }
        plan.candidates = kept;
        // The caller's capability level may set its own retry rules (Runtime settings).
        let access = match session {
            Some(session) => authority
                .live_access(actor, session, &plan.agent_id)
                .await
                .ok(),
            None => self.store.live_access(actor, &plan.agent_id).await.ok(),
        };
        let level = access
            .as_ref()
            .and_then(|a| a.capability_level.runtime.model_backup.clone());
        plan.backup_policy = Some(self.backup_policy_for(&plan.agent_id, level.as_ref()).await);
        Ok(())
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

    /// The fixture's access, narrowed as the chat's `live_access` narrows a hidden Chat designer
    /// session (`only_tools`), for session "hidden" only.
    struct HiddenAuthority<'a>(&'a Fixture);
    impl SessionAuthority for HiddenAuthority<'_> {
        fn live_access<'a>(
            &'a self,
            user: &'a str,
            session: &'a str,
            agent: &'a str,
        ) -> impl Future<Output = Result<webagent_access::authority::LiveAccess>> + Send + 'a
        {
            async move {
                let mut access = self.0.repo().live_access(user, agent).await?;
                if session == "hidden" {
                    access.only_tools = Some(webagent_access::authority::DESIGNER_RUN_TOOLS);
                }
                Ok(access)
            }
        }
    }

    /// A call built from a copy of a hidden Designer run that lost its mark (compaction, closing
    /// status, naming, keep-alive) is still judged hidden, from the session's own record.
    #[tokio::test]
    async fn a_hidden_designer_session_is_read_from_its_record_not_only_the_run() {
        let f = Fixture::new().await;
        let provider = provider::Provider::new();
        let gate = Arc::new(webagent_gate::Gate::new());
        let refresh = Arc::new(Mutex::new(()));
        let login = Arc::new(RwLock::new(None));
        let stop = CancellationToken::new();
        let runtime = Runtime::new(f.repo(), &provider, &gate, &refresh, &login, &stop);
        let authority = HiddenAuthority(&f);
        let copy = json!({"agent_id":"shared_default","session_id":"hidden"});
        let other = json!({"agent_id":"shared_default","session_id":"plain"});
        let marked = json!({"agent_id":"shared_default","session_id":"","designer_hidden":true});
        assert!(runtime.hidden_designer(&copy, &authority).await.unwrap());
        assert!(!runtime.hidden_designer(&other, &authority).await.unwrap());
        assert!(runtime.hidden_designer(&marked, &authority).await.unwrap());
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

/// Someone else's hidden Chat designer chat never reaches an unsandboxed bridge client, not even
/// through an acknowledged route: the Designer's tool list does not bind the harness's own tools
/// there. `designer_hidden` on a run is set only by message admission (prepare_message).
fn sandbox_only(hidden: bool, owner_chat: bool) -> bool {
    !owner_chat && hidden
}

#[cfg(test)]
mod sandbox_only_tests {
    /// Platform calls pass `owner_chat` false, so every hidden Designer run on them is confined.
    #[test]
    fn a_hidden_designer_run_needs_a_sandbox_unless_it_is_the_owners() {
        assert!(super::sandbox_only(true, false));
        assert!(!super::sandbox_only(true, true));
        assert!(!super::sandbox_only(false, false));
    }
}
