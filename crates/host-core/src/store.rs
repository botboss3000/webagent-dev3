//! Resources of one storage handle and the primitives that touch only them.
//!
//! The root `Store` owns opening, migrations and every record API that crosses
//! modules; it wraps this type, so these fields stay reachable as `store.pool` etc.
use anyhow::{anyhow, Result};
use serde_json::Value;
use sqlx::SqlitePool;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tokio::sync::RwLock;
use webagent_storage::accounts_cipher::AccountsCipher;
use webagent_storage::cache::ContextCache;
use webagent_storage::codec::{AgentCipher, AgentKeys, Codec, ModelCipher};
use webagent_storage::pool::UserPlane;
use webagent_storage::routing::Planes;

/// How this process uses the accounts (`webagent_accounts_host::place`).
#[derive(Clone, Default)]
pub struct AccountsPlace {
    /// The key of the accounts' own file; `None` while they are in app.db, under the
    /// installation key.
    pub cipher: Option<AccountsCipher>,
    /// Tells other programs that the accounts are in use, as long as any handle lives.
    pub in_use: Option<Arc<std::fs::File>>,
    /// The clients' groups open in this process.
    pub groups: Arc<crate::account_groups::OpenGroups>,
}

/// One storage view: the three authority pools bound to a user and an agent, the
/// codec and agent keys, and the shared disposable caches. Cloning shares everything.
///
/// Fields are public because the root `Store` reads them directly; module host
/// crates should prefer the methods.
#[derive(Clone)]
pub struct StoreCore {
    pub app_pool: SqlitePool,
    /// The account records (`webagent_accounts::Repository`). The same pool as `app_pool` until
    /// the accounts have a file of their own; never use it for anything else.
    pub accounts_pool: SqlitePool,
    pub accounts_place: AccountsPlace,
    pub pool: SqlitePool,
    pub agent_pool: SqlitePool,
    /// The Model Catalog's own database (`db/models.db`) and its data key.
    pub models_pool: SqlitePool,
    pub models_cipher: ModelCipher,
    /// Each account's own model database (`user_data/<uid>/models.db`) and its own data key,
    /// opened on first use and kept, like agent pools.
    pub user_models: Arc<RwLock<HashMap<String, (SqlitePool, ModelCipher)>>>,
    /// Shared administrator review log (`diagnostics/agent-review.db`). Evidence only.
    pub review_pool: SqlitePool,
    pub root: PathBuf,
    pub user_id: String,
    pub agent_id: String,
    pub user_states: Arc<RwLock<HashMap<String, UserPlane>>>,
    pub agent_states: Arc<RwLock<HashMap<String, SqlitePool>>>,
    pub codec: Codec,
    // Store views share immutable expanded keys instead of copying large key schedules into futures.
    pub agent_cipher: Option<AgentCipher>,
    pub agent_keys: AgentKeys,
    /// The return after a stop (`webagent_storage::agent_stop::returned`) each open agent's pool
    /// and key belong to; both go when it changes.
    pub agent_returns: Arc<Mutex<HashMap<String, Option<String>>>>,
    pub context_cache: Arc<Mutex<ContextCache>>,
    pub context_gate: Arc<RwLock<()>>,
    /// API-SLOT-WAIT: the account plane's use, shared by its handles (`None` for the
    /// administrator and fixtures). Declared last, so it drops after `context_gate` and the
    /// plane already reads as idle when a waiting request is woken to evict it.
    pub plane_use: Option<Arc<webagent_storage::pool::PlaneUse>>,
}

// Small accessors are `#[inline]` so release builds keep inlining them across
// the crate boundary without LTO, as they did inside the root crate.
impl StoreCore {
    /// Expose the agent identity already bound to this storage handle.
    #[inline]
    pub fn current_agent_id(&self) -> &str {
        &self.agent_id
    }

    /// Expose the canonical account identity already bound to this storage handle.
    #[inline]
    pub fn current_user_id(&self) -> &str {
        &self.user_id
    }

    // Only user-plane writers may call this. seal() remains encrypted for
    // application/agent secrets and authenticated search continuation cursors.
    #[inline]
    pub fn encode_user_record(&self, value: &Value) -> Result<Vec<u8>> {
        self.codec
            .encode_user_record(&self.root, &self.user_id, value)
    }

    /// `encode_user_record` at compression `level` (idle repacking).
    pub fn encode_user_record_at(&self, value: &Value, level: Option<i32>) -> Result<Vec<u8>> {
        self.codec
            .encode_user_record_at(&self.root, &self.user_id, value, level)
    }

    /// Whether this account stores authenticated plaintext (administrator troubleshooting).
    pub fn plaintext_records(&self) -> Result<bool> {
        Ok(self.user_id == "admin"
            && !webagent_storage::settings::admin_encryption_enabled(
                &webagent_storage::settings::read_settings(&self.root)?,
            )?)
    }

    /// Apply optional administrator plaintext policy only to user-plane records; other authorities always seal.
    pub fn encode_for_pool(&self, pool: &SqlitePool, value: &Value) -> Result<Vec<u8>> {
        if std::ptr::eq(pool, &self.agent_pool) {
            self.seal_agent(value)
        } else if std::ptr::eq(pool, &self.pool) {
            self.encode_user_record(value)
        } else if std::ptr::eq(pool, &self.models_pool) {
            self.models_cipher.seal(value)
        } else {
            self.seal(value)
        }
    }

    /// Encode a JSON value with a fresh AES-GCM nonce and authenticated ciphertext.
    #[inline]
    pub fn seal(&self, value: &Value) -> Result<Vec<u8>> {
        self.codec.seal(value)
    }

    /// Authenticate and decode agent, encrypted or explicitly versioned administrator plaintext records.
    pub fn unseal(&self, data: &[u8]) -> Result<Value> {
        if webagent_storage::codec::is_agent_envelope(data) {
            return self.unseal_agent(data);
        }
        if webagent_storage::codec::is_model_envelope(data) {
            return self.models_cipher.unseal(data);
        }
        self.codec.unseal_for(&self.root, &self.user_id, data)
    }

    /// `user`'s own model database and its key (scope `user:<uid>`), opened once and cached.
    pub async fn user_models_db(&self, user: &str) -> Result<(SqlitePool, ModelCipher)> {
        if !webagent_access::valid_id(user) {
            return Err(anyhow!("Invalid account identity"));
        }
        if let Some(found) = self.user_models.read().await.get(user).cloned() {
            return Ok(found);
        }
        let mut open = self.user_models.write().await;
        if let Some(found) = open.get(user).cloned() {
            return Ok(found);
        }
        let path = self.root.join("user_data").join(user).join("models.db");
        let found = webagent_storage::pool::open_user_models_pool(&path, &self.codec, user).await?;
        open.insert(user.to_owned(), found.clone());
        Ok(found)
    }

    /// Reset the shared disposable context cache, applying the limit to existing and future
    /// user handles alike. Database pools and active request copies are not covered.
    pub fn configure_cache(&self, contexts: usize) {
        // Replaced wholesale, so a poisoned lock is simply rebuilt. KEPT-COPIES: the kept-copy
        // limits set at `Store::open` from the storage settings carry over.
        let mut cache = self
            .context_cache
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let (budget, record_limit) = cache.counted_records.limits();
        *cache = ContextCache::new(contexts);
        cache.counted_records =
            webagent_storage::cache::CountedRecords::with_limits(budget, record_limit);
        drop(cache);
        self.context_cache.clear_poison();
    }

    /// KEPT-COPIES: the (budget, per-record limit) of this Store family's kept-copy cache.
    pub fn kept_copy_limits(&self) -> (usize, usize) {
        self.context_cache
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .counted_records
            .limits()
    }

    /// Qualify disposable context-cache entries by account so identical session IDs cannot collide.
    #[inline]
    pub fn context_cache_key(&self, sid: &str) -> String {
        format!("{}:{sid}", self.user_id)
    }

    /// Reject document access naming an agent other than this handle owns, or a record that
    /// only Accounts may read and write.
    #[inline]
    pub fn validate_agent_doc_key(&self, key: &str) -> Result<()> {
        webagent_storage::routing::refuse_account_key(key)?;
        webagent_storage::routing::validate_agent_doc_key(&self.agent_id, key)
    }

    /// Borrow this view's three authorities for Storage routing.
    #[inline]
    pub fn planes(&self) -> Planes<'_> {
        Planes {
            application: &self.app_pool,
            user: &self.pool,
            agent: &self.agent_pool,
            models: &self.models_pool,
        }
    }

    /// Route each known namespace to its user, agent or application authority.
    #[inline]
    pub fn pool_for(&self, key: &str) -> &SqlitePool {
        self.planes().for_key(key)
    }

    /// Seal an account record with the key of the file it is stored in.
    pub fn seal_account(&self, value: &Value) -> Result<Vec<u8>> {
        match &self.accounts_place.cipher {
            Some(cipher) => cipher.seal(value),
            None => self.seal(value),
        }
    }

    /// Open a record sealed by [`Self::seal_account`].
    pub fn unseal_account(&self, data: &[u8]) -> Result<Value> {
        match &self.accounts_place.cipher {
            Some(cipher) => cipher.unseal(data),
            None => self.unseal(data),
        }
    }

    // Each agent has a random data key; only the trusted storage boundary unwraps it.
    // Storage owns the envelope format and key conversion; this view selects the key.

    /// Seal with the bound agent's key.
    pub fn seal_agent(&self, value: &Value) -> Result<Vec<u8>> {
        self.seal_agent_for(&self.agent_id, value)
    }

    /// Select the bound view's key first, then the shared registry.
    fn agent_key(&self, agent: &str) -> Result<AgentCipher> {
        let keys = self
            .agent_keys
            .read()
            .map_err(|_| anyhow!("Agent key registry unavailable"))?;
        if agent == self.agent_id {
            self.agent_cipher.as_ref().or_else(|| keys.get(agent))
        } else {
            keys.get(agent)
        }
        .cloned()
        .ok_or_else(|| anyhow!("Agent key unavailable"))
    }

    /// Seal with a named agent's key.
    pub fn seal_agent_for(&self, agent: &str, value: &Value) -> Result<Vec<u8>> {
        self.agent_key(agent)?.seal(agent, value)
    }

    /// Open a record sealed with the bound agent's key.
    pub fn unseal_agent(&self, data: &[u8]) -> Result<Value> {
        self.unseal_agent_for(&self.agent_id, data)
    }

    /// Open a record sealed with a named agent's key.
    pub fn unseal_agent_for(&self, agent: &str, data: &[u8]) -> Result<Value> {
        if data.len() < 36 || !webagent_storage::codec::is_agent_envelope(data) {
            return Err(anyhow!("Invalid agent record envelope"));
        }
        self.agent_key(agent)?.unseal(agent, data)
    }

    /// Bind this view's agent key, creating and registering it on first use.
    pub async fn initialize_agent_encryption(&mut self) -> Result<()> {
        let registered = self
            .agent_keys
            .read()
            .map_err(|_| anyhow!("Agent key registry unavailable"))?
            .get(&self.agent_id)
            .cloned();
        if let Some(cipher) = registered {
            self.agent_cipher = Some(cipher);
            return Ok(());
        }
        let cipher = webagent_storage::codec::initialize_agent_key(
            &self.agent_pool,
            &self.codec,
            &self.agent_id,
        )
        .await?;
        self.agent_cipher = Some(cipher.clone());
        self.agent_keys
            .write()
            .map_err(|_| anyhow!("Agent key registry unavailable"))?
            .insert(self.agent_id.clone(), cipher);
        Ok(())
    }
}
