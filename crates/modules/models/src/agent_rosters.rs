//! Model selection storage, split by owner (R1b).
//!
//! Layout:
//! - Each account's own model database (`user_data/<uid>/models.db`, its own data key, see
//!   [`crate::storage::UserModels`]) holds that owner's partition under [`PARTITION_KEY`]: a
//!   [`Catalog`] of their connections, entries and adopted platform entries (owner
//!   `platform_catalog`, provenance in `platform_sources`), with `agent_models` always empty
//!   and its own `revision`. Saves are optimistic on that revision, per owner.
//! - Each agent's own database holds its roster under `agent:<agent>:model_roster`, sealed with
//!   the agent's key: references only (entry ids of the agent owner's partition), never a
//!   secret. The agent database is the authority for the roster; ids its owner's partition no
//!   longer has are dropped on read, so deleting an entry unassigns it from every agent.
//! - The Model Catalog database (`db/models.db`) keeps only the platform roster, platform keys
//!   and the catalog's bridge link. Its old shared `model_selection:catalog:v1` document is
//!   deleted at startup (fresh start, no migration).
//!
//! Reads are scoped: [`Repository::agent_model_catalog`] for a run or an agent page (the agent
//! owner's partition plus that agent's roster), [`Repository::model_catalog_of`] for an
//! owner's own models (their partition plus the rosters of every agent they own). An agent's
//! roster may reference only its owner's entries; another owner's record is refused on save.
use crate::{
    model_selection::{AgentModels, Catalog},
    storage::{Repository, RuntimeStorage, UserModels},
};
use anyhow::{anyhow, bail, Result};
use sqlx::{Sqlite, Transaction};
use std::collections::BTreeSet;

/// The owner's partition, in the owner's own model database. The name is kept from the shared
/// catalog it replaces, so that database's `model_catalog` revision counter follows it.
pub const PARTITION_KEY: &str = "model_selection:catalog:v1";
/// Owner of adopted platform entries and their connections inside an account's partition.
pub const PLATFORM_OWNER: &str = "platform_catalog";

fn roster_key(agent: &str) -> String {
    format!("agent:{agent}:model_roster")
}

/// An owner's partition held under its write lock until [`Repository::commit_partition`].
pub(crate) struct LockedPartition {
    pub db: UserModels,
    pub tx: Transaction<'static, Sqlite>,
    /// The stored partition and rosters, as read under the lock.
    pub previous: Catalog,
}

impl<C: RuntimeStorage> Repository<'_, C> {
    /// The agent's owner, from the agent directory.
    pub async fn agent_owner_id(&self, agent: &str) -> Result<String> {
        if !webagent_access::valid_agent_id(agent) {
            bail!("Invalid agent identity");
        }
        sqlx::query_scalar("SELECT owner_id FROM agent_directory WHERE id=?")
            .bind(agent)
            .fetch_optional(self.app_pool)
            .await?
            .ok_or_else(|| anyhow!("Agent not found"))
    }
    /// Every agent `owner` owns.
    pub(crate) async fn owned_agents(&self, owner: &str) -> Result<BTreeSet<String>> {
        Ok(
            sqlx::query_scalar("SELECT id FROM agent_directory WHERE owner_id=? ORDER BY id")
                .bind(owner)
                .fetch_all(self.app_pool)
                .await?
                .into_iter()
                .collect(),
        )
    }
    async fn read_partition_in(
        &self,
        db: &UserModels,
        connection: &mut sqlx::SqliteConnection,
    ) -> Result<Catalog> {
        let bytes: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
            .bind(PARTITION_KEY)
            .fetch_optional(&mut *connection)
            .await?;
        let mut catalog = match bytes {
            Some(bytes) => serde_json::from_value::<Catalog>(db.unseal(&bytes)?)?,
            None => Catalog::default(),
        };
        if !catalog.agent_models.is_empty() {
            bail!("Invalid model partition storage");
        }
        catalog.owner_id = db.owner.clone();
        Ok(catalog)
    }
    /// `agent`'s stored roster, reduced to what `partition` (its owner's) still holds. A roster
    /// recorded for another owner or agent is not this agent's and reads as none.
    async fn read_roster(&self, agent: &str, partition: &Catalog) -> Result<Option<AgentModels>> {
        let pool = self.storage.agent_pool(agent).await?;
        let raw: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
            .bind(roster_key(agent))
            .fetch_optional(&pool)
            .await?;
        let Some(raw) = raw else {
            return Ok(None);
        };
        let mut roster: AgentModels =
            serde_json::from_value(self.storage.unseal_agent_for(agent, &raw)?)?;
        if roster.agent_id != agent || roster.owner_id != partition.owner_id {
            return Ok(None);
        }
        let entries = &partition.entries;
        roster.entry_ids.retain(|id| entries.contains_key(id));
        roster.efforts.retain(|id, _| entries.contains_key(id));
        let listed = roster.entry_ids.clone();
        roster
            .roles
            .retain(|_, role| role.is_none() || listed.contains(&role.entry_id));
        roster.prune_references();
        Ok(Some(roster))
    }
    async fn write_roster(&self, roster: &AgentModels) -> Result<()> {
        let agent = &roster.agent_id;
        let pool = self.storage.agent_pool(agent).await?;
        let value = serde_json::to_value(roster)?;
        sqlx::query("INSERT INTO docs(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value")
            .bind(roster_key(agent))
            .bind(self.storage.seal_agent_for(agent, &value)?)
            .execute(&pool)
            .await?;
        Ok(())
    }
    async fn with_rosters(
        &self,
        mut partition: Catalog,
        agents: impl IntoIterator<Item = String>,
    ) -> Result<Catalog> {
        for agent in agents {
            if let Some(roster) = self.read_roster(&agent, &partition).await? {
                partition.agent_models.insert(agent, roster);
            }
        }
        Ok(partition)
    }
    /// Every agent `owner` owns whose roster can be read: one stopped by the safety check keeps
    /// its roster unseen and unchanged instead of failing the owner's whole catalog.
    async fn readable_agents(&self, owner: &str) -> Result<BTreeSet<String>> {
        let mut agents = BTreeSet::new();
        for agent in self.owned_agents(owner).await? {
            if !self.storage.agent_stopped(&agent).await? {
                agents.insert(agent);
            }
        }
        Ok(agents)
    }
    /// `owner`'s own models: their partition and the rosters of every agent they own.
    pub async fn model_catalog_of(&self, owner: &str) -> Result<Catalog> {
        let db = self.user_models(owner).await?;
        let mut connection = db.pool.acquire().await?;
        let partition = self.read_partition_in(&db, &mut connection).await?;
        drop(connection);
        let agents = self.readable_agents(owner).await?;
        self.with_rosters(partition, agents).await
    }
    /// The models one agent can use: its owner's partition and this agent's roster only. Runs,
    /// turns and agent pages read this; the chatting user never selects the partition.
    pub async fn agent_model_catalog(&self, agent: &str) -> Result<Catalog> {
        let owner = self.agent_owner_id(agent).await?;
        let db = self.user_models(&owner).await?;
        let mut connection = db.pool.acquire().await?;
        let partition = self.read_partition_in(&db, &mut connection).await?;
        drop(connection);
        self.with_rosters(partition, [agent.to_owned()]).await
    }
    /// Take `owner`'s partition write lock (before reading its revision, including the first
    /// insert) and read it with the rosters of `agents` (every owned agent when `None`).
    pub(crate) async fn lock_partition(
        &self,
        owner: &str,
        agents: Option<BTreeSet<String>>,
    ) -> Result<LockedPartition> {
        let db = self.user_models(owner).await?;
        let mut tx = db.pool.begin().await?;
        sqlx::query("UPDATE docs SET value=value WHERE key=?")
            .bind(PARTITION_KEY)
            .execute(&mut *tx)
            .await?;
        let partition = self.read_partition_in(&db, &mut tx).await?;
        let agents = match agents {
            Some(agents) => agents,
            None => self.readable_agents(owner).await?,
        };
        let previous = self.with_rosters(partition, agents).await?;
        Ok(LockedPartition { db, tx, previous })
    }
    /// Validate `catalog` as `locked`'s owner's partition, write the rosters that changed to
    /// their agents' databases (still under the partition lock), then the partition, and commit.
    /// Refuses any record of another owner, a roster of an agent the owner does not own and a
    /// new grant to such an agent.
    pub(crate) async fn commit_partition(
        &self,
        mut locked: LockedPartition,
        catalog: &Catalog,
    ) -> Result<()> {
        let owner = locked.db.owner.clone();
        catalog.validate()?;
        let owned = self.owned_agents(&owner).await?;
        check_owner(&owner, catalog, &locked.previous, &owned)?;
        for (agent, roster) in &catalog.agent_models {
            if locked.previous.agent_models.get(agent) != Some(roster) {
                self.write_roster(roster).await?;
            }
        }
        let mut stored = catalog.clone();
        stored.agent_models.clear();
        sqlx::query("INSERT INTO docs(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value")
            .bind(PARTITION_KEY)
            .bind(locked.db.seal(&serde_json::to_value(&stored)?)?)
            .execute(&mut *locked.tx)
            .await?;
        locked.tx.commit().await?;
        Ok(())
    }
    /// Startup upkeep: the shared catalog document of earlier releases is dropped from the
    /// Model Catalog database (fresh start, user decision 2026-12-04; owners re-add models).
    pub async fn ensure_agent_roster_storage(&self) -> Result<()> {
        sqlx::query(
            "DELETE FROM docs WHERE key=? OR key GLOB 'model_selection:compaction_from_system:*'",
        )
        .bind(PARTITION_KEY)
        .execute(self.models_pool())
        .await?;
        Ok(())
    }
}

/// Every record of `catalog` must be `owner`'s or an adopted platform entry, every roster an
/// agent `owner` owns, and every grant added since `previous` such an agent.
fn check_owner(
    owner: &str,
    catalog: &Catalog,
    previous: &Catalog,
    owned: &BTreeSet<String>,
) -> Result<()> {
    let platform = |id: &str, record_owner: &str| {
        record_owner == PLATFORM_OWNER && catalog.platform_sources.contains_key(id)
    };
    for (id, connection) in &catalog.connections {
        if connection.owner_id != owner && !platform(id, &connection.owner_id) {
            bail!("Model connection of another owner");
        }
        let before = previous.connections.get(id).map(|c| &c.allowed_agents);
        if connection
            .allowed_agents
            .iter()
            .any(|agent| !owned.contains(agent) && before.is_none_or(|b| !b.contains(agent)))
        {
            bail!("Model grant to an agent of another owner");
        }
    }
    for (id, entry) in &catalog.entries {
        if entry.owner_id != owner && !platform(id, &entry.owner_id) {
            bail!("Model entry of another owner");
        }
        let before = previous.entries.get(id).map(|e| &e.allowed_agents);
        if entry
            .allowed_agents
            .iter()
            .any(|agent| !owned.contains(agent) && before.is_none_or(|b| !b.contains(agent)))
        {
            bail!("Model grant to an agent of another owner");
        }
    }
    for (agent, roster) in &catalog.agent_models {
        if roster.owner_id != owner || !owned.contains(agent) {
            bail!("Agent roster of another owner");
        }
    }
    Ok(())
}
