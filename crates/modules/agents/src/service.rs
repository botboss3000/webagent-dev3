//! Authenticated Agents operations. Neighbor modules retain their own authority and side effects.
use crate::{
    repository::{RecordCodec, Repository},
    IdentityUpdate, NewAgent,
};
use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};
use sqlx::SqlitePool;
use std::{future::Future, time::Duration};
use webagent_access::{Principal, Relationship, Role};

/// Account reload, authorization and membership remain Access-owned operations.
/// The agents the app makes itself: they stay.
fn built_in(agent: &str) -> bool {
    crate::built_in::is(agent)
}

pub trait Access: Sync {
    fn principal(&self) -> impl Future<Output = Result<Principal>> + Send;
    fn authority<'a>(
        &'a self,
        agent: &'a str,
        write: bool,
    ) -> impl Future<Output = Result<Value>> + Send + 'a;
    fn ensure_owner<'a>(
        &'a self,
        owner: &'a str,
        agent: &'a str,
        relationship: Relationship,
    ) -> impl Future<Output = Result<()>> + Send + 'a;
    fn status_authority<'a>(
        &'a self,
        agent: &'a str,
    ) -> impl Future<Output = Result<()>> + Send + 'a;
    /// Revoke the caller's own membership. Called under the gate.
    fn leave<'a>(&'a self, agent: &'a str) -> impl Future<Output = Result<()>> + Send + 'a;
    /// Stop the caller's work with an agent the caller left. Called without the gate, after
    /// [`Access::leave`] was saved.
    fn stop_own_runs<'a>(&'a self, agent: &'a str) -> impl Future<Output = Result<()>> + Send + 'a;
}
/// Storage owns routing, pool lifecycle, registration, receipts and codec implementation.
pub trait Storage: RecordCodec {
    fn agent_ids(&self) -> impl Future<Output = Result<Vec<String>>> + Send;
    fn agent_pool<'a>(
        &'a self,
        agent: &'a str,
    ) -> impl Future<Output = Result<SqlitePool>> + Send + 'a;
    fn creation_pool<'a>(
        &'a self,
        agent: &'a str,
    ) -> impl Future<Output = Result<SqlitePool>> + Send + 'a;
    fn registered<'a>(&'a self, agent: &'a str) -> impl Future<Output = Result<bool>> + Send + 'a;
    fn register<'a>(
        &'a self,
        agent: &'a str,
        owner: &'a str,
    ) -> impl Future<Output = Result<()>> + Send + 'a;
    fn receipt<'a>(
        &'a self,
        key: &'a str,
    ) -> impl Future<Output = Result<Option<Value>>> + Send + 'a;
    fn save_receipt<'a>(
        &'a self,
        key: &'a str,
        value: &'a Value,
    ) -> impl Future<Output = Result<()>> + Send + 'a;
}
/// Model assignment and Engine run stops stay with their production owners.
pub trait Effects: Sync {
    fn seed_model<'a>(
        &'a self,
        owner: &'a str,
        agent: &'a str,
    ) -> impl Future<Output = Result<bool>> + Send + 'a;
    fn status_event<'a>(
        &'a self,
        status: &'a Value,
    ) -> impl Future<Output = Result<()>> + Send + 'a;
    /// Stop the agent's runs and close its chats' resources, unless it is active (again).
    /// Called without the gate, which it takes only while it marks one account's runs: closing
    /// a chat can wait for the tool worker.
    fn stop_runs<'a>(&'a self, agent: &'a str) -> impl Future<Output = Result<()>> + Send + 'a;
    /// Find every chat of an archived agent and stop its work. Called without the gate: stopping
    /// a run takes it, and closing a chat's resources can wait for the tool worker.
    fn stop_chats<'a>(
        &'a self,
        agent: &'a str,
    ) -> impl Future<Output = Result<Vec<AccountChats>>> + Send + 'a;
    /// Record that the agent's deletion has begun. The record outlives a restart: from then on
    /// the agent can only be deleted, so its chats are never erased under a live agent.
    fn begin_deletion<'a>(&'a self, agent: &'a str)
        -> impl Future<Output = Result<()>> + Send + 'a;
    /// Whether [`Effects::begin_deletion`] was recorded for the agent.
    fn deletion_begun(&self, agent: &str) -> bool;
    /// Erase the chats [`Effects::stop_chats`] found and the owner's guest archive for the
    /// agent. Called without the gate: each chat waits for its account's own locks.
    fn erase_chats<'a>(
        &'a self,
        agent: &'a str,
        chats: &'a [AccountChats],
    ) -> impl Future<Output = Result<()>> + Send + 'a;
    /// Erase every catalog reference and, last, the registration of the agent. Called under
    /// the gate; dropping it part-way must leave an agent whose deletion can be retried.
    fn erase<'a>(&'a self, agent: &'a str) -> impl Future<Output = Result<()>> + Send + 'a;
    /// Remove the files of an agent whose registration is gone. Called without the gate; what a
    /// failure leaves, a start of the app removes.
    fn remove_files<'a>(&'a self, agent: &'a str) -> impl Future<Output = ()> + Send + 'a;
    /// Remove the workspaces and browser folders of erased chats in the background; a start of
    /// the app removes what is left.
    fn remove_folders(&self, chats: Vec<AccountChats>);
}

/// Refusal of any other change once an agent's deletion has begun.
pub const DELETION_BEGUN: &str =
    "The deletion of this agent has begun; delete it again to finish it";

const ERASE_TIMEOUT: &str = "Deleting the agent took too long; try again";

/// The longest one step of an agent's deletion may hold the application gate.
const ERASE_LIMIT: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 20 });

/// One account that has chats with an agent, and those chats.
pub struct AccountChats {
    pub user: String,
    pub sessions: Vec<String>,
}

pub struct Service<'a, S: Storage, A: Access, E: Effects> {
    pub storage: &'a S,
    pub access: &'a A,
    pub effects: &'a E,
    /// The existing application mutation gate, shared with all other metadata writers.
    pub gate: &'a webagent_gate::Gate,
}
impl<S: Storage, A: Access, E: Effects> Service<'_, S, A, E> {
    async fn principal(&self) -> Result<Principal> {
        let caller = self.access.principal().await?;
        if !caller.active() || !webagent_access::valid_id(&caller.user_id) {
            bail!("Agent administration unavailable");
        }
        Ok(caller)
    }
    async fn authorize(&self, agent: &str, write: bool) -> Result<Value> {
        self.principal().await?;
        if !webagent_access::valid_agent_id(agent) {
            bail!("Invalid agent identity");
        }
        // Access must apply both manage and live-use admission, as the current endpoint does.
        let rights = self.access.authority(agent, write).await?;
        if write && rights["can_manage"] != true {
            bail!("Agent administration unavailable");
        }
        Ok(rights)
    }
    pub async fn list(&self) -> Result<Value> {
        let caller = self.principal().await?;
        let mut agents = Vec::new();
        for id in self.storage.agent_ids().await? {
            let Ok(rights) = self.authorize(&id, false).await else {
                continue;
            };
            let pool = self.storage.agent_pool(&id).await?;
            let mut identity = Repository::new(&pool, &id, self.storage)?.summary().await?;
            if crate::archived(&identity) {
                continue;
            }
            identity["can_manage"] = rights["can_manage"].clone();
            agents.push(identity);
        }
        Ok(
            json!({"agents":agents,"caller_id":caller.user_id,"can_create_agent":caller.role!=Role::Guest}),
        )
    }
    pub async fn identity(&self, agent: &str) -> Result<Value> {
        let rights = self.authorize(agent, true).await?;
        let pool = self.storage.agent_pool(agent).await?;
        let mut value = Repository::new(&pool, agent, self.storage)?
            .identity()
            .await?;
        value["can_manage"] = rights["can_manage"].clone();
        Ok(value)
    }
    pub async fn update(&self, agent: &str, update: &IdentityUpdate, now: i64) -> Result<Value> {
        update.validate()?;
        let _guard = self.gate.lock().await;
        self.authorize(agent, true).await?;
        let pool = self.storage.agent_pool(agent).await?;
        Repository::new(&pool, agent, self.storage)?
            .update(update, now)
            .await?;
        self.identity(agent).await
    }
    pub async fn create(&self, request: &NewAgent, now: i64) -> Result<Value> {
        let caller = self.principal().await?;
        if caller.role == Role::Guest {
            bail!("Agent administration unavailable");
        }
        request.validate()?;
        let owner = &caller.user_id;
        let receipt = request.receipt_key(owner);
        let digest = request.request_digest()?;
        let _guard = self.gate.lock().await;
        // Recheck account state after waiting behind another mutation.
        let current = self.principal().await?;
        if current.user_id != *owner || current.role == Role::Guest {
            bail!("Agent administration unavailable");
        }
        if let Some(saved) = self.storage.receipt(&receipt).await? {
            if saved["digest"] != digest {
                bail!("Request identifier reused with different input");
            }
            return Ok(saved["result"].clone());
        }
        let id = request.id(owner)?;
        let pool = self.storage.creation_pool(&id).await?;
        let registered = self.storage.registered(&id).await?;
        crate::repository::create_record(&pool, self.storage, &id, owner, request, registered, now)
            .await?;
        // Release this handle; Storage owns whether it is cached or ephemeral.
        drop(pool);
        self.storage.register(&id, owner).await?;
        self.access
            .ensure_owner(owner, &id, Relationship::Owner)
            .await?;
        let seeded = self.effects.seed_model(owner, &id).await?;
        let result = json!({"id":id,"name":request.name.trim(),"assignment_required":!seeded});
        self.storage
            .save_receipt(&receipt, &json!({"digest":digest,"result":result}))
            .await?;
        Ok(result)
    }
    pub async fn set_status(&self, agent: &str, expected: u64, status: &str) -> Result<Value> {
        crate::validate_status(expected, status)?;
        let guard = self.gate.lock().await;
        self.authorize(agent, true).await?;
        self.access.status_authority(agent).await?;
        self.not_deleting(agent)?;
        let pool = self.storage.agent_pool(agent).await?;
        let value = Repository::new(&pool, agent, self.storage)?
            .set_status(expected, status)
            .await?;
        self.effects.status_event(&value).await?;
        drop(guard);
        self.effects.stop_runs(agent).await?;
        Ok(value)
    }
    /// Remove takes an agent off the caller's list: the owner archives it, anyone else leaves it.
    pub async fn remove(&self, agent: &str, expected: u64) -> Result<Value> {
        if built_in(agent) {
            bail!("A built-in agent cannot be removed");
        }
        let caller = self.principal().await?;
        if !webagent_access::valid_agent_id(agent) {
            bail!("Invalid agent identity");
        }
        if self.access.authority(agent, false).await?["owner_id"] == caller.user_id.as_str() {
            return self.set_archived(agent, expected, true).await;
        }
        {
            let _guard = self.gate.lock().await;
            self.access.leave(agent).await?;
        }
        self.access.stop_own_runs(agent).await?;
        Ok(json!({"agent_id":agent,"removed":true}))
    }
    /// Owners archive and unarchive their agents; the default agent stays.
    pub async fn set_archived(&self, agent: &str, expected: u64, archived: bool) -> Result<Value> {
        if built_in(agent) {
            bail!("A built-in agent cannot be archived");
        }
        if expected >= i64::MAX as u64 {
            bail!("Invalid agent status");
        }
        let guard = self.gate.lock().await;
        let rights = self.authorize(agent, true).await?;
        if rights["owner_id"] != self.principal().await?.user_id.as_str() {
            bail!("Only the agent owner can archive it");
        }
        self.not_deleting(agent)?;
        let pool = self.storage.agent_pool(agent).await?;
        let mut value = Repository::new(&pool, agent, self.storage)?
            .set_archived(expected, archived)
            .await?;
        // The archive state is committed; a failed follow-up is reported, never as a failed change.
        let event = self.effects.status_event(&value).await;
        drop(guard);
        let follow_up = async {
            if archived {
                self.effects.stop_runs(agent).await?;
            }
            event
        }
        .await;
        if let Err(error) = follow_up {
            value["follow_up_error"] = json!(error.to_string());
        }
        Ok(value)
    }
    /// Owners permanently delete an archived agent together with its sessions and data.
    pub async fn delete(&self, agent: &str, expected: u64) -> Result<Value> {
        if built_in(agent) {
            bail!("A built-in agent cannot be deleted");
        }
        self.deletable(agent, expected).await?;
        // An archived agent starts no work and gets no new chat, so what is found and stopped
        // here is complete while its revision stands (checked again under the gate).
        let chats = self.effects.stop_chats(agent).await?;
        {
            let _guard = self.gate.lock().await;
            // The whole application waits for this gate, so each step may hold it only briefly.
            tokio::time::timeout(ERASE_LIMIT, async {
                self.deletable(agent, expected).await?;
                self.effects.begin_deletion(agent).await
            })
            .await
            .map_err(|_| anyhow!(ERASE_TIMEOUT))??;
        }
        self.effects.erase_chats(agent, &chats).await?;
        {
            let _guard = self.gate.lock().await;
            tokio::time::timeout(ERASE_LIMIT, async {
                self.deletable(agent, expected).await?;
                self.effects.erase(agent).await
            })
            .await
            .map_err(|_| anyhow!(ERASE_TIMEOUT))??;
        }
        self.effects.remove_files(agent).await;
        self.effects.remove_folders(chats);
        let deleted =
            json!({"agent_id":agent,"status":"deleted","revision":expected.saturating_add(1)});
        self.effects.status_event(&deleted).await?;
        Ok(json!({"agent_id":agent,"deleted":true}))
    }
    /// The agent's deletion has not begun (called under the gate).
    fn not_deleting(&self, agent: &str) -> Result<()> {
        if self.effects.deletion_begun(agent) {
            bail!("{DELETION_BEGUN}");
        }
        Ok(())
    }
    /// The caller owns `agent`, and it is archived at revision `expected`.
    async fn deletable(&self, agent: &str, expected: u64) -> Result<()> {
        let rights = self.authorize(agent, true).await?;
        if rights["owner_id"] != self.principal().await?.user_id.as_str() {
            bail!("Only the agent owner can delete it permanently");
        }
        let pool = self.storage.agent_pool(agent).await?;
        let status = Repository::new(&pool, agent, self.storage)?
            .status()
            .await?;
        if status["revision"].as_u64() != Some(expected) {
            bail!("Agent revision changed");
        }
        if !crate::archived(&status) {
            bail!("Archive the agent before deleting it");
        }
        Ok(())
    }
}

#[cfg(test)]
mod built_in_tests {
    /// Remove, archive and delete refuse the app's own agents before any read or write.
    #[test]
    fn the_apps_own_agents_are_built_in() {
        assert!(super::built_in("shared_default"));
        assert!(super::built_in(crate::designer::AGENT));
        assert!(super::built_in("build_auditor"));
        assert!(super::built_in("broker_steward"));
        assert!(!super::built_in("agent-0123456789abcdef0123456789abcdef"));
    }
}
