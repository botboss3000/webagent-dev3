//! A `StoreCore` over three fresh SQLite files for host crates' storage tests.
use crate::StoreCore;
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use webagent_storage::cache::ContextCache;
use webagent_storage::codec::{AgentKeys, Codec};

/// Open a handle for `user` and agent `shared_default` under `root`, with a fixed
/// fixture key, an `agents` table so agent keys can be initialized and the
/// notification tables. Opening the same `root` again reopens the same files.
pub async fn store_core(root: &Path, user: &str) -> StoreCore {
    // Event/run tables per plane as root `Store::open` creates them.
    let open = |name: &str, events: bool, runs: bool| {
        let path = root.join(name);
        async move {
            webagent_storage::pool::open_pool(&path, events, runs)
                .await
                .expect("fixture pool")
        }
    };
    let agent_pool = open("agent.db", false, false).await;
    sqlx::raw_sql(
        "CREATE TABLE IF NOT EXISTS agents(id TEXT PRIMARY KEY, metadata BLOB, revision INTEGER NOT NULL)",
    )
    .execute(&agent_pool)
    .await
    .expect("fixture agents table");
    let app_pool = open("app.db", true, false).await;
    let pool = open("user.db", true, true).await;
    webagent_notifications::schema(&app_pool, webagent_notifications::Plane::Application)
        .await
        .expect("fixture outbox tables");
    webagent_notifications::schema(&pool, webagent_notifications::Plane::User)
        .await
        .expect("fixture staging tables");
    webagent_accounts::account_database::app_schema(&app_pool)
        .await
        .expect("fixture account index");
    let codec = Codec::new(&[7; 32]).expect("fixture key");
    let (models_pool, models_cipher) =
        webagent_storage::pool::open_models_pool(&root.join("models.db"), &codec)
            .await
            .expect("fixture models database");
    StoreCore {
        app_pool,
        accounts_pool: open("accounts.db", true, false).await,
        accounts_place: crate::AccountsPlace::default(),
        models_pool,
        models_cipher,
        user_models: Arc::default(),
        pool,
        agent_pool,
        review_pool: open("review.db", false, false).await,
        root: root.to_owned(),
        user_id: user.to_owned(),
        agent_id: "shared_default".to_owned(),
        user_states: Arc::default(),
        agent_states: Arc::new(tokio::sync::RwLock::new(HashMap::new())),
        codec,
        agent_cipher: None,
        agent_keys: AgentKeys::default(),
        agent_returns: Arc::default(),
        context_cache: Arc::new(Mutex::new(ContextCache::new(16))),
        context_gate: Arc::default(),
        plane_use: None,
    }
}

/// Tests make and look at sign-in records directly; the general record functions refuse them.
impl StoreCore {
    /// Saves the accounts' record `key` as Accounts stores it.
    pub async fn put_account_doc(
        &self,
        key: &str,
        value: &serde_json::Value,
    ) -> anyhow::Result<()> {
        assert!(webagent_storage::routing::is_account_key(key), "{key}");
        let sealed = self.seal_account(value)?;
        let mut connection = self.accounts_pool.acquire().await?;
        webagent_storage::docs::upsert(&mut connection, key, &sealed).await
    }

    /// The accounts' record `key`, `None` when there is none.
    pub async fn account_doc(&self, key: &str) -> anyhow::Result<Option<serde_json::Value>> {
        assert!(webagent_storage::routing::is_account_key(key), "{key}");
        let mut connection = self.accounts_pool.acquire().await?;
        let sealed = webagent_storage::docs::read(&mut connection, key).await?;
        sealed
            .map(|sealed| self.unseal_account(&sealed))
            .transpose()
    }

    /// Removes the accounts' record `key`.
    pub async fn delete_account_doc(&self, key: &str) -> anyhow::Result<()> {
        assert!(webagent_storage::routing::is_account_key(key), "{key}");
        let mut connection = self.accounts_pool.acquire().await?;
        webagent_storage::docs::remove(&mut connection, key).await
    }
}
