//! Agent planes: opening an agent's own database and scoping the handle to it, plus the
//! agent directory and Access repository reads that need nothing beyond the storage core.
use crate::StorageStore;
use anyhow::{anyhow, bail, Result};
use sqlx::{Row, SqlitePool};
use std::path::Path;
use webagent_host_core::StoreCore;

/// Open agent `agent_id`'s database under `root`, creating its tables and avatar column.
pub async fn open_agent_pool(root: &Path, agent_id: &str) -> Result<SqlitePool> {
    if !webagent_access::valid_agent_id(agent_id) {
        bail!("Invalid agent identity");
    }
    let path = root
        .join("agent_data")
        .join(agent_id)
        .join(format!("{agent_id}.db"));
    let pool = webagent_storage::pool::open_pool(&path, false, false).await?;
    sqlx::raw_sql("CREATE TABLE IF NOT EXISTS agent_memberships(user_id TEXT NOT NULL,agent_id TEXT NOT NULL,value BLOB NOT NULL,PRIMARY KEY(user_id,agent_id));
        CREATE TABLE IF NOT EXISTS agents(
        id TEXT PRIMARY KEY, name TEXT NOT NULL, description TEXT NOT NULL,
        provider TEXT NOT NULL, model TEXT NOT NULL, status TEXT NOT NULL,
        metadata BLOB NOT NULL, revision INTEGER NOT NULL,
        created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL,
        avatar_color TEXT NOT NULL DEFAULT '');
        CREATE TABLE IF NOT EXISTS agent_connections(
        id TEXT PRIMARY KEY, agent_id TEXT NOT NULL REFERENCES agents(id),
        connection_type TEXT NOT NULL, section TEXT NOT NULL,
        enabled INTEGER NOT NULL CHECK(enabled IN (0,1)), config BLOB NOT NULL,
        revision INTEGER NOT NULL, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL);
        CREATE INDEX IF NOT EXISTS agent_connections_agent ON agent_connections(agent_id,section);
        CREATE TABLE IF NOT EXISTS agent_prompts(
        id TEXT PRIMARY KEY, agent_id TEXT NOT NULL REFERENCES agents(id),
        slot_name TEXT NOT NULL, order_index INTEGER NOT NULL,
        lock INTEGER NOT NULL CHECK(lock IN (0,1)),
        merge_mode TEXT NOT NULL CHECK(merge_mode IN ('replace','append')),
        content BLOB NOT NULL, revision INTEGER NOT NULL, updated_at INTEGER NOT NULL,
        UNIQUE(agent_id,slot_name));
        CREATE INDEX IF NOT EXISTS agent_prompts_order ON agent_prompts(agent_id,order_index,slot_name);
        -- Former recycling-bin statuses become archive statuses on first open.
        UPDATE agents SET status=replace(status,'deleted','archived') WHERE status IN ('deleted','deleted_disabled');")
        .execute(&pool).await?;
    sqlx::raw_sql(crate::prompt_versions::SCHEMA)
        .execute(&pool)
        .await?;
    webagent_storage::revisions::install_agent(&pool).await?;
    webagent_agents::avatar::install(&pool).await?;
    Ok(pool)
}

impl StorageStore {
    /// Select a registered agent database without changing the canonical conversation user
    /// authority. The root `Store::for_agent` wraps this handle.
    pub async fn for_agent(&self, agent_id: &str) -> Result<Self> {
        if !webagent_access::valid_agent_id(agent_id) {
            return Err(anyhow!("Invalid agent identity"));
        }
        // RUN-STEP-RECORDS T1: a handle already scoped to `agent_id` passed this registry check
        // (or is the shared default) when it was made, and holds that agent's pool and key.
        // Reuse it while the pool is still registered: deleting an agent removes its pool from
        // `agent_states`, so a deleted agent falls through to the full check below. Any other
        // id always queries `agent_directory`. Not an access decision: every decision still
        // reads the registry itself (`live_access`), and the run step's own `for_agent` starts
        // from the account's default-scoped handle, so it still queries the registry.
        if self.agent_id == agent_id
            && self.agent_cipher.is_some()
            && self.agent_states.read().await.contains_key(agent_id)
        {
            return Ok(self.clone());
        }
        if agent_id != "shared_default" {
            let found: Option<String> =
                sqlx::query_scalar("SELECT id FROM agent_directory WHERE id=?")
                    .bind(agent_id)
                    .fetch_optional(&self.app_pool)
                    .await?;
            if found.is_none() {
                return Err(anyhow!("Agent not found"));
            }
        }
        let existing = self.agent_states.read().await.get(agent_id).cloned();
        let pool = match existing {
            Some(pool) => pool,
            None => {
                let mut states = self.agent_states.write().await;
                if let Some(pool) = states.get(agent_id) {
                    pool.clone()
                } else {
                    let pool = open_agent_pool(&self.root, agent_id).await?;
                    states.insert(agent_id.to_owned(), pool.clone());
                    pool
                }
            }
        };
        let mut view = StorageStore {
            core: StoreCore {
                app_pool: self.app_pool.clone(),
                models_pool: self.models_pool.clone(),
                models_cipher: self.models_cipher.clone(),
                user_models: self.user_models.clone(),
                pool: self.pool.clone(),
                agent_pool: pool,
                review_pool: self.review_pool.clone(),
                root: self.root.clone(),
                user_id: self.user_id.clone(),
                agent_id: agent_id.to_owned(),
                user_states: self.user_states.clone(),
                agent_states: self.agent_states.clone(),
                codec: self.codec.clone(),
                agent_cipher: None,
                agent_keys: self.agent_keys.clone(),
                context_cache: self.context_cache.clone(),
                context_gate: self.context_gate.clone(),
                plane_use: self.plane_use.clone(),
            },
        };
        view.initialize_agent_encryption().await?;
        Ok(view)
    }

    pub async fn agent_ids(&self) -> Result<Vec<String>> {
        let rows = sqlx::query("SELECT id FROM agent_directory ORDER BY id")
            .fetch_all(&self.app_pool)
            .await?;
        Ok(rows.into_iter().map(|row| row.get("id")).collect())
    }

    /// `user_id`'s live access to `agent_id`, read from the agent's own records. The one reader
    /// behind `AccessPolicyStore::live_access` and the requester slots.
    pub async fn resolve_live_access(
        &self,
        user_id: &str,
        agent_id: &str,
    ) -> Result<webagent_access::authority::LiveAccess> {
        webagent_access::authority::validate_live_access(user_id, agent_id)?;
        let view = self.for_agent(agent_id).await?;
        view.access_repository()
            .live_access(user_id, agent_id)
            .await
    }

    /// The Access repository over this handle's pools and codec.
    pub fn access_repository(&self) -> webagent_access::storage::Repository<'_, StoreCore> {
        webagent_access::storage::Repository::new(
            &self.root,
            &self.app_pool,
            &self.agent_pool,
            &self.agent_id,
            &self.user_id,
            &self.core,
        )
    }
}

impl StorageStore {
    /// Create the agent directory table and record the default agent as the administrator's.
    pub async fn ensure_default_agent_directory(&self) -> anyhow::Result<()> {
        sqlx::query(
            "CREATE TABLE IF NOT EXISTS agent_directory(
            id TEXT PRIMARY KEY, owner_id TEXT NOT NULL)",
        )
        .execute(&self.app_pool)
        .await?;
        let owner: Option<String> =
            sqlx::query_scalar("SELECT owner_id FROM agent_directory WHERE id='shared_default'")
                .fetch_optional(&self.app_pool)
                .await?;
        if owner.as_deref().is_some_and(|owner| owner != "admin") {
            bail!("Default agent directory conflicts");
        }
        sqlx::query(
            "INSERT OR IGNORE INTO agent_directory(id,owner_id) VALUES('shared_default','admin')",
        )
        .execute(&self.app_pool)
        .await?;
        Ok(())
    }
}
