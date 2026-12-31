//! Account planes: opening an account's own database (once per process, with its one-time
//! migrations), the connected-slot bound, and removing a deleted account's files. The root
//! `Store::for_user` and `Store::for_identity` wrap these handles.
use crate::StorageStore;
use anyhow::{anyhow, Result};
use std::sync::Arc;
use webagent_accounts_host::AccountsStore;
use webagent_host_core::StoreCore;
use webagent_storage::pool::UserPlane;

impl StorageStore {
    /// Select an existing account database while sharing cache budgets and retaining active invalidation gates.
    pub async fn for_user(&self, user_id: &str) -> Result<Self> {
        if !webagent_access::valid_id(user_id) {
            return Err(anyhow!("Invalid account identity"));
        }
        // The deleted-account fence; scans call this for every account each tick, so it
        // checks the row without decrypting the record.
        if !self.accounts_repository().account_exists(user_id).await? {
            return Err(anyhow!("Account not found"));
        }
        self.open_user(user_id).await
    }
    /// `for_user` for a request's caller: the authentication middleware read the account row
    /// (or its `auth_epoch`) during this request, which is the same existence fence.
    pub async fn for_identity(
        &self,
        identity: &webagent_access::identity::Identity,
    ) -> Result<Self> {
        let user_id = identity.user_id();
        if !webagent_access::valid_id(user_id) {
            return Err(anyhow!("Invalid account identity"));
        }
        self.open_user(user_id).await
    }
    /// Removes a deleted account's own files (`user_data/<id>`: its database, attachments and
    /// model settings) after closing the handles this process keeps. Refused while the account
    /// row exists, so nothing reopens it afterwards (`for_user` refuses a missing row).
    pub async fn remove_account_files(&self, user_id: &str) -> Result<()> {
        if user_id == "admin" || !webagent_access::valid_id(user_id) {
            return Err(anyhow!("Invalid account identity"));
        }
        if self.accounts_repository().account_exists(user_id).await? {
            return Err(anyhow!("Account still exists"));
        }
        // A handle still held elsewhere (an open stream) must not stall the caller: closing
        // waits a bounded time, and an open file outlives its removed name.
        let wait = std::time::Duration::from_secs(10);
        let state = self.user_states.write().await.remove(user_id);
        if let Some(state) = state {
            let _ = tokio::time::timeout(wait, state.pool.close()).await;
        }
        let models = self.user_models.write().await.remove(user_id);
        if let Some((pool, _)) = models {
            let _ = tokio::time::timeout(wait, pool.close()).await;
        }
        match std::fs::remove_dir_all(self.root.join("user_data").join(user_id)) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
            _ => Ok(()),
        }
    }
    /// One connected-account slot (API-SLOT-WAIT): take a free one; otherwise one eviction
    /// pass, then a first-come wait on the slot queue, where another pass runs only when an
    /// account's last handle drops; refuse with [`webagent_storage::pool::Busy`] at `deadline`.
    pub async fn connected_slot(
        &self,
        deadline: tokio::time::Instant,
    ) -> Result<tokio::sync::OwnedSemaphorePermit> {
        let states = self.user_states.clone();
        let queue = webagent_storage::pool::connected_slots();
        queue
            .take(deadline, || {
                let states = states.clone();
                async move {
                    let freed = {
                        let mut states = states.write().await;
                        webagent_storage::pool::free_one_slot(&mut states)
                    };
                    // Dropped after the registry lock: their connections and slots close here.
                    !freed.is_empty()
                }
            })
            .await
            .map_err(Into::into)
    }
    pub fn open_user<'a>(
        &'a self,
        user_id: &'a str,
    ) -> impl std::future::Future<Output = Result<Self>> + Send + 'a {
        webagent_boundary::future(self.open_user_body(user_id))
    }
    pub async fn open_user_body(&self, user_id: &str) -> Result<Self> {
        let deadline = tokio::time::Instant::now()
            + std::time::Duration::from_millis(webagent_storage::pool::connect_wait_ms());
        // Every path yields the user's plane once, so this is a block, not a loop.
        let state = 'open: {
            if let Some(state) = self.user_states.read().await.get(user_id).cloned() {
                break 'open state;
            }
            // A slot is taken before the database opens, so concurrent requests cannot pass
            // the bound between the check and the open.
            let slot = self.connected_slot(deadline).await?;
            {
                let mut states = self.user_states.write().await;
                if let Some(state) = states.get(user_id) {
                    break 'open state.clone();
                }
                webagent_storage::pool::retain_active_users(&mut states);
                let path = self
                    .root
                    .join("user_data")
                    .join(user_id)
                    .join(format!("{user_id}.db"));
                // C7: a file this process already set up (schema, notification tables,
                // one-time migrations) only reconnects after its plane was evicted.
                let known = webagent_storage::pool::set_up_key(&path)
                    .is_some_and(|key| webagent_storage::pool::is_set_up(&key));
                let pool = if known {
                    // SLOT-COUNTERS: this account's plane was evicted or released earlier.
                    webagent_storage::pool::note_reopen();
                    webagent_storage::pool::connect_pool(&path, true, true).await?
                } else {
                    crate::open_pool(&path, true, true).await?
                };
                let mut state = UserPlane::new(pool);
                if known {
                    state
                        .migrated
                        .store(true, std::sync::atomic::Ordering::Release);
                }
                // Every user shares one retained-cache budget per Store family.
                // User-qualified context keys prevent cross-account collisions.
                state.context_cache = self.context_cache.clone();
                state.slot = Some(Arc::new(slot));
                states.insert(user_id.to_owned(), state.clone());
                state
            }
        };
        state.touch();
        let migrated = state.migrated.clone();
        // The administrator's plane is never evicted, so its handles need no idle signal.
        let plane_use = (user_id != "admin").then(|| state.handle_use());
        let handle = Self {
            core: StoreCore {
                app_pool: self.app_pool.clone(),
                accounts_pool: self.accounts_pool.clone(),
                accounts_place: self.accounts_place.clone(),
                models_pool: self.models_pool.clone(),
                models_cipher: self.models_cipher.clone(),
                user_models: self.user_models.clone(),
                pool: state.pool,
                agent_pool: self.agent_pool.clone(),
                review_pool: self.review_pool.clone(),
                root: self.root.clone(),
                user_id: user_id.to_owned(),
                agent_id: self.agent_id.clone(),
                user_states: self.user_states.clone(),
                agent_states: self.agent_states.clone(),
                codec: self.codec.clone(),
                agent_cipher: self.agent_cipher.clone(),
                agent_keys: self.agent_keys.clone(),
                agent_returns: self.agent_returns.clone(),
                context_cache: state.context_cache,
                context_gate: state.context_gate,
                plane_use,
            },
        };
        // Marker-guarded migrations never revert; scans call for_user for every account each tick.
        if !migrated.load(std::sync::atomic::Ordering::Acquire) {
            handle.migrate_session_metadata().await?;
            handle.migrate_archived_status().await?;
            migrated.store(true, std::sync::atomic::Ordering::Release);
            let path = self
                .root
                .join("user_data")
                .join(user_id)
                .join(format!("{user_id}.db"));
            if let Some(key) = webagent_storage::pool::set_up_key(&path) {
                webagent_storage::pool::mark_set_up(key);
            }
        }
        Ok(handle)
    }
}
