//! Agent planes: opening an agent's own database and scoping the handle to it, plus the
//! agent directory and Access repository reads that need nothing beyond the storage core.
use crate::StorageStore;
use anyhow::{anyhow, bail, Context, Result};
use sqlx::{Row, SqlitePool};
use std::path::Path;
use webagent_host_core::StoreCore;
use webagent_storage::agent_stop;

/// Open agent `agent_id`'s database under `root`, creating its tables and avatar column. Refused
/// while the agent is stopped (`webagent_storage::agent_stop`).
pub async fn open_agent_pool(root: &Path, agent_id: &str) -> Result<SqlitePool> {
    if !webagent_access::valid_agent_id(agent_id) {
        bail!("Invalid agent identity");
    }
    let path = agent_path(root, agent_id);
    set_up_agent_pool(webagent_storage::pool::open_pool(&path, false, false).await?).await
}

/// Time and size of an agent's database file, and of its write-ahead file unless empty.
pub type AgentFileMark = (
    (std::time::SystemTime, u64),
    Option<(std::time::SystemTime, u64)>,
);

fn agent_path(root: &Path, agent_id: &str) -> std::path::PathBuf {
    root.join("agent_data")
        .join(agent_id)
        .join(format!("{agent_id}.db"))
}

async fn set_up_agent_pool(pool: SqlitePool) -> Result<SqlitePool> {
    sqlx::raw_sql("CREATE TABLE IF NOT EXISTS agent_memberships(user_id TEXT NOT NULL,agent_id TEXT NOT NULL,value BLOB NOT NULL,PRIMARY KEY(user_id,agent_id));
        CREATE TABLE IF NOT EXISTS agents(
        id TEXT PRIMARY KEY, name TEXT NOT NULL, description TEXT NOT NULL,
        provider TEXT NOT NULL, model TEXT NOT NULL, status TEXT NOT NULL,
        metadata BLOB NOT NULL, revision INTEGER NOT NULL,
        created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL,
        avatar_color TEXT NOT NULL DEFAULT '',
        avatar_image TEXT NOT NULL DEFAULT '');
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
    for schema in [
        crate::prompt_versions::SCHEMA,
        crate::review_outcomes::SCHEMA,
        crate::review_usage::SCHEMA,
    ] {
        sqlx::raw_sql(schema).execute(&pool).await?;
    }
    webagent_storage::revisions::install_agent(&pool).await?;
    webagent_agents::avatar::install(&pool).await?;
    add_accounts_column(&pool).await?;
    Ok(pool)
}

/// Whose accounts an agent uses, by default the app's own (`webagent_accounts::groups`).
pub(crate) async fn add_accounts_column(pool: &SqlitePool) -> Result<()> {
    let there: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('agents') WHERE name='accounts_id')",
    )
    .fetch_one(pool)
    .await?;
    if there {
        return Ok(());
    }
    webagent_storage::pool::add_column(
        pool,
        "agents",
        "accounts_id",
        "TEXT NOT NULL DEFAULT 'app_accounts'",
    )
    .await
}

impl StorageStore {
    /// Select a registered agent database without changing the canonical conversation user
    /// authority. The root `Store::for_agent` wraps this handle.
    pub async fn for_agent(&self, agent_id: &str) -> Result<Self> {
        if !webagent_access::valid_agent_id(agent_id) {
            return Err(anyhow!("Invalid agent identity"));
        }
        // Before the shortcut below, so a handle made before the stop is refused as well.
        if agent_stop::closed(&self.root, agent_id) {
            self.forget_agent(agent_id).await?;
            return Err(agent_stop::Stopped.into());
        }
        let returned = if agent_id == "shared_default" {
            None
        } else {
            agent_stop::returned(&self.root, agent_id)?
        };
        if self.returned_since(agent_id, &returned)? {
            let mut states = self.agent_states.write().await;
            // Another call may have reopened it since.
            if self.returned_since(agent_id, &returned)? {
                self.forget_open_agent(&mut states, agent_id).await?;
            }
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
            && !self.agent_pool.is_closed()
            && self.agent_states.read().await.contains_key(agent_id)
        {
            return Ok(self.clone());
        }
        if agent_id != "shared_default" {
            // The stop mark's row in the same statement: a mark that cannot be read refuses.
            let stopped: Option<bool> = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM agent_stops WHERE agent_id=d.id)
                FROM agent_directory d WHERE d.id=?",
            )
            .bind(agent_id)
            .fetch_optional(&self.app_pool)
            .await?;
            match stopped {
                None => return Err(anyhow!("Agent not found")),
                Some(true) => {
                    // Puts a lost mark file back, which also stops pools other processes hold.
                    agent_stop::find(&self.app_pool, &self.root, agent_id).await?;
                    self.forget_agent(agent_id).await?;
                    return Err(agent_stop::Stopped.into());
                }
                Some(false) => {}
            }
        }
        let open = |pool: &&SqlitePool| !pool.is_closed();
        let existing = self
            .agent_states
            .read()
            .await
            .get(agent_id)
            .filter(open)
            .cloned();
        let pool = match existing {
            Some(pool) => pool,
            None => {
                let mut states = self.agent_states.write().await;
                if let Some(pool) = states.get(agent_id).filter(open) {
                    pool.clone()
                } else {
                    let pool = open_agent_pool(&self.root, agent_id).await?;
                    // Read before the pool opened: a return meanwhile makes the next call reopen.
                    self.returns()?.insert(agent_id.to_owned(), returned);
                    states.insert(agent_id.to_owned(), pool.clone());
                    pool
                }
            }
        };
        let mut view = self.agent_view(agent_id, pool);
        view.initialize_agent_encryption().await?;
        Ok(view)
    }

    fn agent_view(&self, agent_id: &str, pool: SqlitePool) -> Self {
        StorageStore {
            core: StoreCore {
                app_pool: self.app_pool.clone(),
                accounts_pool: self.accounts_pool.clone(),
                accounts_place: self.accounts_place.clone(),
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
                agent_returns: self.agent_returns.clone(),
                context_cache: self.context_cache.clone(),
                context_gate: self.context_gate.clone(),
                plane_use: self.plane_use.clone(),
            },
        }
    }

    fn returns(
        &self,
    ) -> Result<std::sync::MutexGuard<'_, std::collections::HashMap<String, Option<String>>>> {
        self.agent_returns
            .lock()
            .map_err(|_| anyhow!("Agent return registry unavailable"))
    }

    /// Whether `agent_id` was stopped and returned since this process opened its database.
    fn returned_since(&self, agent_id: &str, now: &Option<String>) -> Result<bool> {
        // No entry means opened before any return was seen, the same as None.
        let returns = self.returns()?;
        Ok(returns.get(agent_id).and_then(Option::as_ref) != now.as_ref())
    }

    /// The open pool of `agent_id`, without a query: None when there is none that may be used,
    /// and [`Self::for_agent`] then opens or refuses it.
    pub async fn ready_agent_pool(&self, agent_id: &str) -> Result<Option<SqlitePool>> {
        if agent_id != "shared_default"
            && (agent_stop::closed(&self.root, agent_id)
                || self.returned_since(agent_id, &agent_stop::returned(&self.root, agent_id)?)?)
        {
            return Ok(None);
        }
        let states = self.agent_states.read().await;
        Ok(states
            .get(agent_id)
            .filter(|pool| !pool.is_closed())
            .cloned())
    }

    /// Close this process's pool of a stopped agent and drop its key, so that nothing opened
    /// before the stop is used after the agent returns (its file may have been replaced).
    async fn forget_agent(&self, agent_id: &str) -> Result<()> {
        let mut states = self.agent_states.write().await;
        self.forget_open_agent(&mut states, agent_id).await
    }

    /// The caller holds `states` to the end, so nobody reopens the agent between the removals.
    async fn forget_open_agent(
        &self,
        states: &mut std::collections::HashMap<String, SqlitePool>,
        agent_id: &str,
    ) -> Result<()> {
        self.agent_keys
            .write()
            .map_err(|_| anyhow!("Agent key registry unavailable"))?
            .remove(agent_id);
        self.returns()?.remove(agent_id);
        if let Some(pool) = states.remove(agent_id) {
            // `close` shuts the pool for every holder when it is called; waiting for the last
            // statement to end happens beside it.
            let waiting = pool.clone();
            let mut closing = Box::pin(async move { waiting.close().await });
            if poll_once(closing.as_mut()).await.is_none() {
                tokio::spawn(closing);
            }
        }
        Ok(())
    }

    /// Stop `agent_id` everywhere, for `reason` (shown to its owner and administrators; never
    /// content of the database).
    pub async fn stop_agent(&self, agent_id: &str, reason: &str) -> Result<agent_stop::Stop> {
        if !webagent_access::valid_agent_id(agent_id) {
            bail!("Invalid agent identity");
        }
        let stop = agent_stop::stop(&self.app_pool, &self.root, agent_id, reason).await?;
        self.forget_agent(agent_id).await?;
        Ok(stop)
    }

    /// What tells whether the agent's database changed since an earlier look, without opening it:
    /// the file's time and size, and those of its write-ahead file when that holds anything.
    /// `None` when the file cannot be looked at, so the caller reads the database.
    #[must_use]
    pub fn agent_file_mark(&self, agent_id: &str) -> Option<AgentFileMark> {
        if !webagent_access::valid_agent_id(agent_id) && agent_id != "shared_default" {
            return None;
        }
        let path = agent_path(&self.root, agent_id);
        let of = |path: &Path| {
            let found = std::fs::metadata(path).ok()?;
            Some((found.modified().ok()?, found.len()))
        };
        let mut side = path.clone().into_os_string();
        side.push("-wal");
        Some((
            of(&path)?,
            of(Path::new(&side)).filter(|(_, size)| *size > 0),
        ))
    }

    /// Why and since when `agent_id` is stopped, or None. Reads nothing of the agent's own.
    pub async fn agent_stop(&self, agent_id: &str) -> Result<Option<agent_stop::Stop>> {
        if agent_id == "shared_default" {
            return Ok(None);
        }
        if !webagent_access::valid_agent_id(agent_id) {
            bail!("Invalid agent identity");
        }
        agent_stop::find(&self.app_pool, &self.root, agent_id).await
    }

    /// A view of a stopped agent's existing database for the full safety check alone, which
    /// must close its pool. It is never registered, and its key is read from the file.
    pub async fn stopped_agent_for_check(&self, agent_id: &str) -> Result<Self> {
        if agent_id == "shared_default" || !webagent_access::valid_agent_id(agent_id) {
            bail!("Invalid agent identity");
        }
        self.forget_agent(agent_id).await?;
        let path = agent_path(&self.root, agent_id);
        let pool = webagent_storage::pool::open_stopped_agent_for_check(&path).await?;
        let mut view = self.agent_view(agent_id, set_up_agent_pool(pool).await?);
        // Its own registry: a key read here must not reach other handles before the check passed.
        view.core.agent_keys = Default::default();
        view.initialize_agent_encryption().await?;
        Ok(view)
    }

    /// A view of an agent's database for one look that changes nothing. The caller closes its
    /// pool and believes what it read only when [`Self::agent_resting`] is the same before and
    /// after. Never registered.
    pub async fn agent_to_look_at(&self, agent_id: &str) -> Result<Self> {
        if agent_id == "shared_default" || !webagent_access::valid_agent_id(agent_id) {
            bail!("Invalid agent identity");
        }
        let path = agent_path(&self.root, agent_id);
        // Not through a link, as in the full check of a stopped agent.
        let folder = path
            .parent()
            .ok_or_else(|| anyhow!("Database path has no parent"))?;
        let file = std::fs::symlink_metadata(&path)?;
        if !std::fs::symlink_metadata(folder)?.is_dir() || !file.is_file() {
            bail!("Agent database is not a file in its own folder");
        }
        // SQLite takes an empty file for a new database.
        if file.len() == 0 {
            bail!("The agent's database is missing or cannot be read");
        }
        let pool = webagent_storage::pool::open_to_look(&path).await?;
        let cipher = webagent_storage::codec::read_agent_key(&pool, &self.codec, agent_id).await;
        let mut view = self.agent_view(agent_id, pool);
        match cipher {
            Ok(cipher) => view.core.agent_cipher = Some(cipher),
            Err(error) => {
                view.agent_pool.close().await;
                return Err(error);
            }
        }
        Ok(view)
    }

    /// The state of the agent's database file, or None while it is in use.
    pub fn agent_resting(
        &self,
        agent_id: &str,
    ) -> std::io::Result<Option<webagent_storage::pool::Resting>> {
        webagent_storage::pool::resting(&agent_path(&self.root, agent_id))
    }

    /// The registered agents that are not stopped, for work that goes through all of them.
    pub async fn open_agent_ids(&self) -> Result<Vec<String>> {
        let mut open = Vec::new();
        for id in self.agent_ids().await? {
            if self
                .agent_stop(&id)
                .await
                .with_context(|| format!("The stop mark of agent {id} could not be read"))?
                .is_none()
            {
                open.push(id);
            }
        }
        Ok(open)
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
            &self.accounts_pool,
            &self.agent_pool,
            &self.agent_id,
            &self.user_id,
            &self.core,
        )
        .with_groups(webagent_accounts_host::groups::open_for_access)
    }

    /// The group of accounts `agent` uses, from its own record now. `None` only when the
    /// directory was read and has no such agent; anything that could not be read is an error.
    pub async fn accounts_id_of_agent(
        &self,
        agent: &str,
    ) -> Result<Option<webagent_accounts_host::groups::AccountsId>> {
        let known: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM agent_directory WHERE id=?)")
                .bind(agent)
                .fetch_one(&self.app_pool)
                .await?;
        if !known {
            return Ok(None);
        }
        let scoped = self.for_agent(agent).await?;
        let accounts: String = sqlx::query_scalar("SELECT accounts_id FROM agents WHERE id=?")
            .bind(agent)
            .fetch_one(&scoped.agent_pool)
            .await?;
        webagent_accounts_host::groups::AccountsId::parse(&accounts).map(Some)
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
        // Written with the removal from the directory, so the start can tell a deleted agent from
        // a lost one. An agent that is registered again can be lost again.
        sqlx::raw_sql(
            "CREATE TABLE IF NOT EXISTS agent_deletions(agent_id TEXT PRIMARY KEY);
            CREATE TRIGGER IF NOT EXISTS agent_deletions_returned AFTER INSERT ON agent_directory
            BEGIN DELETE FROM agent_deletions WHERE agent_id=NEW.id; END;",
        )
        .execute(&self.app_pool)
        .await?;
        agent_stop::install(&self.app_pool).await?;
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

/// Run `future` up to its first wait.
async fn poll_once<F: std::future::Future + Unpin>(mut future: F) -> Option<F::Output> {
    std::future::poll_fn(|context| {
        std::task::Poll::Ready(match std::pin::Pin::new(&mut future).poll(context) {
            std::task::Poll::Ready(output) => Some(output),
            std::task::Poll::Pending => None,
        })
    })
    .await
}
