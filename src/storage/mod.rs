//! Durable storage for the three owners: application, agent, and user.
//! A run revision and a time-limited lease stop stale processes from replacing
//! newer progress. See docs/code-tour.md before following the SQL below.
#[cfg(test)]
mod activity_tests;
mod agent_encryption;
mod agent_memberships;
#[path = "../../crates/modules/chat/host/storage/artifacts.rs"]
mod artifacts;
mod background_tasks;
#[cfg(test)]
mod base_task_tests;
#[path = "../../crates/modules/chat/host/storage/conversation_history.rs"]
pub(crate) mod conversation_history;
#[path = "../../crates/modules/chat/host/storage/conversation_privacy.rs"]
mod conversation_privacy;
#[cfg(test)]
mod execution_metadata_tests;
#[path = "../../crates/modules/chat/host/storage/followup_queue.rs"]
mod followup_queue;
#[cfg(test)]
mod mode_names_tests;
#[path = "../../crates/modules/chat/host/storage/naming.rs"]
mod naming;
#[cfg(test)]
mod own_skills_tests;
#[cfg(test)]
mod reasoning_cleanup_tests;
#[path = "../../crates/modules/chat/host/storage/search.rs"]
pub(crate) mod search;
#[path = "../../crates/modules/chat/host/storage/session.rs"]
pub(crate) mod session;
#[path = "../../crates/modules/chat/host/storage/session_messaging.rs"]
mod session_messaging;
#[path = "../../crates/modules/chat/host/storage/task_list.rs"]
mod task_list;
#[cfg(test)]
pub(crate) use task_list::RECORD_MESSAGE_REQUESTS;
pub(crate) use webagent_notifications as notifications;
#[path = "../../crates/modules/actions/host/storage.rs"]
mod actions;
#[path = "../../crates/modules/files/host/storage/attachments.rs"]
mod attachments;
#[path = "../../crates/modules/files/host/storage/compression_upkeep.rs"]
mod compression_upkeep;
pub(crate) mod context_assets;
mod engine;
#[path = "../../crates/modules/files/host/storage/history_retention.rs"]
mod history_retention;
#[path = "../../crates/modules/chat/host/storage/main_notes.rs"]
mod main_notes;
mod module_records;
#[path = "../../crates/modules/chat/host/storage/participation.rs"]
pub(crate) mod participation;
mod requester_quota;
#[cfg(test)]
pub(crate) use requester_quota::FAIL_RETAKE;
pub(crate) use requester_quota::{limit_refusal, AGENT_USERS_FULL, OWNER_RUNS_FULL};
#[cfg(test)]
mod review_tests;
#[cfg(test)]
mod run_save_long_history_tests;
#[cfg(test)]
mod run_step_records_tests;
mod scan;
pub(crate) use scan::WriteMarks;
#[path = "../../crates/modules/chat/host/storage/shared_chat.rs"]
pub(crate) mod shared_chat;
#[path = "../../crates/modules/files/host/storage/storage_limits.rs"]
pub(crate) mod storage_limits;
#[path = "../../crates/modules/notifications/host/user_notices.rs"]
mod user_notices;

use crate::access;
use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};
use sqlx::{sqlite::SqliteRow, Row, SqlitePool};
use std::path::Path;
use std::{collections::HashMap, sync::Arc};
use tokio::sync::RwLock;

use webagent_accounts_host::AccountsStore;
pub use webagent_host_core::StoreCore;
use webagent_storage::recovery::recovery_item_digest;
pub use webagent_storage_host::StorageStore;

#[cfg(test)]
use webagent_storage::{codec::load_or_create_key, recovery::recovery_digest};
use webagent_storage::{
    codec::{AgentKeys, Codec},
    docs,
    pool::UserPlane,
};
// The encryption switch is Storage-owned; existing callers keep the crate::store path.
pub(crate) use webagent_storage::settings::{
    admin_encryption_enabled, read_settings, settings_path,
};

const PROMPT_SLOT_NAME_MAX: usize = 128;
const PROMPT_SLOT_CONTENT_MAX: usize = 16 * 1024;
const PROMPT_SLOT_COUNT_MAX: usize = 32;
const PROMPT_SLOT_TOTAL_MAX: usize = 64 * 1024;

/// True when two chat texts share at least `threshold` of their distinct words (Jaccard), so a
/// final reply that lightly rewords or extends a kept closing message counts as a repeat. A
/// threshold of 0 or less turns the check off. Mirrors `nearDuplicate` in web/chat/transcript/live-slot.js.
fn near_duplicate(kept: &Value, reply: &Value, threshold: f64) -> bool {
    let words = |text: &Value| -> std::collections::HashSet<String> {
        text.as_str()
            .unwrap_or_default()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|word| !word.is_empty())
            .map(str::to_lowercase)
            .collect()
    };
    let (kept, reply) = (words(kept), words(reply));
    let union = kept.union(&reply).count();
    threshold > 0.0
        && union > 0
        && kept.intersection(&reply).count() as f64 >= threshold * union as f64
}

/// The root storage handle. Its storage-owned record methods are [`StorageStore`]'s
/// (`webagent-storage-host`) and its resources and primitives the shared [`StoreCore`], both
/// reached through `Deref`; module host crates extend `StoreCore`.
#[derive(Clone)]
pub struct Store {
    storage: StorageStore,
}

impl std::ops::Deref for Store {
    type Target = StorageStore;
    fn deref(&self) -> &StorageStore {
        &self.storage
    }
}

impl std::ops::DerefMut for Store {
    fn deref_mut(&mut self) -> &mut StorageStore {
        &mut self.storage
    }
}

/// Open a storage authority and add the notification tables its plane stages.
pub(crate) async fn open_pool(path: &Path, events: bool, runs: bool) -> Result<SqlitePool> {
    let pool = webagent_storage::pool::open_pool(path, events, runs).await?;
    if events {
        let plane = if runs {
            notifications::Plane::User
        } else {
            notifications::Plane::Application
        };
        notifications::schema(&pool, plane).await?;
    }
    Ok(pool)
}

impl Store {
    /// Initialize the three storage authorities, migrations and shared per-owner handles under one encryption key.
    pub async fn open(root: &Path) -> Result<Self> {
        std::fs::create_dir_all(root)?;
        let codec = Codec::open(root)?;
        // A malformed file was refused by `Codec::open` above; a missing one keeps the default.
        let settings = webagent_storage::settings::read_settings(root)?;
        webagent_storage::pool::set_max_connected_users(
            webagent_storage::settings::max_connected_users(&settings)?,
        );
        // API-TASK-BOUND: every account connection is a thread. The process opens at most
        // `max_connected` account databases, each with `max_connections` connections that an
        // idle database gives up after `idle_seconds`; together both bound the thread count.
        webagent_storage::pool::set_pool_connections(webagent_storage::settings::pool_connections(
            &settings,
        )?);
        webagent_storage::pool::set_idle_seconds(webagent_storage::settings::idle_seconds(
            &settings,
        )?);
        webagent_storage::pool::set_connect_wait_ms(webagent_storage::settings::connect_wait_ms(
            &settings,
        )?);
        // HELD-WRITE-WATCH: before the first pool opens, which installs the capture hook.
        webagent_storage::held_writes::set_backtraces(
            webagent_storage::settings::held_transaction_backtraces(&settings)?,
        );
        // DICTIONARY-BOUND: bytes of loaded compression dictionaries this process keeps.
        webagent_storage::dictionary::set_budget(webagent_storage::settings::dictionary_budget(
            &settings,
        )?);
        // KEPT-COPIES: the counter-checked document cache's budget and per-record limit, given
        // to the one cache this Store family shares (made with the administrator's plane below).
        let kept_limits = (
            webagent_storage::settings::kept_budget(&settings)?,
            webagent_storage::settings::kept_record_limit(&settings)?,
        );
        // Keep the administrator's original data path during migration.
        let mut admin_state =
            UserPlane::new(open_pool(&root.join("user_data/admin/admin.db"), true, true).await?);
        admin_state
            .context_cache
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .counted_records =
            webagent_storage::cache::CountedRecords::with_limits(kept_limits.0, kept_limits.1);
        // The administrator's plane counts as a connected database and is never evicted.
        admin_state.slot = webagent_storage::pool::try_connected_slot().map(Arc::new);
        let mut user_states = HashMap::new();
        user_states.insert("admin".to_owned(), admin_state.clone());
        let shared_agent_pool = open_pool(
            &root.join("agent_data/shared_default/shared_default.db"),
            false,
            false,
        )
        .await?;
        let mut agent_states = HashMap::new();
        agent_states.insert("shared_default".to_owned(), shared_agent_pool.clone());
        let review_pool = webagent_storage_host::review::open_review_pool(root).await?;
        let app_pool = open_pool(&root.join("db/app.db"), true, false).await?;
        // The Model Catalog's own database: catalog, platform roster, model keys and the
        // catalog's bridge link, sealed with its own data key and counted by the same
        // `plain_revisions` triggers app.db used to carry.
        let (models_pool, models_cipher) =
            webagent_storage::pool::open_models_pool(&root.join("db/models.db"), &codec).await?;
        // Model records left in app.db by earlier releases are dropped, not moved (fresh start,
        // user decision 2026-12-04); nothing reads them there any more. Bridge queue, pairing
        // and client records (`harness_bridge_*`) moved to db/bridge.db: clients pair again.
        sqlx::query(
            "DELETE FROM docs WHERE key GLOB 'model_selection:*' OR key GLOB 'platform_catalog:*'
                OR key GLOB 'platform_credential:*' OR key GLOB 'harness_bridge_*'
                OR key GLOB 'provider_credential:*' OR key='provider_tokens'
                OR key GLOB 'credential:*' OR key GLOB 'account_models:*'
                OR key GLOB 'model_adoption:*' OR key GLOB 'receipt:model-adoption:*'",
        )
        .execute(&app_pool)
        .await?;
        let mut store = Self {
            storage: StorageStore {
                core: StoreCore {
                    app_pool,
                    models_pool,
                    models_cipher,
                    user_models: Arc::default(),
                    pool: admin_state.pool.clone(),
                    agent_pool: shared_agent_pool,
                    review_pool,
                    root: root.to_owned(),
                    user_id: "admin".to_owned(),
                    agent_id: "shared_default".to_owned(),
                    user_states: Arc::new(RwLock::new(user_states)),
                    agent_states: Arc::new(RwLock::new(agent_states)),
                    codec,
                    agent_cipher: None,
                    agent_keys: AgentKeys::default(),
                    context_cache: admin_state.context_cache,
                    context_gate: admin_state.context_gate,
                    plane_use: None,
                },
            },
        };
        sqlx::raw_sql(
            "CREATE TABLE IF NOT EXISTS prompt_slots (
                slot_name TEXT PRIMARY KEY, order_index INTEGER NOT NULL,
                locked INTEGER NOT NULL CHECK(locked IN (0,1)),
                merge_mode TEXT NOT NULL CHECK(merge_mode IN ('replace','append')),
                content BLOB NOT NULL, revision INTEGER NOT NULL CHECK(revision > 0),
                updated_at INTEGER NOT NULL);
             CREATE INDEX IF NOT EXISTS prompt_slots_order ON prompt_slots(order_index,slot_name);",
        )
        .execute(&store.agent_pool)
        .await?;
        let existing_key_table: Option<String> = sqlx::query_scalar(
            "SELECT name FROM sqlite_master WHERE type='table' AND name='agent_key_envelopes'",
        )
        .fetch_optional(&store.agent_pool)
        .await?;
        // Reopen must load the retained key before legacy/default readers encounter encrypted records.
        if existing_key_table.is_some() {
            store.initialize_agent_encryption().await?;
        }
        store.migrate_legacy(root).await?;
        store.migrate_session_metadata().await?;
        store.migrate_archived_status().await?;
        store.init_accounts().await?;
        store.init_access_policy().await?;
        store.init_policy_tiers().await?;
        store.access_repository().ensure_account_ladder()?;
        store.reconcile_guest_account_levels().await?;
        store.ensure_test_accounts().await?;
        store.init_agent_tables().await?;
        store.ensure_default_agent_directory().await?;
        store.initialize_agent_encryption().await?;
        // Complete the bounded authority conversion before either API or loop can serve work.
        for agent in store.agent_ids().await? {
            let view = store.for_agent(&agent).await?;
            view.import_agent_memberships().await?;
            view.migrate_mode_names().await?;
        }
        store.pin_conversation_privacy().await?;
        webagent_engine::due::schema(&store.app_pool).await?;
        // Website widget resume tokens: a plain index (key, owner, expiry) so expired tokens and a
        // removed account's tokens are found without decrypting every record.
        sqlx::raw_sql("CREATE TABLE IF NOT EXISTS embed_resume(key TEXT PRIMARY KEY,user_id TEXT NOT NULL,expires_at INTEGER NOT NULL);
            CREATE INDEX IF NOT EXISTS embed_resume_expiry ON embed_resume(expires_at);")
            .execute(&store.app_pool)
            .await?;
        webagent_engine::usage_ledger::schema(&store.app_pool).await?;
        // A loop process opens (and migrates) only the accounts it serves; the API opens every
        // account.
        let mut users = store.all_user_ids().await?;
        webagent_engine::partition::retain_owned(&mut users);
        for user in users {
            store.for_user(&user).await?;
            // Migrated; close the pool so start-up does not keep a connection per account.
            if user != "admin" {
                if let Some(state) = store.user_states.write().await.remove(&user) {
                    state.pool.close().await;
                }
            }
        }
        store
            .models_repository()
            .ensure_agent_roster_storage()
            .await?;
        Ok(store)
    }
    /// Select an existing account database while sharing cache budgets and retaining active invalidation gates.
    pub async fn for_user(&self, user_id: &str) -> Result<Self> {
        if !access::valid_id(user_id) {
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
    pub async fn for_identity(&self, identity: &access::identity::Identity) -> Result<Self> {
        let user_id = identity.user_id();
        if !access::valid_id(user_id) {
            return Err(anyhow!("Invalid account identity"));
        }
        self.open_user(user_id).await
    }
    /// Removes a deleted account's own files (`user_data/<id>`: its database, attachments and
    /// model settings) after closing the handles this process keeps. Refused while the account
    /// row exists, so nothing reopens it afterwards (`for_user` refuses a missing row).
    pub async fn remove_account_files(&self, user_id: &str) -> Result<()> {
        if user_id == "admin" || !access::valid_id(user_id) {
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
    async fn connected_slot(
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
    async fn open_user(&self, user_id: &str) -> Result<Self> {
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
                    open_pool(&path, true, true).await?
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
            storage: StorageStore {
                core: StoreCore {
                    app_pool: self.app_pool.clone(),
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
                    context_cache: state.context_cache,
                    context_gate: state.context_gate,
                    plane_use,
                },
            },
        };
        // Marker-guarded migrations never revert; scans call for_user for every account each tick.
        if !migrated.load(std::sync::atomic::Ordering::Acquire) {
            handle.migrate_session_metadata().await?;
            handle.migrate_archived_status().await?;
            handle.pin_conversation_privacy().await?;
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
    /// Select a registered agent database without changing the canonical conversation user authority.
    pub async fn for_agent(&self, agent_id: &str) -> Result<Self> {
        if !access::valid_agent_id(agent_id) {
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
                    let pool = crate::agent_storage::open_agent_pool(&self.root, agent_id).await?;
                    states.insert(agent_id.to_owned(), pool.clone());
                    pool
                }
            }
        };
        let mut view = Self {
            storage: StorageStore {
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
            },
        };
        view.initialize_agent_encryption().await?;
        Ok(view)
    }
    /// Create agent-owned tables and migrate the legacy default agent and prompt slots once.
    async fn init_agent_tables(&self) -> Result<()> {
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
            CREATE INDEX IF NOT EXISTS agent_prompts_order ON agent_prompts(agent_id,order_index,slot_name);")
            .execute(&self.agent_pool).await?;
        webagent_storage::revisions::install_agent(&self.agent_pool).await?;
        let mut tx = self.agent_pool.begin().await?;
        let exists: Option<String> =
            sqlx::query_scalar("SELECT id FROM agents WHERE id='shared_default'")
                .fetch_optional(&mut *tx)
                .await?;
        if exists.is_none() {
            let model_blob: Option<Vec<u8>> =
                sqlx::query_scalar("SELECT value FROM docs WHERE key='agent:shared_default:model'")
                    .fetch_optional(&mut *tx)
                    .await?;
            let old_model = model_blob
                .map(|blob| self.unseal(&blob))
                .transpose()?
                .unwrap_or(json!({"model":"gpt-6-luna"}));
            let ability_blob: Option<Vec<u8>> = sqlx::query_scalar(
                "SELECT value FROM docs WHERE key='agent_abilities:shared_default'",
            )
            .fetch_optional(&mut *tx)
            .await?;
            let old_abilities = ability_blob
                .map(|blob| self.unseal(&blob))
                .transpose()?
                .unwrap_or(json!({"revision":0,"visibility":{},"skill_visibility":{}}));
            let mut modes = serde_json::Map::new();
            if let Some(old) = old_abilities["visibility"].as_object() {
                for (id, mode) in old {
                    if mode != "off" {
                        modes.insert(id.clone(), mode.clone());
                    }
                }
            }
            let metadata = json!({"discovery_default":"on_request","ability_modes":modes,
                "skill_modes":old_abilities["skill_visibility"],"tool_modes":{},"ability_access":{},
                "ability_revision":old_abilities["revision"].as_i64().unwrap_or(0).max(0),
                // The onboarding agent: signed-out visitors and every app login may chat.
                "member_access":{"visitor_access":true,"app_login_members":true}});
            let now: i64 = sqlx::query_scalar("SELECT CAST(strftime('%s','now') AS INTEGER)")
                .fetch_one(&mut *tx)
                .await?;
            sqlx::query("INSERT INTO agents(id,name,description,provider,model,status,metadata,revision,created_at,updated_at) VALUES(?,?,?,?,?,?,?,?,?,?)")
                .bind("shared_default").bind("WebAgent").bind("")
                .bind(old_model["provider"].as_str().unwrap_or("openai_subscription"))
                .bind(old_model["model"].as_str().unwrap_or("gpt-6-luna"))
                .bind("active").bind(if self.agent_cipher.is_some(){self.seal_agent(&metadata)?}else{self.seal(&metadata)?})
                .bind(old_abilities["revision"].as_i64().unwrap_or(0).max(0))
                .bind(now).bind(now).execute(&mut *tx).await?;
            if let Some(old) = old_abilities["visibility"].as_object() {
                for (id, mode) in old {
                    sqlx::query("INSERT INTO agent_connections(id,agent_id,connection_type,section,enabled,config,revision,created_at,updated_at) VALUES(?,?,?,?,?,?,?,?,?)")
                        .bind(format!("ability:{id}")).bind("shared_default").bind(id).bind("ability")
                        .bind((mode != "off") as i64).bind(if self.agent_cipher.is_some(){self.seal_agent(&json!({}))?}else{self.seal(&json!({}))?})
                        .bind(1_i64).bind(now).bind(now).execute(&mut *tx).await?;
                }
            }
            sqlx::query("INSERT INTO agent_prompts(id,agent_id,slot_name,order_index,lock,merge_mode,content,revision,updated_at)
                SELECT 'shared_default:'||slot_name,'shared_default',slot_name,order_index,locked,merge_mode,content,revision,updated_at FROM prompt_slots")
                .execute(&mut *tx).await?;
        }
        tx.commit().await?;
        webagent_agents::avatar::install(&self.agent_pool).await?;
        Ok(())
    }
    /// Abilities seeds absent connections without overriding saved choices.
    pub async fn ensure_agent_connections(&self, ability_ids: &[String]) -> Result<()> {
        self.ability_controls()
            .ensure_agent_connections(ability_ids)
            .await
    }
    /// Read the bound agent model assignment from its canonical agent table.
    pub async fn agent_model(&self) -> Result<Value> {
        let row = sqlx::query("SELECT provider,model FROM agents WHERE id=?")
            .bind(&self.agent_id)
            .fetch_one(&self.agent_pool)
            .await?;
        Ok(json!({"provider":row.get::<String,_>("provider"),"model":row.get::<String,_>("model")}))
    }
    /// Replace the bound agent provider/model assignment and advance its table revision.
    pub async fn save_agent_model(&self, value: &Value) -> Result<()> {
        sqlx::query("UPDATE agents SET provider=?,model=?,revision=revision+1,updated_at=strftime('%s','now') WHERE id=?")
            .bind(value["provider"].as_str().ok_or_else(||anyhow!("Missing provider"))?)
            .bind(value["model"].as_str().ok_or_else(||anyhow!("Missing model"))?)
            .bind(&self.agent_id)
            .execute(&self.agent_pool).await?;
        Ok(())
    }
    /// Read ability controls for the agent already selected by this handle.
    pub async fn agent_abilities(&self) -> Result<Value> {
        self.agent_abilities_for(&self.agent_id).await
    }
    /// Preserve the shared projection used by Context's deduplication settings adapter.
    pub(crate) fn tool_result_overrides(metadata: &Value) -> Result<Value> {
        webagent_abilities::controls::tool_result_overrides(metadata)
    }
    /// Read through the independently compiled Abilities owner with the existing scope.
    pub async fn agent_abilities_for(&self, agent_id: &str) -> Result<Value> {
        self.ability_controls().agent_abilities_for(agent_id).await
    }
    /// Abilities owns the original encrypted CAS/audit transaction.
    pub async fn save_agent_abilities(&self, value: &Value, expected_revision: u64) -> Result<()> {
        self.ability_controls()
            .save_agent_abilities(value, expected_revision)
            .await
    }
    /// C7: whether the selected agent's settings opt into repository notices (plain flag).
    pub async fn repository_notices_opted_in(&self) -> Result<bool> {
        self.ability_controls().repository_notices_opted_in().await
    }
    fn ability_controls(&self) -> webagent_abilities::controls::Repository<'_, Self> {
        webagent_abilities::controls::Repository::new(
            &self.agent_pool,
            &self.agent_id,
            self.current_user_id(),
            self,
        )
    }
    /// Reject ambiguous, reserved or oversized prompt-slot identities before agent-table access.
    fn validate_prompt_slot_name(name: &str) -> Result<()> {
        if name.is_empty()
            || name.len() > PROMPT_SLOT_NAME_MAX
            || name.trim() != name
            || name.chars().any(char::is_control)
            || name == "__skills__"
        {
            return Err(anyhow!("Invalid prompt slot name"));
        }
        Ok(())
    }
    /// Decrypt one agent prompt row into the public slot shape, rejecting nontext content.
    fn prompt_slot_from_row(&self, row: &SqliteRow) -> Result<Value> {
        let content = self.unseal(&row.get::<Vec<u8>, _>("content"))?;
        let content = content
            .as_str()
            .ok_or_else(|| anyhow!("Invalid encrypted prompt slot content"))?;
        Ok(json!({
            "slot_name": row.get::<String, _>("slot_name"),
            "order_index": row.get::<i64, _>("order_index"),
            "lock": row.get::<i64, _>("locked") != 0,
            "merge_mode": row.get::<String, _>("merge_mode"),
            "content": content,
            "revision": row.get::<i64, _>("revision"),
            "updated_at": row.get::<i64, _>("updated_at")
        }))
    }
    /// Read ordered prompt slots for the bound agent using the canonical agent-table path.
    pub async fn list_prompt_slots(&self) -> Result<Vec<Value>> {
        self.list_agent_prompt_slots(&self.agent_id).await
    }
    /// Read one bound agent ordered prompt snapshot and enforce count and total-content limits.
    pub async fn list_agent_prompt_slots(&self, agent_id: &str) -> Result<Vec<Value>> {
        if agent_id != self.agent_id {
            return Err(anyhow!("Agent view mismatch"));
        }
        let rows = sqlx::query(
            "SELECT slot_name,order_index,lock AS locked,merge_mode,content,revision,updated_at
             FROM agent_prompts WHERE agent_id=? ORDER BY order_index,slot_name",
        )
        .bind(agent_id)
        .fetch_all(&self.agent_pool)
        .await?;
        if rows.len() > PROMPT_SLOT_COUNT_MAX {
            return Err(anyhow!("Prompt slot count exceeds limit"));
        }
        let mut total = 0usize;
        let mut slots = Vec::with_capacity(rows.len());
        for row in &rows {
            let slot = self.prompt_slot_from_row(row)?;
            let length = slot["content"].as_str().unwrap().len();
            if length > PROMPT_SLOT_CONTENT_MAX {
                return Err(anyhow!("Prompt slot content exceeds limit"));
            }
            total = total
                .checked_add(length)
                .ok_or_else(|| anyhow!("Prompt slot content total exceeds limit"))?;
            if total > PROMPT_SLOT_TOTAL_MAX {
                return Err(anyhow!("Prompt slot content total exceeds limit"));
            }
            slots.push(slot);
        }
        Ok(slots)
    }
    /// Cheap aggregate over the same prompt rows the composition reads, without
    /// decrypting or sizing any content. It is the prompt-slot part of the
    /// composition revision stamp polled by the abilities overview.
    pub async fn prompt_slot_stamp(&self) -> Result<(i64, i64, i64)> {
        let row = sqlx::query(
            "SELECT COUNT(*) AS slots, COALESCE(MAX(updated_at),0) AS updated,
                    COALESCE(SUM(revision),0) AS revisions
             FROM agent_prompts WHERE agent_id=?",
        )
        .bind(&self.agent_id)
        .fetch_one(&self.agent_pool)
        .await?;
        Ok((row.get("slots"), row.get("updated"), row.get("revisions")))
    }
    /// Read an optional named prompt slot only inside the bound agent authority.
    pub async fn get_prompt_slot(&self, name: &str) -> Result<Option<Value>> {
        Self::validate_prompt_slot_name(name)?;
        let row = sqlx::query(
            "SELECT slot_name,order_index,lock AS locked,merge_mode,content,revision,updated_at
             FROM agent_prompts WHERE agent_id=? AND slot_name=?",
        )
        .bind(&self.agent_id)
        .bind(name)
        .fetch_optional(&self.agent_pool)
        .await?;
        row.as_ref()
            .map(|row| self.prompt_slot_from_row(row))
            .transpose()
    }
    /// Create or revise a prompt slot through the shared validated transaction without an action receipt.
    pub async fn upsert_prompt_slot(
        &self,
        name: &str,
        content: &str,
        order_index: Option<i64>,
        lock: Option<bool>,
        merge_mode: Option<&str>,
        expected_revision: i64,
    ) -> Result<Value> {
        self.upsert_prompt_slot_receipted(
            name,
            content,
            order_index,
            lock,
            merge_mode,
            expected_revision,
            None,
        )
        .await
    }
    /// Reserve the agent writer, enforce revision/capacity bounds and commit slot plus optional retry receipt atomically.
    pub(crate) async fn upsert_prompt_slot_receipted(
        &self,
        name: &str,
        content: &str,
        order_index: Option<i64>,
        lock: Option<bool>,
        merge_mode: Option<&str>,
        expected_revision: i64,
        receipt: Option<(&str, &str)>,
    ) -> Result<Value> {
        Self::validate_prompt_slot_name(name)?;
        if content.len() > PROMPT_SLOT_CONTENT_MAX {
            return Err(anyhow!("Prompt slot content exceeds limit"));
        }
        if expected_revision < 0 {
            return Err(anyhow!("Invalid prompt slot revision"));
        }
        if order_index.is_some_and(|value| !(0..=1_000_000).contains(&value)) {
            return Err(anyhow!("Invalid prompt slot order"));
        }
        if merge_mode.is_some_and(|value| value != "replace" && value != "append") {
            return Err(anyhow!("Invalid prompt slot merge mode"));
        }
        let mut tx = self.agent_pool.begin().await?;
        // Reserve the writer before capacity reads; concurrent creates cannot
        // both pass the count and assembled-size checks.
        sqlx::query("UPDATE agent_prompts SET revision=revision WHERE 0")
            .execute(&mut *tx)
            .await?;
        if let Some((key, hash)) = receipt {
            if let Some(record) = self.action_agent_receipt_tx(&mut tx, key).await? {
                if record["arguments_digest"] != hash {
                    return Err(anyhow!("Action receipt input conflict"));
                }
                return Ok(record["result"]["output"]["slot"].clone());
            }
        }
        let rows = sqlx::query(
            "SELECT slot_name,order_index,lock AS locked,merge_mode,content,revision,updated_at
             FROM agent_prompts WHERE agent_id=?",
        )
        .bind(&self.agent_id)
        .fetch_all(&mut *tx)
        .await?;
        let existing = rows
            .iter()
            .find(|row| row.get::<String, _>("slot_name") == name);
        match (existing, expected_revision) {
            (None, 0) => {}
            (None, _) => return Err(anyhow!("Prompt slot not found")),
            (Some(row), revision) if revision > 0 && row.get::<i64, _>("revision") == revision => {}
            _ => return Err(anyhow!("Prompt slot revision mismatch")),
        }
        if existing.is_none() && rows.len() >= PROMPT_SLOT_COUNT_MAX {
            return Err(anyhow!("Prompt slot count exceeds limit"));
        }
        let mut total = content.len();
        for row in &rows {
            if row.get::<String, _>("slot_name") == name {
                continue;
            }
            let old = self.prompt_slot_from_row(row)?;
            let length = old["content"].as_str().unwrap().len();
            if length > PROMPT_SLOT_CONTENT_MAX {
                return Err(anyhow!("Prompt slot content exceeds limit"));
            }
            total = total
                .checked_add(length)
                .ok_or_else(|| anyhow!("Prompt slot content total exceeds limit"))?;
        }
        if total > PROMPT_SLOT_TOTAL_MAX {
            return Err(anyhow!("Prompt slot content total exceeds limit"));
        }
        let order = match order_index {
            Some(order) => order,
            None => match existing {
                Some(row) => row.get::<i64, _>("order_index"),
                None => rows
                    .iter()
                    .map(|row| row.get::<i64, _>("order_index"))
                    .max()
                    .unwrap_or(0)
                    .checked_add(10)
                    .ok_or_else(|| anyhow!("Prompt slot order exceeds limit"))?,
            },
        };
        if !(0..=1_000_000).contains(&order) {
            return Err(anyhow!("Invalid prompt slot order"));
        }
        let locked = lock
            .or_else(|| existing.map(|row| row.get::<i64, _>("locked") != 0))
            .unwrap_or(false);
        let mode = merge_mode
            .map(str::to_owned)
            .or_else(|| existing.map(|row| row.get::<String, _>("merge_mode")))
            .unwrap_or_else(|| "replace".to_owned());
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_secs() as i64;
        let sealed = self.seal_agent(&json!(content))?;
        let revision = expected_revision
            .checked_add(1)
            .ok_or_else(|| anyhow!("Invalid prompt slot revision"))?;
        if existing.is_some() {
            let changed = sqlx::query(
                "UPDATE agent_prompts SET order_index=?,lock=?,merge_mode=?,content=?,revision=?,updated_at=?
                 WHERE agent_id=? AND slot_name=? AND revision=?",
            )
            .bind(order).bind(locked as i64).bind(&mode).bind(sealed)
            .bind(revision).bind(now).bind(&self.agent_id).bind(name).bind(expected_revision)
            .execute(&mut *tx).await?.rows_affected();
            if changed != 1 {
                return Err(anyhow!("Prompt slot revision mismatch"));
            }
        } else {
            sqlx::query(
                "INSERT INTO agent_prompts(id,agent_id,slot_name,order_index,lock,merge_mode,content,revision,updated_at)
                 VALUES(?,?,?,?,?,?,?,?,?)",
            )
            .bind(format!("{}:{name}",self.agent_id)).bind(&self.agent_id).bind(name).bind(order).bind(locked as i64).bind(&mode).bind(sealed)
            .bind(revision).bind(now).execute(&mut *tx).await?;
        }
        let slot = json!({"slot_name":name,"order_index":order,"lock":locked,
            "merge_mode":mode,"content":content,"revision":revision,"updated_at":now});
        if let Some((key, hash)) = receipt {
            self.action_agent_receipt_write(
                &mut tx,
                key,
                hash,
                &json!({"status":"success","output":{"slot":slot}}),
            )
            .await?;
        }
        tx.commit().await?;
        Ok(slot)
    }
    /// Delete one prompt slot through the same revision-fenced path used by native actions.
    pub async fn delete_prompt_slot(&self, name: &str, expected_revision: i64) -> Result<bool> {
        self.delete_prompt_slot_receipted(name, expected_revision, None)
            .await
    }
    /// Delete only the expected slot revision and bind an optional action receipt to the same commit.
    pub(crate) async fn delete_prompt_slot_receipted(
        &self,
        name: &str,
        expected_revision: i64,
        receipt: Option<(&str, &str)>,
    ) -> Result<bool> {
        Self::validate_prompt_slot_name(name)?;
        if expected_revision <= 0 {
            return Err(anyhow!("Invalid prompt slot revision"));
        }
        let mut tx = self.agent_pool.begin().await?;
        sqlx::query("UPDATE agent_prompts SET revision=revision WHERE 0")
            .execute(&mut *tx)
            .await?;
        if let Some((key, hash)) = receipt {
            if let Some(record) = self.action_agent_receipt_tx(&mut tx, key).await? {
                if record["arguments_digest"] != hash {
                    return Err(anyhow!("Action receipt input conflict"));
                }
                return Ok(record["result"]["output"]["deleted"] == true);
            }
        }
        let actual: Option<i64> = sqlx::query_scalar(
            "SELECT revision FROM agent_prompts WHERE agent_id=? AND slot_name=?",
        )
        .bind(&self.agent_id)
        .bind(name)
        .fetch_optional(&mut *tx)
        .await?;
        match actual {
            None => return Err(anyhow!("Prompt slot not found")),
            Some(revision) if revision != expected_revision => {
                return Err(anyhow!("Prompt slot revision mismatch"));
            }
            Some(_) => {}
        }
        let changed = sqlx::query(
            "DELETE FROM agent_prompts WHERE agent_id=? AND slot_name=? AND revision=?",
        )
        .bind(&self.agent_id)
        .bind(name)
        .bind(expected_revision)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if changed != 1 {
            return Err(anyhow!("Prompt slot revision mismatch"));
        }
        if let Some((key, hash)) = receipt {
            self.action_agent_receipt_write(
                &mut tx,
                key,
                hash,
                &json!({"status":"success","output":{"deleted":true,"slot_name":name}}),
            )
            .await?;
        }
        tx.commit().await?;
        Ok(true)
    }
    /// Copy and verify the legacy single database into the split authorities once.
    async fn migrate_legacy(&self, root: &Path) -> Result<()> {
        webagent_storage::migration::migrate_legacy_split(root, self.planes(), self).await
    }
    /// Reconstruct canonical checkpoint plus eligible interactions under the context invalidation gate.
    pub async fn context(&self, sid: &str) -> Result<Vec<Value>> {
        // Checkpoint writers hold the exclusive side of this gate through commit
        // and cache invalidation, so a reader never combines two checkpoints.
        let _guard = self.context_gate.read().await;
        let session = self
            .get(&format!("session:{sid}"))
            .await?
            .ok_or_else(|| anyhow!("Session not found"))?;
        let through = session["checkpoint_through"].as_i64().unwrap_or(0);
        // A rewind may retain the same compaction cursor. Each process must reject its previous history cache.
        let history_revision = session["history_revision"].as_u64().unwrap_or(0);
        let cached = self.context_cache.lock().unwrap().get(
            &self.context_cache_key(sid),
            through,
            history_revision,
        );
        let (mut input, mut cursor) = match cached {
            Some(cached) => cached,
            None => {
                let record = self.get(&webagent_storage::checkpoint::key(sid)).await?;
                (
                    webagent_storage::checkpoint::input(&session, record.as_ref()),
                    through,
                )
            }
        };
        let rows = sqlx::query(
            // Compaction call/result rows are activity only, never model context.
            "SELECT seq,run_id,step,item FROM interactions WHERE session_id=? AND seq>? AND step NOT LIKE 'compaction:%' AND step NOT LIKE 'retry:%' AND step NOT LIKE 'preload:%' AND step NOT LIKE 'closing:%' AND step NOT LIKE 'usage:%' AND step NOT LIKE 'approval:%' ORDER BY seq",
        )
        .bind(sid)
        .bind(cursor)
        .fetch_all(&self.pool)
        .await?;
        for row in rows {
            cursor = row.get::<i64, _>("seq");
            if row.get::<String, _>("step") == "user" {
                let rid: String = row.get("run_id");
                if self
                    .get(&format!("message_meta:{rid}"))
                    .await?
                    .is_some_and(|meta| meta["context_eligible"] == false || meta["queued"] == true)
                {
                    continue;
                }
            }
            input.push(self.unseal(&row.get::<Vec<u8>, _>("item"))?);
        }
        self.context_cache.lock().unwrap().insert(
            self.context_cache_key(sid),
            through,
            history_revision,
            cursor,
            input.clone(),
        );
        Ok(input)
    }
    /// Read public messages and their maximum sequence from one consistent user transaction.
    pub async fn chat_snapshot(&self, sid: &str) -> Result<(Vec<Value>, i64)> {
        let mut tx = self.pool.begin().await?;
        let cursor = sqlx::query_scalar::<_, i64>(
            "SELECT COALESCE(MAX(seq),0) FROM chat WHERE session_id=?",
        )
        .bind(sid)
        .fetch_one(&mut *tx)
        .await?;
        let rows = sqlx::query("SELECT seq,id,run_id,role,content,created_at FROM chat WHERE session_id=? AND seq<=? ORDER BY seq")
            .bind(sid).bind(cursor).fetch_all(&mut *tx).await?;
        tx.commit().await?;
        Ok((self.chat_rows(&rows)?, cursor))
    }
    /// Messages after `since`, plus the newest `recent` whatever their sequence, for a client
    /// that already holds the rest; only those rows are decrypted.
    pub async fn chat_snapshot_since(
        &self,
        sid: &str,
        since: i64,
        recent: i64,
    ) -> Result<(Vec<Value>, i64)> {
        let mut tx = self.pool.begin().await?;
        let cursor = sqlx::query_scalar::<_, i64>(
            "SELECT COALESCE(MAX(seq),0) FROM chat WHERE session_id=?",
        )
        .bind(sid)
        .fetch_one(&mut *tx)
        .await?;
        let rows = sqlx::query(
            "SELECT seq,id,run_id,role,content,created_at FROM chat WHERE session_id=? AND seq<=? \
             AND (seq>? OR seq>=COALESCE((SELECT seq FROM chat WHERE session_id=? ORDER BY seq DESC \
             LIMIT 1 OFFSET ?),0)) ORDER BY seq",
        )
        .bind(sid)
        .bind(cursor)
        .bind(since)
        .bind(sid)
        .bind(recent.max(1) - 1)
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok((self.chat_rows(&rows)?, cursor))
    }
    /// The newest `limit` public messages below `before`, oldest first, and the chat's lowest
    /// sequence (0 when it has none), from one consistent transaction: an older page for a
    /// reader that holds the newer part. Only those rows are decrypted.
    pub async fn chat_snapshot_before(
        &self,
        sid: &str,
        before: i64,
        limit: i64,
    ) -> Result<(Vec<Value>, i64)> {
        let mut tx = self.pool.begin().await?;
        let first = sqlx::query_scalar::<_, i64>(
            "SELECT COALESCE(MIN(seq),0) FROM chat WHERE session_id=?",
        )
        .bind(sid)
        .fetch_one(&mut *tx)
        .await?;
        let mut rows = sqlx::query(
            "SELECT seq,id,run_id,role,content,created_at FROM chat WHERE session_id=? AND seq<? \
             ORDER BY seq DESC LIMIT ?",
        )
        .bind(sid)
        .bind(before)
        .bind(limit.max(1))
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        rows.reverse();
        Ok((self.chat_rows(&rows)?, first))
    }
    /// The chat's lowest public message sequence, 0 when it has none.
    pub async fn chat_first_seq(&self, sid: &str) -> Result<i64> {
        Ok(
            sqlx::query_scalar::<_, i64>(
                "SELECT COALESCE(MIN(seq),0) FROM chat WHERE session_id=?",
            )
            .bind(sid)
            .fetch_one(&self.pool)
            .await?,
        )
    }
    fn chat_rows(&self, rows: &[sqlx::sqlite::SqliteRow]) -> Result<Vec<Value>> {
        rows.iter()
            .map(|row| {
                Ok(json!({
                    "seq":row.get::<i64,_>("seq"),"id":row.get::<String,_>("id"),
                    "run_id":row.get::<String,_>("run_id"),"role":row.get::<String,_>("role"),
                    "content":self.unseal(&row.get::<Vec<u8>,_>("content"))?,
                    "created_at":row.get::<i64,_>("created_at")
                }))
            })
            .collect()
    }
    /// Read bounded identity and public-chat counts without exposing private recovery input.
    pub async fn session_summary(&self, sid: &str) -> Result<Value> {
        let mut tx = self.pool.begin().await?;
        let row = sqlx::query("SELECT value FROM docs WHERE key=?")
            .bind(format!("session:{sid}"))
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| anyhow!("Session not found"))?;
        let counts = sqlx::query(
            "SELECT COUNT(*) AS total, COALESCE(MAX(seq),0) AS cursor FROM chat WHERE session_id=?",
        )
        .bind(sid)
        .fetch_one(&mut *tx)
        .await?;
        tx.commit().await?;
        let session = self.unseal(&row.get::<Vec<u8>, _>("value"))?;
        Ok(json!({
            "id": sid,
            "title": session["title"],
            "created_at": session["created_at"],
            "chat_count": counts.get::<i64, _>("total"),
            "chat_cursor": counts.get::<i64, _>("cursor"),
        }))
    }
    /// Page a known session public messages with validated bounds and a stable sequence cursor.
    pub async fn chat_page(&self, sid: &str, after_seq: i64, limit: i64) -> Result<Value> {
        if after_seq < 0 || !(1..=50).contains(&limit) {
            return Err(anyhow!("Invalid chat page bounds"));
        }
        if self.get(&format!("session:{sid}")).await?.is_none() {
            return Err(anyhow!("Session not found"));
        }
        let rows = sqlx::query(
            "SELECT seq,id,run_id,role,content,created_at FROM chat WHERE session_id=? AND seq>? ORDER BY seq LIMIT ?",
        )
        .bind(sid).bind(after_seq).bind(limit + 1)
        .fetch_all(&self.pool).await?;
        let has_more = rows.len() > limit as usize;
        let mut messages = Vec::with_capacity(rows.len().min(limit as usize));
        let mut next_seq = after_seq;
        for row in rows.into_iter().take(limit as usize) {
            next_seq = row.get::<i64, _>("seq");
            messages.push(json!({
                "seq": next_seq,
                "id": row.get::<String, _>("id"),
                "run_id": row.get::<String, _>("run_id"),
                "role": row.get::<String, _>("role"),
                "content": self.unseal(&row.get::<Vec<u8>, _>("content"))?,
                "created_at": row.get::<i64, _>("created_at"),
            }));
        }
        Ok(json!({"messages": messages, "next_seq": next_seq, "has_more": has_more}))
    }
    /// Project bounded recent run status for one session without pending arguments or provider state.
    pub async fn run_summaries(&self, sid: &str, limit: i64) -> Result<Vec<Value>> {
        if !(1..=50).contains(&limit) {
            return Err(anyhow!("Invalid run summary limit"));
        }
        if self.get(&format!("session:{sid}")).await?.is_none() {
            return Err(anyhow!("Session not found"));
        }
        let rows = sqlx::query(
            "SELECT r.id,r.status,r.updated_at,d.value FROM run_index r JOIN docs d ON d.key='run_view:'||r.id WHERE r.session_id=? ORDER BY r.updated_at DESC,r.id DESC LIMIT ?",
        )
        .bind(sid).bind(limit).fetch_all(&self.pool).await?;
        rows.iter()
            .map(|row| {
                let view = self.unseal(&row.get::<Vec<u8>, _>("value"))?;
                Ok(json!({
                    "id": row.get::<String, _>("id"),
                    // A parked run's index status hides its real one from busy checks.
                    "status": if row.get::<String, _>("status") == "parked" { view["status"].clone() } else { json!(row.get::<String, _>("status")) },
                    "error": view["error"],
                    "uncertain": view["uncertain"],
                    "turns": view["turns"],
                    "updated_at": row.get::<i64, _>("updated_at"),
                }))
            })
            .collect()
    }
    /// Read the next bounded public-chat delta after a caller sequence cursor.
    pub async fn chat_events(&self, sid: &str, after: i64) -> Result<Vec<Value>> {
        let rows = sqlx::query("SELECT seq,id,run_id,role,content,created_at FROM chat WHERE session_id=? AND seq>? ORDER BY seq LIMIT 200")
            .bind(sid).bind(after).fetch_all(&self.pool).await?;
        rows.iter()
            .map(|row| {
                Ok(json!({
                    "seq":row.get::<i64,_>("seq"),"id":row.get::<String,_>("id"),
                    "run_id":row.get::<String,_>("run_id"),"role":row.get::<String,_>("role"),
                    "content":self.unseal(&row.get::<Vec<u8>,_>("content"))?,
                    "created_at":row.get::<i64,_>("created_at")
                }))
            })
            .collect()
    }
    /// Insert a private context item once and bind its public activity anchor in the caller transaction.
    pub(crate) async fn insert_interaction(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        sid: &str,
        run_id: &str,
        step: &str,
        item: &Value,
    ) -> Result<()> {
        let inserted = sqlx::query("INSERT OR IGNORE INTO interactions(session_id,run_id,step,item,created_at) VALUES(?,?,?,?,strftime('%s','now'))")
            .bind(sid).bind(run_id).bind(step).bind(self.encode_user_record(item)?)
            .execute(&mut **tx).await?.rows_affected();
        if inserted == 0 {
            return Ok(());
        }
        // ACTIVITY-BOUNDARY: immutable public anchor, atomic with the private item.
        // Never infer same-second promotion ordering from timestamps.
        sqlx::query("INSERT OR IGNORE INTO activity_boundaries(interaction_seq,boundary_item_id) SELECT i.seq,c.id FROM interactions i JOIN chat c ON c.seq=(SELECT MAX(seq) FROM chat WHERE session_id=?) WHERE i.run_id=? AND i.step=?")
            .bind(sid).bind(run_id).bind(step).execute(&mut **tx).await?;
        Ok(())
    }
    /// Publish one user/final assistant bubble and its context boundary, activity and notification atomically.
    async fn insert_chat(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        sid: &str,
        run_id: &str,
        role: &str,
        content: &Value,
    ) -> Result<()> {
        let id = format!("{role}:{run_id}");
        if role == "assistant" {
            // A kept closing message the final reply repeats (nearly) word for word shows once.
            let newest = sqlx::query_as::<_, (String, Vec<u8>)>(
                "SELECT id,content FROM chat WHERE session_id=? AND role!='notice' ORDER BY seq DESC LIMIT 1",
            )
            .bind(sid)
            .fetch_optional(&mut **tx)
            .await?;
            if let Some((kept, raw)) = newest {
                if kept.starts_with(&format!("working:{run_id}:"))
                    && kept.contains(":kept:")
                    && near_duplicate(
                        &self.unseal(&raw)?,
                        content,
                        webagent_engine::gates::repeat_similarity(),
                    )
                {
                    self.remove_chat_row(tx, sid, &kept).await?;
                }
            }
        }
        let terminal = if role == "assistant" {
            Some(run_id)
        } else {
            None
        };
        let inserted = sqlx::query("INSERT OR IGNORE INTO chat(id,session_id,run_id,role,content,created_at,terminal_run_id) VALUES(?,?,?,?,?,strftime('%s','now'),?)")
            .bind(&id).bind(sid).bind(run_id).bind(role)
            .bind(self.encode_user_record(content)?).bind(terminal).execute(&mut **tx).await?;
        if inserted.rows_affected() > 0 {
            sqlx::query("INSERT INTO chat_context_boundaries(message_id,through_seq) SELECT ?,COALESCE(MAX(seq),0) FROM interactions WHERE session_id=?")
                .bind(&id).bind(sid).execute(&mut **tx).await?;
            self.touch_session_activity(tx, sid).await?;
            if role == "user" {
                self.stage_notification(
                    tx,
                    &format!("message:{run_id}"),
                    "message.received",
                    sid,
                    Some(run_id),
                    None,
                )
                .await?;
            }
        }
        Ok(())
    }
    /// Publish a bounded nonterminal bubble once; reject reuse of its stable ID with different text.
    async fn insert_working_message(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        sid: &str,
        rid: &str,
        message_id: &str,
        text: &str,
    ) -> Result<()> {
        // Working rows have no terminal_run_id. Their stable IDs make a
        // recovered model response or private control safe to replay.
        if !message_id.starts_with(&format!("working:{rid}:"))
            || message_id.len() > 256
            || text.trim().is_empty()
            || text.len() > 16384
        {
            return Err(anyhow!("Invalid working message"));
        }
        let existing = sqlx::query_scalar::<_, Vec<u8>>("SELECT content FROM chat WHERE id=?")
            .bind(message_id)
            .fetch_optional(&mut **tx)
            .await?;
        if let Some(raw) = existing {
            if self.unseal(&raw)? != json!(text) {
                return Err(anyhow!("Working message ID conflicts with existing text"));
            }
        } else {
            sqlx::query("INSERT INTO chat(id,session_id,run_id,role,content,created_at,terminal_run_id) VALUES(?,?,?,?,?,strftime('%s','now'),NULL)")
                .bind(message_id).bind(sid).bind(rid).bind("assistant")
                .bind(self.encode_user_record(&json!(text))?).execute(&mut **tx).await?;
            sqlx::query("INSERT INTO chat_context_boundaries(message_id,through_seq) SELECT ?,COALESCE(MAX(seq),0) FROM interactions WHERE session_id=?")
                .bind(message_id).bind(sid).execute(&mut **tx).await?;
            self.touch_session_activity(tx, sid).await?;
        }
        Ok(())
    }
    /// Delete a run's open live message: its `live:<run>:` row while it is still the newest
    /// non-notice chat row. A later user or published message closes the slot, so the row
    /// it froze stays in the transcript.
    async fn drop_live_message(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        sid: &str,
        rid: &str,
    ) -> Result<()> {
        let newest = sqlx::query_scalar::<_, String>(
            "SELECT id FROM chat WHERE session_id=? AND role!='notice' ORDER BY seq DESC LIMIT 1",
        )
        .bind(sid)
        .fetch_optional(&mut **tx)
        .await?;
        if let Some(id) = newest.filter(|id| id.starts_with(&format!("live:{rid}:"))) {
            self.remove_chat_row(tx, sid, &id).await?;
        }
        Ok(())
    }
    /// Delete a public row; activity anchored to it moves to the row before it, so its group
    /// still shows above whatever follows. With no earlier row it falls back to the run.
    async fn remove_chat_row(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        sid: &str,
        id: &str,
    ) -> Result<()> {
        let previous = sqlx::query_scalar::<_, String>(
            "SELECT id FROM chat WHERE session_id=? AND seq<(SELECT seq FROM chat WHERE id=?) ORDER BY seq DESC LIMIT 1",
        )
        .bind(sid)
        .bind(id)
        .fetch_optional(&mut **tx)
        .await?;
        match previous {
            Some(previous) => {
                sqlx::query(
                    "UPDATE activity_boundaries SET boundary_item_id=? WHERE boundary_item_id=?",
                )
                .bind(previous)
                .bind(id)
                .execute(&mut **tx)
                .await?;
            }
            None => {
                sqlx::query("DELETE FROM activity_boundaries WHERE boundary_item_id=?")
                    .bind(id)
                    .execute(&mut **tx)
                    .await?;
            }
        }
        // Moved anchors and shown messages change group counts: stored summaries rebuild lazily.
        for table in ["activity_summaries", "activity_summary_marks"] {
            sqlx::query(&format!("DELETE FROM {table} WHERE session_id=?"))
                .bind(sid)
                .execute(&mut **tx)
                .await?;
        }
        sqlx::query("DELETE FROM chat_context_boundaries WHERE message_id=?")
            .bind(id)
            .execute(&mut **tx)
            .await?;
        sqlx::query("DELETE FROM chat WHERE id=?")
            .bind(id)
            .execute(&mut **tx)
            .await?;

        Ok(())
    }
    /// Publish the run's open live message: it becomes a working row that later messages,
    /// the terminal reply included, appear below instead of replacing. The new row id
    /// `working:<run>:<turn>:kept:echo:<ordinal>` still names its model step.
    async fn keep_live_message(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        sid: &str,
        rid: &str,
    ) -> Result<()> {
        let newest = sqlx::query_as::<_, (String, Vec<u8>)>(
            "SELECT id,content FROM chat WHERE session_id=? AND role!='notice' ORDER BY seq DESC LIMIT 1",
        )
        .bind(sid)
        .fetch_optional(&mut **tx)
        .await?;
        let Some((id, raw)) = newest else {
            return Ok(());
        };
        let Some(step) = id.strip_prefix(&format!("live:{rid}:")) else {
            return Ok(());
        };
        let Some((turn, ordinal)) = step.split_once(':') else {
            return Err(anyhow!("Invalid live message"));
        };
        let text = self.unseal(&raw)?;
        let text = text
            .as_str()
            .ok_or_else(|| anyhow!("Live message has no text"))?;
        self.drop_live_message(tx, sid, rid).await?;
        self.insert_working_message(
            tx,
            sid,
            rid,
            &format!("working:{rid}:{turn}:kept:echo:{ordinal}"),
            text,
        )
        .await
    }
    /// Show a run's latest unpublished message as a new row that replaces its open live
    /// message. A new sequence number lets streaming clients see the replacement.
    async fn replace_live_message(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        sid: &str,
        rid: &str,
        message_id: &str,
        text: &str,
    ) -> Result<()> {
        if !message_id.starts_with(&format!("live:{rid}:"))
            || message_id.len() > 256
            || text.trim().is_empty()
            || text.len() > 16384
        {
            return Err(anyhow!("Invalid live message"));
        }
        // A replayed model step finds its row already present (or already replaced).
        let seen = sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM chat WHERE id=?")
            .bind(message_id)
            .fetch_one(&mut **tx)
            .await?;
        if seen > 0 {
            return Ok(());
        }
        self.drop_live_message(tx, sid, rid).await?;
        sqlx::query("INSERT INTO chat(id,session_id,run_id,role,content,created_at,terminal_run_id) VALUES(?,?,?,'assistant',?,strftime('%s','now'),NULL)")
            .bind(message_id).bind(sid).bind(rid)
            .bind(self.encode_user_record(&json!(text))?).execute(&mut **tx).await?;
        sqlx::query("INSERT INTO chat_context_boundaries(message_id,through_seq) SELECT ?,COALESCE(MAX(seq),0) FROM interactions WHERE session_id=?")
            .bind(message_id).bind(sid).execute(&mut **tx).await?;
        self.touch_session_activity(tx, sid).await?;
        Ok(())
    }
    /// Write a document; run documents also update the run index in the same
    /// transaction. Every other key goes through `StoreCore::put`.
    pub async fn put(&self, key: &str, value: &Value) -> Result<()> {
        if !key.starts_with("run:") {
            return self.core.put(key, value).await;
        }
        self.validate_agent_doc_key(key)?;
        let mut tx = self.pool_for(key).begin().await?;
        let sid = value["session_id"]
            .as_str()
            .ok_or_else(|| anyhow!("Run has no session"))?;
        self.require_active_session(&mut tx, sid).await?;
        self.write_document(&mut tx, key, value).await?;
        self.index_run(&mut tx, value).await?;
        tx.commit().await?;
        self.invalidate_document(key);
        Ok(())
    }
    /// Update run lookup, redacted view and usage deltas in the same checkpoint transaction.
    async fn index_run(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        run: &Value,
    ) -> Result<()> {
        self.engine_repository().index_run(tx, run).await
    }
    /// List bounded nonterminal run views in admission order for scheduler recovery.
    pub async fn active_runs(&self) -> Result<Vec<Value>> {
        self.engine_repository().active_runs().await
    }
    /// Session `sid`'s nonterminal run views in admission order, read through the session
    /// index: other conversations' runs are not decrypted and cannot crowd this one out.
    pub async fn active_runs_for(&self, sid: &str) -> Result<Vec<Value>> {
        self.engine_repository().active_runs_for(sid).await
    }
    /// [`Self::active_runs`]'s length and whether `sid` has any unfinished run, without
    /// decrypting.
    pub async fn active_runs_window(&self, sid: &str) -> Result<(usize, bool)> {
        self.engine_repository().active_runs_window(sid).await
    }
    /// List bounded recent session runs or application-wide failures using redacted stored views.
    pub async fn recent_runs(&self, sid: Option<&str>) -> Result<Vec<Value>> {
        self.engine_repository().recent_runs(sid).await
    }
    /// The session's newest run view (redacted stored view), or `None`.
    pub async fn newest_run_view(&self, sid: &str) -> Result<Option<Value>> {
        self.engine_repository().newest_run_view(sid).await
    }
    /// This database copy's run-change value and clock; `None` before the change tables exist.
    pub async fn run_clock(&self) -> Result<Option<(String, i64)>> {
        self.engine_repository().run_clock().await
    }
    /// The session's newest 100 run ids and the views of only those written after `after`.
    pub async fn changed_runs(
        &self,
        sid: &str,
        after: i64,
    ) -> Result<Option<webagent_engine::repository::ChangedRuns>> {
        self.engine_repository().changed_runs(sid, after).await
    }
    /// Stored run views carrying a run-health record (newest first, bounded) for a session's
    /// conversation tree, or for all of this user's runs.
    pub async fn issue_views(&self, session: Option<&str>, since: i64) -> Result<Vec<Value>> {
        self.engine_repository()
            .health_views(session, since, 500)
            .await
    }
    /// Grouped run-health issues (counts, kinds, tool names and templates only), with the
    /// agent notes recorded for the same session tree. Resolved groups are hidden unless
    /// `include_resolved` is set.
    pub async fn issues(&self, session: Option<&str>, since: i64) -> Result<Value> {
        self.issues_scoped(session, since, false).await
    }

    /// The issues view for one session tree, with its resolutions applied.
    pub async fn issues_scoped(
        &self,
        session: Option<&str>,
        since: i64,
        include_resolved: bool,
    ) -> Result<Value> {
        let mut view =
            webagent_engine::runtime::health::aggregate(&self.issue_views(session, since).await?);
        view["notes"] = json!(self.review_notes(session, None).await.unwrap_or_default());
        view["agent_issues"] = json!(self.agent_issues(session, None).await.unwrap_or_default());
        self.annotate_resolutions(&mut view, session, None, include_resolved)
            .await?;
        Ok(view)
    }
    /// The whole shared review log, or one account's part of it: what an administrator
    /// reviews. Same shape as a session's issues view, so a caller needs one reader.
    pub async fn issues_all(
        &self,
        user: Option<&str>,
        since: i64,
        include_resolved: bool,
    ) -> Result<Value> {
        let views = self.review_issue_views(None, user, since, 2000).await?;
        let mut view = webagent_engine::runtime::health::aggregate(&views);
        view["notes"] = json!(self.review_notes(None, user).await.unwrap_or_default());
        view["agent_issues"] = json!(self.agent_issues(None, user).await.unwrap_or_default());
        self.annotate_resolutions(&mut view, None, user, include_resolved)
            .await?;
        Ok(view)
    }

    /// Append an encoded event to the application or user plane selected by session identity.
    pub async fn event(&self, sid: &str, kind: &str, payload: &Value) -> Result<()> {
        let destination = if sid.is_empty() {
            &self.app_pool
        } else {
            &self.pool
        };
        docs::append_event(
            destination,
            sid,
            kind,
            &self.encode_for_pool(destination, payload)?,
        )
        .await
    }
    // Save one checkpoint only if the caller still has the revision and, for
    // loop execution, the live lease it read. The override below is reserved
    // for deliberate recovery or access shutdown and still checks revision.
    pub async fn save_run(&self, run: &mut Value, kind: &str, payload: &Value) -> Result<()> {
        self.engine_repository().save_run(run, kind, payload).await
    }
    /// Allow deliberate terminal shutdown without planner availability while preserving revision fences and failed staging.
    pub async fn save_run_override(
        &self,
        run: &mut Value,
        kind: &str,
        payload: &Value,
    ) -> Result<()> {
        self.engine_repository()
            .save_run_override(run, kind, payload)
            .await
    }
    // Take temporary ownership of queued work in one transaction. A new
    // generation, lease epoch, and revision fence out a previous loop worker.
    #[cfg(test)]
    pub async fn claim_run(&self, run: &mut Value, owner: &str, generation: &str) -> Result<bool> {
        self.engine_repository()
            .claim_run(run, owner, generation)
            .await
    }
    #[cfg(test)]
    /// Reserve the SQLite writer before checking ownership so queue commits cannot stale the renewal snapshot.
    pub async fn renew_run_lease(
        &self,
        rid: &str,
        generation: &str,
        owner: &str,
        epoch: i64,
    ) -> Result<bool> {
        self.engine_repository()
            .renew_run_lease(rid, generation, owner, epoch)
            .await
    }
    /// Join or renew this loop's member row; `false` while a live loop runs with another count.
    pub async fn beat_loop_member(
        &self,
        member: webagent_engine::partition::Member,
        owner: &str,
        state: webagent_engine::partition::MemberState,
    ) -> Result<bool> {
        let joined = self
            .engine_repository()
            .beat_loop_member(member, owner, state)
            .await?;
        // A starting member records the storage values it runs with, for the administrator's
        // Capacity answer (the API cannot see another process's). Best effort: a failure only
        // leaves that report empty.
        if joined && state == webagent_engine::partition::MemberState::Starting {
            let written = sqlx::query("UPDATE loop_members SET settings=? WHERE idx=? AND owner=?")
                .bind(webagent_storage::pool::in_force().to_string())
                .bind(member.index)
                .bind(owner)
                .execute(&self.app_pool)
                .await;
            if let Err(error) = written {
                tracing::warn!(%error, "Loop member storage values not recorded");
            }
        }
        Ok(joined)
    }
    /// SLOT-COUNTERS: record this loop process's slot counters in its member row (the loop's
    /// serving heartbeat runs in the engine and does not pass through this Store, so
    /// `serve_loop` calls this on its own timer). Writes only its own row (index and owner).
    pub async fn record_loop_counters(
        &self,
        member: webagent_engine::partition::Member,
        owner: &str,
    ) -> Result<()> {
        // LOOP-CPU step counters ride in the same row, as `steps` (no extra statement).
        let mut counters = webagent_storage::pool::counters();
        // KEPT-COPIES: the limits this process's cache keeps to, beside its counters.
        let (budget, record_limit) = self.kept_copy_limits();
        counters["kept_copies"]["budget_bytes"] = json!(budget);
        counters["kept_copies"]["record_limit_bytes"] = json!(record_limit);
        counters["steps"] = webagent_engine::runtime::step_counters::snapshot();
        // HELD-WRITE timer setting and counts (diagnostics; all zero while it is off).
        counters["held_writes"] = webagent_engine::runtime::held_write::snapshot();
        // P1: fallback full visits of accounts found idle, and the work they found anyway.
        counters["dispatch_work"] = webagent_engine::runtime::scheduler::dispatch_work_snapshot();
        // LONG-RUN S1: this loop's exclusive gate holds by call site (claim, step top, dispatch,
        // tool authorization, ...): counts and microseconds only, the 40 with the most wait,
        // read here when the row is written (the gate already records them; no new lock).
        let mut sites = webagent_gate::sites();
        sites.sort_by_key(|site| std::cmp::Reverse(site.2.wait_us));
        counters["gate_sites"] = sites
            .into_iter()
            .take(40)
            .map(|(file, line, counts)| {
                json!({"site": format!("{file}:{line}"), "count": counts.count,
                    "wait_us": counts.wait_us, "max_wait_us": counts.max_wait_us,
                    "hold_us": counts.hold_us, "max_hold_us": counts.max_hold_us})
            })
            .collect();
        // MEMORY-BOUND: this loop container's memory and this process's allocator figures (read
        // at most once a minute: they take each arena's lock), for the Capacity page and the
        // API's memory watch, which judges only a row younger than a minute.
        counters["memory"] = tokio::task::spawn_blocking(|| {
            webagent_system::memory::report(
                webagent_system::memory::container(),
                webagent_system::memory::allocator_every(std::time::Duration::from_secs(60)),
                crate::now(),
            )
        })
        .await
        .unwrap_or(Value::Null);
        sqlx::query("UPDATE loop_members SET counters=? WHERE idx=? AND owner=?")
            .bind(counters.to_string())
            .bind(member.index)
            .bind(owner)
            .execute(&self.app_pool)
            .await?;
        Ok(())
    }
    /// The loop count when every loop of it is live (readiness), else `None`.
    pub async fn loops_ready(&self) -> Result<Option<u32>> {
        self.engine_repository().loops_ready().await
    }
    /// Remove this loop's member row at the end of its drain.
    pub async fn leave_loop_members(
        &self,
        member: webagent_engine::partition::Member,
        owner: &str,
    ) -> Result<()> {
        self.engine_repository()
            .leave_loop_members(member, owner)
            .await
    }
    // Validate and mark accepted commands as seen. The queued run remains the
    // authority for execution, so acknowledging a command does not erase work.
    #[cfg(test)]
    pub async fn acknowledge_loop_commands(&self) -> Result<usize> {
        self.engine_repository().acknowledge_loop_commands().await
    }
    #[cfg(test)]
    /// Read a bounded authenticated session-event delta after a sequence cursor.
    pub async fn events(&self, sid: &str, after: i64) -> Result<Vec<Value>> {
        docs::session_events(&self.pool, sid, after)
            .await?
            .into_iter()
            .map(|(seq, kind, payload)| {
                Ok(json!({"seq":seq,"kind":kind,"payload":self.unseal(&payload)?}))
            })
            .collect()
    }
    // Save related documents and their event together. For message admission,
    // this includes the queued run and retry receipt: either all exist or none do.
    pub async fn atomic_docs_event(
        &self,
        docs: Vec<(String, Value)>,
        sid: &str,
        kind: &str,
        payload: &Value,
    ) -> Result<()> {
        self.atomic_admission(docs, sid, kind, payload, None, false)
            .await
    }
    /// Save related documents when deliberately reviving a finished run: the terminal fence
    /// is lifted, while revision, generation and lease fences still apply.
    pub async fn atomic_docs_event_override(
        &self,
        docs: Vec<(String, Value)>,
        sid: &str,
        kind: &str,
        payload: &Value,
    ) -> Result<()> {
        self.atomic_admission(docs, sid, kind, payload, None, true)
            .await
    }
    /// Admit only supported first-message events with newly prepared session records in the same transaction.
    pub async fn atomic_first_message(
        &self,
        docs: Vec<(String, Value)>,
        sid: &str,
        kind: &str,
        payload: &Value,
        created: &Value,
    ) -> Result<()> {
        if !matches!(kind, "message" | "manager_submission" | "human_message") || sid.is_empty() {
            return Err(anyhow!("Invalid first-message admission"));
        }
        self.atomic_admission(docs, sid, kind, payload, Some(created), false)
            .await
    }
    /// Commit related admission documents, public/private messages and loop commands without crossing authority planes.
    async fn atomic_admission(
        &self,
        mut docs: Vec<(String, Value)>,
        sid: &str,
        kind: &str,
        payload: &Value,
        created: Option<&Value>,
        override_fence: bool,
    ) -> Result<()> {
        if matches!(kind, "message" | "manager_submission") && payload["role"] == "user" {
            if let Some((_, run)) = docs.iter().find(|(key, _)| key.starts_with("run:")) {
                self.reserve_requester_run(run).await?;
            } else if let Some((_, review)) = docs
                .iter()
                .find(|(key, _)| key.starts_with("manager_review:"))
            {
                self.reserve_requester_run(&review["run"]).await?;
            }
        }
        let destination = if sid.is_empty() {
            &self.app_pool
        } else {
            &self.pool
        };
        if docs
            .iter()
            .any(|(key, _)| !std::ptr::eq(self.pool_for(key), destination))
        {
            return Err(anyhow!("Atomic documents cross storage authorities"));
        }
        let mut touched = docs.iter().map(|(key, _)| key.clone()).collect::<Vec<_>>();
        if kind == "message" && payload["role"] == "user" {
            touched.push(format!("session:{sid}"));
        }
        let touches_session = touched.iter().any(|key| key.starts_with("session:"));
        let _context_guard = if touches_session {
            Some(self.context_gate.write().await)
        } else {
            None
        };
        // Write lock first, as the loop's command acknowledgement does, so concurrent admissions
        // wait for busy_timeout instead of failing their deferred read-to-write upgrade.
        let mut tx = destination.begin_with("BEGIN IMMEDIATE").await?;
        if let Some(created) = created {
            let exists: i64 = sqlx::query_scalar("SELECT count(*) FROM docs WHERE key=?")
                .bind(format!("session:{sid}"))
                .fetch_one(&mut *tx)
                .await?;
            if exists != 0 {
                return Err(anyhow!("Session identifier already exists"));
            }
            // Write only the newly prepared session/mode before message guards.
            // Rollback also removes these records and both notification stages.
            for prefix in ["session", "session_mode"] {
                let name = format!("{prefix}:{sid}");
                let position = docs
                    .iter()
                    .position(|(key, _)| key == &name)
                    .ok_or_else(|| anyhow!("First-message session records missing"))?;
                let (name, value) = docs.remove(position);
                self.write_document(&mut tx, &name, &value).await?;
            }
            self.stage_notification(
                &mut tx,
                &format!("created:{sid}"),
                "session.created",
                sid,
                None,
                None,
            )
            .await?;
            sqlx::query(
                "INSERT INTO events(session_id,kind,payload) VALUES(?,'session_created',?)",
            )
            .bind(sid)
            .bind(self.encode_user_record(created)?)
            .execute(&mut *tx)
            .await?;
        }
        if matches!(kind, "message" | "manager_submission") && payload["role"] == "user" {
            sqlx::query("UPDATE docs SET key=key WHERE key=?")
                .bind(format!("session:{sid}"))
                .execute(&mut *tx)
                .await?;
            self.require_active_session(&mut tx, sid).await?;
            let existing:i64=sqlx::query_scalar("SELECT COUNT(*) FROM run_index WHERE session_id=? AND id!=? AND status NOT IN ('completed','cancelled','failed','parked')")
                .bind(sid).bind(payload["run_id"].as_str().unwrap_or("")).fetch_one(&mut *tx).await?;
            if existing > 0 {
                return Err(anyhow!("Session already has an active run"));
            }
            let pending: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM docs WHERE key=?")
                .bind(format!("manager_pending:{sid}"))
                .fetch_one(&mut *tx)
                .await?;
            if pending != 0 {
                return Err(anyhow!("Resolve the pending message review first"));
            }
        }
        for (_, run) in docs.iter().filter(|(key, _)| key.starts_with("run:")) {
            if !matches!(
                run["status"].as_str(),
                Some("completed" | "cancelled" | "failed")
            ) {
                self.require_active_session(
                    &mut tx,
                    run["session_id"]
                        .as_str()
                        .ok_or_else(|| anyhow!("Run has no session"))?,
                )
                .await?;
            }
        }
        if let Some((_, run)) = docs.iter_mut().find(|(key, _)| key.starts_with("run:")) {
            let rid = run["id"]
                .as_str()
                .ok_or_else(|| anyhow!("Run has no id"))?
                .to_owned();
            let expected = run["run_revision"].as_u64().unwrap_or(0);
            if let Some(raw) =
                sqlx::query_scalar::<_, Vec<u8>>("SELECT value FROM docs WHERE key=?")
                    .bind(format!("run:{rid}"))
                    .fetch_optional(&mut *tx)
                    .await?
            {
                let previous = self.decode_document(&mut tx, &raw).await?;
                if previous["history_removed"] == true {
                    return Err(anyhow!("Run removed by Undo"));
                }
                if previous["generation"] != run["generation"]
                    || previous["lease_epoch"] != run["lease_epoch"]
                    || previous["run_revision"].as_u64().unwrap_or(0) != expected
                    || (!override_fence
                        && matches!(
                            previous["status"].as_str(),
                            Some("completed" | "cancelled" | "failed")
                        )
                        && previous != *run)
                {
                    return Err(anyhow!("Run fence rejected stale command"));
                }
            } else if expected != 0 {
                return Err(anyhow!("Run revision missing"));
            }
            run["run_revision"] = json!(expected + 1);
        }
        let command_id = docs
            .iter()
            .find(|(key, _)| key.starts_with("receipt:"))
            .map(|(key, _)| key.clone());
        for (key, value) in docs {
            self.write_document(&mut tx, &key, &value).await?;
            if key.starts_with("run:") {
                self.index_run(&mut tx, &value).await?;
                self.stage_run_notification(&mut tx, &value).await?;
                self.stage_session_notice(&mut tx, &value).await?;
            }
        }
        if matches!(kind, "message" | "manager_submission" | "human_message")
            && payload["role"] == "user"
        {
            let run_id = payload["run_id"]
                .as_str()
                .ok_or_else(|| anyhow!("User message has no run ID"))?;
            let text = payload["content"]
                .as_str()
                .ok_or_else(|| anyhow!("User message has no content"))?;
            if payload["module_silent"] != true {
                self.insert_chat(&mut tx, sid, run_id, "user", &json!(text))
                    .await?;
            }
            // Every user request (a silent automation's trigger too) gets a task gate label.
            self.record_message_request(&mut tx, sid, &format!("user:{run_id}"), text)
                .await?;
            self.write_document(&mut tx,&format!("message_meta:{run_id}"),
                &json!({"author_id":payload["author_id"].as_str().unwrap_or(self.current_user_id()),"context_eligible":kind=="message","queued":false})).await?;
            if kind == "message" {
                self.begin_session_naming(&mut tx, sid, run_id, payload)
                    .await?;
            }
            // Chat shows the author's message; model context also includes
            // the validated attachment text, committed in this same transaction.
            let context_content = payload["context_content"].as_str().unwrap_or(text);
            if kind == "message" {
                self.insert_interaction(
                    &mut tx,
                    sid,
                    run_id,
                    "user",
                    &json!({"role":"user","content":context_content}),
                )
                .await?;
            }
        }
        if kind == "session_created" {
            self.stage_notification(
                &mut tx,
                &format!("created:{sid}"),
                "session.created",
                sid,
                None,
                None,
            )
            .await?;
        }
        if kind != "message" {
            // A progress update names its run so the log keeps only the newest per run.
            sqlx::query("INSERT INTO events(session_id,kind,payload,run_id) VALUES(?,?,?,?)")
                .bind(sid)
                .bind(kind)
                .bind(self.encode_for_pool(destination, payload)?)
                .bind(
                    (kind == "run_status")
                        .then(|| {
                            payload["run_id"]
                                .as_str()
                                .or_else(|| payload["id"].as_str())
                        })
                        .flatten(),
                )
                .execute(&mut *tx)
                .await?;
        }
        if !sid.is_empty() && (kind == "message" || kind == "run_status") {
            let run_id = payload["run_id"]
                .as_str()
                .or_else(|| payload["id"].as_str())
                .ok_or_else(|| anyhow!("Run command has no id"))?;
            let command_id = command_id.unwrap_or_else(|| format!("{kind}:{run_id}"));
            sqlx::query("INSERT INTO loop_commands(command_id,run_id,schema_version,kind,payload,created_at) VALUES(?,?,1,?,?,strftime('%s','now'))")
                .bind(command_id).bind(run_id).bind(kind)
                .bind(self.encode_user_record(&json!({"schema_version":1,"run_id":run_id,
                    "kind":kind,"status":payload["status"]}))?)
                .execute(&mut *tx).await?;
            sqlx::query("INSERT INTO loop_events(run_id,schema_version,kind,payload,created_at) VALUES(?,1,?,?,strftime('%s','now'))")
                .bind(run_id).bind(kind).bind(self.encode_user_record(&json!({"schema_version":1,
                    "run_id":run_id,"kind":kind}))?).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        if touches_session {
            let mut context_cache = self.context_cache.lock().unwrap();
            for key in &touched {
                if let Some(sid) = key.strip_prefix("session:") {
                    context_cache.invalidate(&self.context_cache_key(sid));
                }
            }
        }
        Ok(())
    }
}
#[path = "../../crates/modules/manager/host/repository.rs"]
mod message_admission;
#[cfg(test)]
mod tests {
    /// Verify only the fixed administrator profiles retain worker-readable directory and database modes after reopen.
    #[tokio::test]
    async fn only_fixed_admin_profiles_keep_worker_permissions_on_reopen() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().unwrap();
        for (relative, directory_mode, file_mode) in [
            ("user_data/admin/admin.db", 0o770, 0o660),
            ("agent_data/shared_default/shared_default.db", 0o770, 0o660),
            ("user_data/other/other.db", 0o700, 0o600),
            ("agent_data/other/other.db", 0o700, 0o600),
            ("db/app.db", 0o770, 0o660),
        ] {
            let path = root.path().join(relative);
            for _ in 0..2 {
                let pool = super::open_pool(&path, false, false).await.unwrap();
                assert_eq!(
                    std::fs::metadata(path.parent().unwrap())
                        .unwrap()
                        .permissions()
                        .mode()
                        & 0o777,
                    directory_mode
                );
                assert_eq!(
                    std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                    file_mode
                );
                pool.close().await;
            }
        }
    }

    /// Verify legacy model, disabled ability and encrypted prompt values survive the canonical-table migration.
    #[tokio::test]
    async fn legacy_agent_docs_and_prompt_slots_migrate_into_canonical_tables() {
        let root = tempfile::tempdir().unwrap();
        let store = super::Store::open(root.path()).await.unwrap();
        store
            .put(
                "agent:shared_default:model",
                &serde_json::json!({"provider":"openai_subscription","model":"gpt-6-sol"}),
            )
            .await
            .unwrap();
        store
            .put(
                "agent_abilities:shared_default",
                &serde_json::json!({"revision":3,"visibility":{"codebase_admin":"off"},
                "skill_visibility":{"codebase_admin":"on_request"}}),
            )
            .await
            .unwrap();
        sqlx::query("INSERT INTO prompt_slots(slot_name,order_index,locked,merge_mode,content,revision,updated_at) VALUES(?,?,?,?,?,?,?)")
            .bind("legacy").bind(10_i64).bind(1_i64).bind("replace")
            .bind(store.seal(&serde_json::json!("saved prompt")).unwrap())
            .bind(2_i64).bind(100_i64).execute(&store.agent_pool).await.unwrap();
        sqlx::query("DELETE FROM agents WHERE id='shared_default'")
            .execute(&store.agent_pool)
            .await
            .unwrap();
        store.app_pool.close().await;
        store.pool.close().await;
        store.agent_pool.close().await;
        let migrated = super::Store::open(root.path()).await.unwrap();
        assert_eq!(migrated.agent_model().await.unwrap()["model"], "gpt-6-sol");
        assert_eq!(
            migrated.agent_abilities().await.unwrap()["visibility"]["codebase_admin"],
            "off"
        );
        assert_eq!(
            migrated.agent_abilities().await.unwrap()["skill_visibility"]["codebase_admin"],
            "on_request"
        );
        assert_eq!(
            migrated.get_prompt_slot("legacy").await.unwrap().unwrap()["content"],
            "saved prompt"
        );
        let enabled: i64 = sqlx::query_scalar(
            "SELECT enabled FROM agent_connections WHERE id='ability:codebase_admin'",
        )
        .fetch_one(&migrated.agent_pool)
        .await
        .unwrap();
        assert_eq!(enabled, 0);
    }
    use super::*;
    /// Verify agent/session controls stay in separate encrypted authorities and survive reopening.
    #[tokio::test]
    async fn ability_controls_use_encrypted_authorities_and_survive_reopen() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        let agent = json!({"revision":1,"visibility":{"codebase_admin":"loaded"}});
        let session = json!({"revision":1,"active":[],"suppressed":["codebase_admin"]});
        store
            .put("agent_abilities:shared_default", &agent)
            .await
            .unwrap();
        store
            .put("session_ability_state:s1", &session)
            .await
            .unwrap();
        let agent_blob: Vec<u8> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
            .bind("agent_abilities:shared_default")
            .fetch_one(&store.agent_pool)
            .await
            .unwrap();
        let session_blob: Vec<u8> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
            .bind("session_ability_state:s1")
            .fetch_one(&store.pool)
            .await
            .unwrap();
        assert!(!agent_blob
            .windows(b"codebase_admin".len())
            .any(|part| part == b"codebase_admin"));
        assert!(!session_blob
            .windows(b"codebase_admin".len())
            .any(|part| part == b"codebase_admin"));
        let wrong_agent: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
            .bind("agent_abilities:shared_default")
            .fetch_optional(&store.pool)
            .await
            .unwrap();
        let wrong_session: Option<Vec<u8>> =
            sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
                .bind("session_ability_state:s1")
                .fetch_optional(&store.agent_pool)
                .await
                .unwrap();
        assert!(wrong_agent.is_none() && wrong_session.is_none());
        store.app_pool.close().await;
        store.pool.close().await;
        store.agent_pool.close().await;
        let reopened = Store::open(root.path()).await.unwrap();
        assert_eq!(
            reopened
                .get("agent_abilities:shared_default")
                .await
                .unwrap(),
            Some(agent)
        );
        assert_eq!(
            reopened.get("session_ability_state:s1").await.unwrap(),
            Some(session)
        );
    }

    /// Verify session mode routes to encrypted user storage without contaminating application records.
    #[tokio::test]
    async fn session_mode_is_encrypted_in_user_storage_and_survives_reopen() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .put("session:s1", &json!({"id":"s1","title":"Test session"}))
            .await
            .unwrap();
        let mode = json!({"mode":"coding","revision":1});
        store.put("session_mode:s1", &mode).await.unwrap();
        assert_eq!(store.list("session:").await.unwrap().len(), 1);
        assert_eq!(
            store.list("session_mode:").await.unwrap(),
            vec![mode.clone()]
        );
        let sealed: Vec<u8> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
            .bind("session_mode:s1")
            .fetch_one(&store.pool)
            .await
            .unwrap();
        assert!(!sealed
            .windows(b"coding".len())
            .any(|part| part == b"coding"));
        let app_copy: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
            .bind("session_mode:s1")
            .fetch_optional(&store.app_pool)
            .await
            .unwrap();
        assert!(app_copy.is_none());
        store.app_pool.close().await;
        store.pool.close().await;
        store.agent_pool.close().await;

        let reopened = Store::open(root.path()).await.unwrap();
        assert_eq!(reopened.get("session_mode:s1").await.unwrap(), Some(mode));
        assert_eq!(reopened.list("session:").await.unwrap().len(), 1);
    }

    /// Verify prompt ordering, inherited metadata, CAS rejection and encrypted durability through slot updates and deletion.
    #[tokio::test]
    async fn prompt_slots_are_ordered_revisioned_encrypted_and_durable() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        let first = store
            .upsert_prompt_slot("core", "private prompt", None, None, None, 0)
            .await
            .unwrap();
        assert_eq!(first["revision"], 1);
        assert_eq!(first["order_index"], 10);
        assert_eq!(first["lock"], false);
        assert_eq!(first["merge_mode"], "replace");
        let second = store
            .upsert_prompt_slot("style", "formal", Some(5), Some(true), Some("append"), 0)
            .await
            .unwrap();
        assert_eq!(second["order_index"], 5);
        assert_eq!(
            store
                .list_prompt_slots()
                .await
                .unwrap()
                .iter()
                .map(|slot| slot["slot_name"].as_str().unwrap().to_owned())
                .collect::<Vec<_>>(),
            vec!["style", "core"]
        );
        let updated = store
            .upsert_prompt_slot("style", "brief", None, None, None, 1)
            .await
            .unwrap();
        assert_eq!(updated["revision"], 2);
        assert_eq!(updated["order_index"], 5);
        assert_eq!(updated["lock"], true);
        assert_eq!(updated["merge_mode"], "append");
        assert_eq!(
            store.get_prompt_slot("style").await.unwrap().unwrap(),
            updated
        );
        assert_eq!(
            store
                .upsert_prompt_slot("style", "stale", None, None, None, 1)
                .await
                .unwrap_err()
                .to_string(),
            "Prompt slot revision mismatch"
        );
        assert_eq!(
            store
                .delete_prompt_slot("style", 1)
                .await
                .unwrap_err()
                .to_string(),
            "Prompt slot revision mismatch"
        );
        assert_eq!(
            store
                .delete_prompt_slot("absent", 1)
                .await
                .unwrap_err()
                .to_string(),
            "Prompt slot not found"
        );
        let encrypted: Vec<u8> =
            sqlx::query_scalar("SELECT content FROM agent_prompts WHERE slot_name='core'")
                .fetch_one(&store.agent_pool)
                .await
                .unwrap();
        assert!(!encrypted
            .windows(b"private prompt".len())
            .any(|window| window == b"private prompt"));
        store.app_pool.close().await;
        store.pool.close().await;
        store.agent_pool.close().await;
        let reopened = Store::open(root.path()).await.unwrap();
        assert_eq!(
            reopened.get_prompt_slot("core").await.unwrap().unwrap()["content"],
            "private prompt"
        );
        assert_eq!(
            reopened.get_prompt_slot("style").await.unwrap().unwrap()["revision"],
            2
        );
        assert!(reopened.delete_prompt_slot("style", 2).await.unwrap());
        assert!(reopened.get_prompt_slot("style").await.unwrap().is_none());
    }

    /// Exercise prompt-slot identity, metadata and aggregate capacity rejection through the real Store.
    #[tokio::test]
    async fn prompt_slots_enforce_name_size_count_total_and_metadata_bounds() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        for name in ["", " bad", "bad\nname", "__skills__"] {
            assert!(store
                .upsert_prompt_slot(name, "", None, None, None, 0)
                .await
                .is_err());
        }
        assert!(store
            .upsert_prompt_slot(&"x".repeat(129), "", None, None, None, 0)
            .await
            .is_err());
        assert!(store
            .upsert_prompt_slot(
                "bad-content",
                &"x".repeat(16 * 1024 + 1),
                None,
                None,
                None,
                0
            )
            .await
            .is_err());
        assert!(store
            .upsert_prompt_slot("bad-mode", "", None, None, Some("prepend"), 0)
            .await
            .is_err());
        assert!(store
            .upsert_prompt_slot("bad-order", "", Some(-1), None, None, 0)
            .await
            .is_err());
        assert!(store
            .upsert_prompt_slot("bad-revision", "", None, None, None, -1)
            .await
            .is_err());
        for i in 0..4 {
            store
                .upsert_prompt_slot(
                    &format!("large-{i}"),
                    &"x".repeat(16 * 1024),
                    None,
                    None,
                    None,
                    0,
                )
                .await
                .unwrap();
        }
        assert!(store
            .upsert_prompt_slot("over-total", "x", None, None, None, 0)
            .await
            .unwrap_err()
            .to_string()
            .contains("total exceeds limit"));
        for i in 4..32 {
            store
                .upsert_prompt_slot(&format!("slot-{i}"), "", None, None, None, 0)
                .await
                .unwrap();
        }
        assert_eq!(store.list_prompt_slots().await.unwrap().len(), 32);
        assert!(store
            .upsert_prompt_slot("over-count", "", None, None, None, 0)
            .await
            .unwrap_err()
            .to_string()
            .contains("count exceeds limit"));
        assert_eq!(store.list_prompt_slots().await.unwrap().len(), 32);
    }

    /// Verify cached context appends only interactions beyond its retained sequence cursor.
    #[tokio::test]
    async fn context_cache_appends_only_new_interactions() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .put(
                "session:s",
                &json!({"id":"s","checkpoint_input":[],"checkpoint_through":0}),
            )
            .await
            .unwrap();
        store
            .atomic_docs_event(
                vec![],
                "s",
                "message",
                &json!({"role":"user","content":"first","run_id":"r1"}),
            )
            .await
            .unwrap();
        assert_eq!(store.context("s").await.unwrap()[0]["content"], "first");
        let first_cursor = store
            .context_cache
            .lock()
            .unwrap()
            .get(&store.context_cache_key("s"), 0, 0)
            .unwrap()
            .1;
        store
            .atomic_docs_event(
                vec![],
                "s",
                "message",
                &json!({"role":"user","content":"second","run_id":"r2"}),
            )
            .await
            .unwrap();
        let input = store.context("s").await.unwrap();
        assert_eq!(input.len(), 2);
        assert_eq!(input[0]["content"], "first");
        assert_eq!(input[1]["content"], "second");
        let second_cursor = store
            .context_cache
            .lock()
            .unwrap()
            .get(&store.context_cache_key("s"), 0, 0)
            .unwrap()
            .1;
        assert!(second_cursor > first_cursor);
    }

    /// Verify compaction replaces a cached checkpoint even at the same cursor and remains canonical after reopen.
    #[tokio::test]
    async fn context_cache_invalidates_same_cursor_checkpoint_and_rebuilds_after_reopen() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .put(
                "session:s",
                &json!({"id":"s","checkpoint_input":[{"role":"user","content":"old"}],"checkpoint_through":0}),
            )
            .await
            .unwrap();
        assert_eq!(store.context("s").await.unwrap()[0]["content"], "old");
        let summary = json!({"role":"user","content":"summary"});
        let source = json!([{"role":"user","content":"old"}]);
        let mut checkpoint = json!({"id":"r1","session_id":"s","status":"running",
            "input":[summary.clone()],"compactions":1,"updated_at":1});
        store
            .save_run(
                &mut checkpoint,
                "context_compacted",
                &json!({"run_id":"r1","segment_id":"r1-1","source_digest":crate::digest(&source),
                    "source":source,"dropped_items":1}),
            )
            .await
            .unwrap();
        assert_eq!(store.context("s").await.unwrap(), vec![summary.clone()]);
        checkpoint["status"] = json!("completed");
        store
            .save_run(
                &mut checkpoint,
                "run_status",
                &json!({"run_id":"r1","status":"completed"}),
            )
            .await
            .unwrap();
        assert_eq!(store.context("s").await.unwrap(), vec![summary.clone()]);
        store
            .atomic_docs_event(
                vec![],
                "s",
                "message",
                &json!({"role":"user","content":"new","run_id":"r2"}),
            )
            .await
            .unwrap();
        assert_eq!(store.context("s").await.unwrap().len(), 2);
        store.pool.close().await;
        store.app_pool.close().await;
        store.agent_pool.close().await;
        let reopened = Store::open(root.path()).await.unwrap();
        let rebuilt = reopened.context("s").await.unwrap();
        assert_eq!(rebuilt.len(), 2);
        assert_eq!(rebuilt[0], summary);
        assert_eq!(rebuilt[1]["content"], "new");
    }

    /// Race context readers with compaction and verify old readers cannot repopulate a discarded checkpoint.
    #[tokio::test]
    async fn concurrent_context_readers_cannot_restore_precheckpoint_cache() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .put(
                "session:s",
                &json!({"id":"s","checkpoint_input":[{"role":"user","content":"old"}],"checkpoint_through":0}),
            )
            .await
            .unwrap();
        store.context("s").await.unwrap();
        let mut readers = Vec::new();
        for _ in 0..16 {
            let clone = store.clone();
            readers.push(tokio::spawn(
                async move { clone.context("s").await.unwrap() },
            ));
        }
        let mut checkpoint = json!({"id":"r1","session_id":"s","status":"running",
            "input":[],"compactions":1,"updated_at":1});
        checkpoint["input"] = json!([{"role":"user","content":"new checkpoint"}]);
        let source = json!([{"role":"user","content":"old"}]);
        store
            .save_run(
                &mut checkpoint,
                "context_compacted",
                &json!({"run_id":"r1","segment_id":"r1-1","source_digest":crate::digest(&source),
                    "source":source,"dropped_items":1}),
            )
            .await
            .unwrap();
        for reader in readers {
            reader.await.unwrap();
        }
        for _ in 0..4 {
            assert_eq!(
                store.context("s").await.unwrap()[0]["content"],
                "new checkpoint"
            );
        }
    }

    /// Verify version-one migration preserves newer authorities while importing legacy history and stable event mappings.
    #[tokio::test]
    async fn split_storage_preserves_legacy_history_and_retries_version_one_marker() {
        let root = tempfile::tempdir().unwrap();
        let first = Store::open(root.path()).await.unwrap();
        first
            .put("settings", &json!({"model":"new"}))
            .await
            .unwrap();
        first
            .put("storage:split_migrated", &json!({"version":1}))
            .await
            .unwrap();
        first.put("policy", &json!({"version":4})).await.unwrap();
        first
            .put("provider_tokens", &json!({"access_token":"new"}))
            .await
            .unwrap();
        first
            .put("agent:shared_default:model", &json!({"model":"new-agent"}))
            .await
            .unwrap();
        for ordinal in 1..=4 {
            first
                .event("old", "split_event", &json!({"ordinal":ordinal}))
                .await
                .unwrap();
        }
        sqlx::query(
            "INSERT INTO events(seq,session_id,kind,payload) VALUES(9,'','split_policy',?)",
        )
        .bind(first.seal(&json!({"version":4})).unwrap())
        .execute(&first.app_pool)
        .await
        .unwrap();
        let legacy_path = root.path().join("runtime.sqlite");
        let legacy = SqlitePool::connect(&format!("sqlite://{}?mode=rwc", legacy_path.display()))
            .await
            .unwrap();
        sqlx::raw_sql("CREATE TABLE docs(key TEXT PRIMARY KEY,value BLOB NOT NULL);
            CREATE TABLE events(seq INTEGER PRIMARY KEY AUTOINCREMENT,session_id TEXT NOT NULL,kind TEXT NOT NULL,payload BLOB NOT NULL);
            CREATE TABLE run_index(id TEXT PRIMARY KEY,session_id TEXT NOT NULL,status TEXT NOT NULL,updated_at INTEGER NOT NULL);")
            .execute(&legacy).await.unwrap();
        for (key, value) in [
            ("", json!({"empty":"key"})),
            ("admin", json!({"username":"admin"})),
            ("provider_tokens", json!({"access_token":"old"})),
            ("settings", json!({"model":"chosen"})),
            ("policy", json!({"version":3})),
            ("control", json!({"shutoff":false})),
            (
                "agent:shared_default:model",
                json!({"model":"chosen-agent"}),
            ),
            ("receipt:message:old:req", json!({"result":{"run_id":"r1"}})),
            (
                "session:old",
                json!({
                    "id":"old","created_at":10,
                    "messages":[
                        {"role":"user","content":"hello","run_id":"r1"},
                        {"role":"assistant","content":"world","run_id":"r1"}
                    ],
                    "context":[{"role":"user","content":"hello"},{"role":"assistant","content":"world"}]
                }),
            ),
            (
                "run:r1",
                json!({"id":"r1","session_id":"old","status":"completed","updated_at":11,"input":[]}),
            ),
            (
                "run_view:r1",
                json!({"id":"r1","session_id":"old","status":"completed","updated_at":11}),
            ),
        ] {
            sqlx::query("INSERT INTO docs(key,value) VALUES(?,?)")
                .bind(key)
                .bind(first.seal(&value).unwrap())
                .execute(&legacy)
                .await
                .unwrap();
        }
        for ordinal in 0..130 {
            sqlx::query("INSERT INTO docs(key,value) VALUES(?,?)")
                .bind(format!("extra:{ordinal:03}"))
                .bind(first.seal(&json!({"ordinal":ordinal})).unwrap())
                .execute(&legacy)
                .await
                .unwrap();
        }
        for (seq, sid, kind, payload) in [
            (
                4,
                "old",
                "message",
                json!({"role":"user","content":"hello","run_id":"r1"}),
            ),
            (
                7,
                "old",
                "run_status",
                json!({"run_id":"r1","status":"completed"}),
            ),
            (9, "", "policy_changed", json!({"version":3})),
        ] {
            sqlx::query("INSERT INTO events(seq,session_id,kind,payload) VALUES(?,?,?,?)")
                .bind(seq)
                .bind(sid)
                .bind(kind)
                .bind(first.seal(&payload).unwrap())
                .execute(&legacy)
                .await
                .unwrap();
        }
        sqlx::query("INSERT INTO run_index(id,session_id,status,updated_at) VALUES('r1','old','completed',11)")
            .execute(&legacy).await.unwrap();
        legacy.close().await;
        first.app_pool.close().await;
        first.pool.close().await;
        first.agent_pool.close().await;

        let migrated = Store::open(root.path()).await.unwrap();
        assert_eq!(migrated.get("").await.unwrap().unwrap()["empty"], "key");
        assert_eq!(
            migrated.get("extra:129").await.unwrap().unwrap()["ordinal"],
            129
        );
        assert_eq!(
            migrated.get("settings").await.unwrap().unwrap()["model"],
            "new"
        );
        assert_eq!(
            migrated
                .get("agent:shared_default:model")
                .await
                .unwrap()
                .unwrap()["model"],
            "new-agent"
        );
        assert_eq!(
            migrated
                .get("receipt:message:old:req")
                .await
                .unwrap()
                .unwrap()["result"]["run_id"],
            "r1"
        );
        assert_eq!(
            migrated.get("run:r1").await.unwrap().unwrap()["status"],
            "completed"
        );
        assert_eq!(migrated.context("old").await.unwrap().len(), 2);
        let (messages, cursor) = migrated.chat_snapshot("old").await.unwrap();
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0]["content"], "hello");
        assert_eq!(messages[1]["content"], "world");
        assert_eq!(migrated.recent_runs(Some("old")).await.unwrap().len(), 1);
        let events = migrated.events("old", 0).await.unwrap();
        assert_eq!(
            events
                .iter()
                .map(|event| event["seq"].as_i64().unwrap())
                .collect::<Vec<_>>(),
            vec![1, 2, 3, 4, 5, 6]
        );
        assert_eq!(migrated.events("old", 4).await.unwrap().len(), 2);
        assert_eq!(events[4]["payload"]["content"], "hello");
        let mapped: i64 =
            sqlx::query_scalar("SELECT new_seq FROM legacy_event_map WHERE legacy_seq=4")
                .fetch_one(&migrated.pool)
                .await
                .unwrap();
        assert_eq!(mapped, 5);
        let app_event: Vec<u8> = sqlx::query_scalar("SELECT payload FROM events WHERE seq=10")
            .fetch_one(&migrated.app_pool)
            .await
            .unwrap();
        assert_eq!(migrated.unseal(&app_event).unwrap()["version"], 3);
        assert_eq!(migrated.get("policy").await.unwrap().unwrap()["version"], 4);
        assert_eq!(
            migrated.get("provider_tokens").await.unwrap().unwrap()["access_token"],
            "new"
        );
        assert_eq!(
            migrated
                .get("storage:split_migrated")
                .await
                .unwrap()
                .unwrap()["version"],
            2
        );
        migrated.app_pool.close().await;
        migrated.pool.close().await;
        migrated.agent_pool.close().await;
        let reopened = Store::open(root.path()).await.unwrap();
        assert_eq!(reopened.chat_snapshot("old").await.unwrap().1, cursor);
        assert_eq!(reopened.events("old", 0).await.unwrap().len(), 6);
        assert!(legacy_path.exists());
    }
    /// Verify a conflicting initial migration leaves no false completion marker.
    #[tokio::test]
    async fn split_storage_rejects_conflicting_destination_without_completion_marker() {
        let root = tempfile::tempdir().unwrap();
        let first = Store::open(root.path()).await.unwrap();
        first
            .put("settings", &json!({"model":"new"}))
            .await
            .unwrap();
        let legacy_path = root.path().join("runtime.sqlite");
        let legacy = SqlitePool::connect(&format!("sqlite://{}?mode=rwc", legacy_path.display()))
            .await
            .unwrap();
        sqlx::raw_sql("CREATE TABLE docs(key TEXT PRIMARY KEY,value BLOB NOT NULL);
            CREATE TABLE events(seq INTEGER PRIMARY KEY AUTOINCREMENT,session_id TEXT NOT NULL,kind TEXT NOT NULL,payload BLOB NOT NULL);
            CREATE TABLE run_index(id TEXT PRIMARY KEY,session_id TEXT NOT NULL,status TEXT NOT NULL,updated_at INTEGER NOT NULL);")
            .execute(&legacy).await.unwrap();
        sqlx::query("INSERT INTO docs(key,value) VALUES(?,?)")
            .bind("settings")
            .bind(first.seal(&json!({"model":"old"})).unwrap())
            .execute(&legacy)
            .await
            .unwrap();
        legacy.close().await;
        first.app_pool.close().await;
        first.pool.close().await;
        first.agent_pool.close().await;
        let err = Store::open(root.path()).await.err().unwrap();
        assert!(err.to_string().contains("Conflicting migrated document"));
        let app = open_pool(&root.path().join("db/app.db"), true, false)
            .await
            .unwrap();
        assert!(sqlx::query_scalar::<_, Vec<u8>>(
            "SELECT value FROM docs WHERE key='storage:split_migrated'"
        )
        .fetch_optional(&app)
        .await
        .unwrap()
        .is_none());
    }
    /// Verify conflicting run identity/status blocks migration without overwriting destination state.
    #[tokio::test]
    async fn version_one_migration_rejects_conflicting_run_index() {
        let root = tempfile::tempdir().unwrap();
        let first = Store::open(root.path()).await.unwrap();
        first
            .put("storage:split_migrated", &json!({"version":1}))
            .await
            .unwrap();
        sqlx::query("INSERT INTO run_index(id,session_id,status,updated_at) VALUES('r1','new','running',20)")
            .execute(&first.pool).await.unwrap();
        let path = root.path().join("runtime.sqlite");
        let legacy = SqlitePool::connect(&format!("sqlite://{}?mode=rwc", path.display()))
            .await
            .unwrap();
        sqlx::raw_sql("CREATE TABLE docs(key TEXT PRIMARY KEY,value BLOB NOT NULL);
            CREATE TABLE events(seq INTEGER PRIMARY KEY AUTOINCREMENT,session_id TEXT NOT NULL,kind TEXT NOT NULL,payload BLOB NOT NULL);
            CREATE TABLE run_index(id TEXT PRIMARY KEY,session_id TEXT NOT NULL,status TEXT NOT NULL,updated_at INTEGER NOT NULL);")
            .execute(&legacy).await.unwrap();
        sqlx::query("INSERT INTO run_index(id,session_id,status,updated_at) VALUES('r1','old','completed',10)")
            .execute(&legacy).await.unwrap();
        legacy.close().await;
        first.app_pool.close().await;
        first.pool.close().await;
        first.agent_pool.close().await;
        let err = Store::open(root.path()).await.err().unwrap();
        assert!(err
            .to_string()
            .contains("Conflicting migrated run index: r1"));
        let user = open_pool(&root.path().join("user_data/admin/admin.db"), true, true)
            .await
            .unwrap();
        let status: String = sqlx::query_scalar("SELECT status FROM run_index WHERE id='r1'")
            .fetch_one(&user)
            .await
            .unwrap();
        assert_eq!(status, "running");
        let app = open_pool(&root.path().join("db/app.db"), true, false)
            .await
            .unwrap();
        let marker: Vec<u8> =
            sqlx::query_scalar("SELECT value FROM docs WHERE key='storage:split_migrated'")
                .fetch_one(&app)
                .await
                .unwrap();
        assert_eq!(first.unseal(&marker).unwrap()["version"], 1);
    }
    /// Verify resumed migration allocates new sequences when an older event already owns the tempting destination sequence.
    #[tokio::test]
    async fn version_one_retry_does_not_reuse_an_already_mapped_event_sequence() {
        let root = tempfile::tempdir().unwrap();
        let first = Store::open(root.path()).await.unwrap();
        first
            .put("storage:split_migrated", &json!({"version":1}))
            .await
            .unwrap();
        for ordinal in 1..=4 {
            first
                .event("old", "split", &json!({"ordinal":ordinal}))
                .await
                .unwrap();
        }
        let user_payload = json!({"kind":"legacy-user"});
        let app_payload = json!({"kind":"legacy-app"});
        sqlx::query("INSERT INTO events(seq,session_id,kind,payload) VALUES(5,'old','legacy',?)")
            .bind(first.seal(&user_payload).unwrap())
            .execute(&first.pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO legacy_event_map(legacy_seq,new_seq) VALUES(4,5)")
            .execute(&first.pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO events(seq,session_id,kind,payload) VALUES(9,'','split',?)")
            .bind(first.seal(&json!({"kind":"split-app"})).unwrap())
            .execute(&first.app_pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO events(seq,session_id,kind,payload) VALUES(10,'','legacy',?)")
            .bind(first.seal(&app_payload).unwrap())
            .execute(&first.app_pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO legacy_event_map(legacy_seq,new_seq) VALUES(9,10)")
            .execute(&first.app_pool)
            .await
            .unwrap();
        let path = root.path().join("runtime.sqlite");
        let legacy = SqlitePool::connect(&format!("sqlite://{}?mode=rwc", path.display()))
            .await
            .unwrap();
        sqlx::raw_sql("CREATE TABLE docs(key TEXT PRIMARY KEY,value BLOB NOT NULL);
            CREATE TABLE events(seq INTEGER PRIMARY KEY AUTOINCREMENT,session_id TEXT NOT NULL,kind TEXT NOT NULL,payload BLOB NOT NULL);
            CREATE TABLE run_index(id TEXT PRIMARY KEY,session_id TEXT NOT NULL,status TEXT NOT NULL,updated_at INTEGER NOT NULL);")
            .execute(&legacy).await.unwrap();
        for (seq, sid, payload) in [
            (4, "old", &user_payload),
            (5, "old", &user_payload),
            (9, "", &app_payload),
            (10, "", &app_payload),
        ] {
            sqlx::query("INSERT INTO events(seq,session_id,kind,payload) VALUES(?,?,?,?)")
                .bind(seq)
                .bind(sid)
                .bind("legacy")
                .bind(first.seal(payload).unwrap())
                .execute(&legacy)
                .await
                .unwrap();
        }
        legacy.close().await;
        first.app_pool.close().await;
        first.pool.close().await;
        first.agent_pool.close().await;
        let migrated = Store::open(root.path()).await.unwrap();
        let user_map: i64 =
            sqlx::query_scalar("SELECT new_seq FROM legacy_event_map WHERE legacy_seq=5")
                .fetch_one(&migrated.pool)
                .await
                .unwrap();
        let app_map: i64 =
            sqlx::query_scalar("SELECT new_seq FROM legacy_event_map WHERE legacy_seq=10")
                .fetch_one(&migrated.app_pool)
                .await
                .unwrap();
        assert_eq!((user_map, app_map), (6, 11));
        assert_eq!(migrated.events("old", 0).await.unwrap().len(), 6);
        migrated.app_pool.close().await;
        migrated.pool.close().await;
        migrated.agent_pool.close().await;
        let reopened = Store::open(root.path()).await.unwrap();
        assert_eq!(reopened.events("old", 0).await.unwrap().len(), 6);
        // Start-up's own audit events (the test accounts it creates) are not migrated ones.
        let app_count: i64 =
            sqlx::query_scalar("SELECT count(*) FROM events WHERE kind!='account_created'")
                .fetch_one(&reopened.app_pool)
                .await
                .unwrap();
        assert_eq!(app_count, 3);
    }
    /// Verify bounded state inspection preserves session isolation and omits pending/provider secrets.
    #[tokio::test]
    async fn typed_state_inspection_is_session_scoped_bounded_and_redacted() {
        let root = tempfile::tempdir().unwrap();
        let s = Store::open(root.path()).await.unwrap();
        s.put(
            "session:a",
            &json!({"id":"a","title":"Alpha","created_at":12}),
        )
        .await
        .unwrap();
        s.put(
            "session:b",
            &json!({"id":"b","title":"Beta","created_at":13}),
        )
        .await
        .unwrap();
        for (seq, sid) in [(2, "a"), (4, "a"), (5, "b"), (6, "a")] {
            sqlx::query("INSERT INTO chat(seq,id,session_id,run_id,role,content,created_at) VALUES(?,?,?,?,?,?,?)")
                .bind(seq).bind(format!("message:{seq}")).bind(sid)
                .bind(format!("run:{seq}")).bind("user")
                .bind(s.seal(&json!(format!("text {seq}"))).unwrap())
                .bind(100 + seq).execute(&s.pool).await.unwrap();
        }
        let summary = s.session_summary("a").await.unwrap();
        assert_eq!(
            summary,
            json!({"id":"a","title":"Alpha","created_at":12,"chat_count":3,"chat_cursor":6})
        );
        let first = s.chat_page("a", 0, 2).await.unwrap();
        assert_eq!(first["messages"].as_array().unwrap().len(), 2);
        assert_eq!(first["messages"][0]["seq"], 2);
        assert_eq!(first["messages"][1]["seq"], 4);
        assert_eq!(first["next_seq"], 4);
        assert_eq!(first["has_more"], true);
        let second = s.chat_page("a", 4, 2).await.unwrap();
        assert_eq!(second["messages"].as_array().unwrap().len(), 1);
        assert_eq!(second["messages"][0]["seq"], 6);
        assert_eq!(second["next_seq"], 6);
        assert_eq!(second["has_more"], false);
        let empty = s.chat_page("a", 6, 2).await.unwrap();
        assert_eq!(empty["next_seq"], 6);
        assert_eq!(empty["has_more"], false);
        assert!(empty["messages"].as_array().unwrap().is_empty());
        for (after, limit) in [(-1, 1), (0, 0), (0, 51)] {
            assert!(s.chat_page("a", after, limit).await.is_err());
        }
        assert!(s.session_summary("missing").await.is_err());
        assert!(s.chat_page("missing", 0, 1).await.is_err());

        for (id, sid, updated_at) in [("r1", "a", 10), ("r2", "a", 20), ("r3", "b", 30)] {
            s.put(&format!("run:{id}"), &json!({
                "id":id,"session_id":sid,"status":"completed","updated_at":updated_at,
                "error":null,"uncertain":false,"turns":2,
                "pending":{"secret":"do not expose"},"provider_selection":{"token":"do not expose"}
            })).await.unwrap();
        }
        let runs = s.run_summaries("a", 2).await.unwrap();
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0]["id"], "r2");
        assert_eq!(runs[1]["id"], "r1");
        let keys = runs[0]
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect::<Vec<_>>();
        assert_eq!(
            keys,
            vec!["error", "id", "status", "turns", "uncertain", "updated_at"]
        );
        assert!(!serde_json::to_string(&runs)
            .unwrap()
            .contains("do not expose"));
        assert_eq!(s.run_summaries("a", 1).await.unwrap().len(), 1);
        assert!(s.run_summaries("a", 0).await.is_err());
        assert!(s.run_summaries("a", 51).await.is_err());
        assert!(s.run_summaries("missing", 1).await.is_err());
    }
    /// Verify encrypted records survive reopen and reject ciphertext tampering.
    #[tokio::test]
    async fn encrypted_records_survive_reopen_and_tampering_is_rejected() {
        let root = tempfile::tempdir().unwrap();
        let s = Store::open(root.path()).await.unwrap();
        s.put("secret", &json!({"content":"private text"}))
            .await
            .unwrap();
        let raw: Vec<u8> = sqlx::query_scalar("SELECT value FROM docs WHERE key='secret'")
            .fetch_one(&s.app_pool)
            .await
            .unwrap();
        assert!(!raw.windows(12).any(|w| w == b"private text"));
        let mut corrupt = raw.clone();
        corrupt[15] ^= 1;
        assert!(s.unseal(&corrupt).is_err());
        s.app_pool.close().await;
        let reopened = Store::open(root.path()).await.unwrap();
        assert_eq!(
            reopened.get("secret").await.unwrap().unwrap()["content"],
            "private text"
        );
    }
    /// Verify session event replay resumes strictly after the returned sequence.
    #[tokio::test]
    async fn replay_cursor_has_no_duplicate_events() {
        let root = tempfile::tempdir().unwrap();
        let s = Store::open(root.path()).await.unwrap();
        s.event("a", "message", &json!({"text":"one"}))
            .await
            .unwrap();
        let events = s.events("a", 0).await.unwrap();
        assert_eq!(events.len(), 1);
        assert!(s
            .events("a", events[0]["seq"].as_i64().unwrap())
            .await
            .unwrap()
            .is_empty());
        assert!(s.events("b", 0).await.unwrap().is_empty());
    }
    /// Verify reopening existing data with a missing key fails without publishing a replacement.
    #[tokio::test]
    async fn missing_key_does_not_create_unusable_replacement() {
        let root = tempfile::tempdir().unwrap();
        let s = Store::open(root.path()).await.unwrap();
        s.put("secret", &json!({"content":"private text"}))
            .await
            .unwrap();
        s.pool.close().await;
        std::fs::remove_file(root.path().join("encryption.key")).unwrap();
        let err = Store::open(root.path()).await.err().unwrap();
        assert!(err.to_string().contains("encryption key is missing"));
        assert!(!root.path().join("encryption.key").exists());
    }
    /// Race key creators and verify every caller observes the same complete published key.
    #[test]
    fn concurrent_key_creation_publishes_one_complete_key() {
        let root = tempfile::tempdir().unwrap();
        let handles = (0..8)
            .map(|_| {
                let path = root.path().to_path_buf();
                std::thread::spawn(move || load_or_create_key(&path).unwrap())
            })
            .collect::<Vec<_>>();
        let keys = handles
            .into_iter()
            .map(|handle| handle.join().unwrap())
            .collect::<Vec<_>>();
        assert!(keys.iter().all(|key| key == &keys[0]));
        assert_eq!(
            std::fs::read(root.path().join("encryption.key")).unwrap(),
            keys[0]
        );
    }
    /// Verify progress publication is nonterminal, idempotent by stable ID and rejects conflicting text.
    #[tokio::test]
    async fn working_message_is_atomic_nonterminal_and_idempotent() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        let mut run = json!({"id":"working-run","session_id":"working-session",
            "status":"running","generation":"generation","lease_epoch":0,
            "input":[{"type":"function_call_output","call_id":"call-1","output":"ok"}],
            "turns":1});
        store
            .put(
                "session:working-session",
                &json!({"id":"working-session","created_at":1}),
            )
            .await
            .unwrap();
        let payload = json!({"id":"working:working-run:call-1","text":"Progress update"});
        store
            .save_run(&mut run, "working_message", &payload)
            .await
            .unwrap();
        store
            .save_run(&mut run, "working_message", &payload)
            .await
            .unwrap();
        let summary = store.session_read_summary("working-session").await.unwrap();
        assert!(summary["last_active_at"].as_i64().unwrap() > 1);
        let rows = sqlx::query("SELECT id,terminal_run_id,content FROM chat WHERE run_id=?")
            .bind("working-run")
            .fetch_all(&store.pool)
            .await
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].get::<String, _>("id"), "working:working-run:call-1");
        assert!(rows[0]
            .get::<Option<String>, _>("terminal_run_id")
            .is_none());
        assert_eq!(
            store.unseal(&rows[0].get::<Vec<u8>, _>("content")).unwrap(),
            json!("Progress update")
        );
        let conflict = json!({"id":"working:working-run:call-1","text":"Different"});
        assert!(store
            .save_run(&mut run, "working_message", &conflict)
            .await
            .is_err());
    }
    /// Verify a closer or chat panel publishes the newest live message, even after other tools.
    #[tokio::test]
    async fn closing_tool_keeps_the_live_message() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .put(
                "session:keep-session",
                &json!({"id":"keep-session","created_at":1}),
            )
            .await
            .unwrap();
        let mut run = json!({"id":"keep-run","session_id":"keep-session","status":"running",
            "generation":"generation","lease_epoch":0,"input":[],"model_turn":1});
        let say = |text: &str| {
            json!({"output":[{"type":"message","role":"assistant",
                "content":[{"type":"output_text","text":text}]}]})
        };
        let call = |name: &str| json!({"output":[{"type":"function_call","call_id":name,"name":name,"arguments":"{}"}]});
        store
            .save_run(&mut run, "model_output", &say("Answer"))
            .await
            .unwrap();
        // Other tools between the message and the closer do not matter.
        run["model_turn"] = json!(2);
        store
            .save_run(&mut run, "model_output", &call("file_read"))
            .await
            .unwrap();
        run["model_turn"] = json!(3);
        store
            .save_run(&mut run, "model_output", &call("ask_user_form"))
            .await
            .unwrap();
        run["model_turn"] = json!(4);
        run["status"] = json!("completed");
        let mut terminal = say("Pick one");
        terminal["terminal_text"] = json!("Pick one");
        store
            .save_run(&mut run, "model_output", &terminal)
            .await
            .unwrap();
        let (chat, _) = store.chat_snapshot("keep-session").await.unwrap();
        let ids = chat
            .iter()
            .map(|m| m["id"].as_str().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(
            ids,
            ["working:keep-run:1:kept:echo:0", "assistant:keep-run"]
        );
        assert_eq!(chat[0]["content"], "Answer");
        // A final reply that repeats the kept message with a few words added replaces it.
        let kept = "The UI tests passed for all four idle page fixes and nothing has been released yet. Release now?";
        let mut run = json!({"id":"same-run","session_id":"keep-session","status":"running",
            "generation":"generation","lease_epoch":0,"input":[],"model_turn":1});
        store
            .save_run(&mut run, "model_output", &say(kept))
            .await
            .unwrap();
        run["model_turn"] = json!(2);
        store
            .save_run(&mut run, "model_output", &call("ask_user_form"))
            .await
            .unwrap();
        run["model_turn"] = json!(3);
        run["status"] = json!("completed");
        let reply = format!("{kept} Use the panel below.");
        let mut terminal = say(&reply);
        terminal["terminal_text"] = json!(reply);
        store
            .save_run(&mut run, "model_output", &terminal)
            .await
            .unwrap();
        let (chat, _) = store.chat_snapshot("keep-session").await.unwrap();
        let ids = chat
            .iter()
            .map(|m| m["id"].as_str().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(ids[2..], ["assistant:same-run"]);
    }
    /// Verify the near-duplicate threshold: 0 turns it off, 1 needs the same set of words.
    #[test]
    fn near_duplicate_follows_its_threshold() {
        let kept = json!("Tests passed. Release now?");
        let reply = json!("Tests passed. Release now? Use the panel.");
        assert!(super::near_duplicate(&kept, &reply, 0.5));
        assert!(!super::near_duplicate(&kept, &reply, 0.8));
        assert!(!super::near_duplicate(&kept, &kept, 0.0));
        assert!(super::near_duplicate(
            &kept,
            &json!("tests passed release now"),
            1.0
        ));
    }
    /// Verify a run's live row follows its newest unpublished message, survives a user message
    /// and run end, and gives way to an agent publication or terminal reply.
    #[tokio::test]
    async fn live_message_holds_one_slot_per_publication() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .put(
                "session:live-session",
                &json!({"id":"live-session","created_at":1}),
            )
            .await
            .unwrap();
        let mut run = json!({"id":"live-run","session_id":"live-session","status":"running",
            "generation":"generation","lease_epoch":0,"input":[],"model_turn":1});
        let say = |text: &str| {
            json!({"output":[{"type":"message","role":"assistant",
                "content":[{"type":"output_text","text":text}]}]})
        };
        let ids = |chat: Vec<Value>| {
            chat.iter()
                .map(|m| m["id"].as_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        };
        store
            .save_run(&mut run, "model_output", &say("One"))
            .await
            .unwrap();
        run["model_turn"] = json!(2);
        store
            .save_run(&mut run, "model_output", &say("Two"))
            .await
            .unwrap();
        // A replayed step does not duplicate the row it already wrote.
        store
            .save_run(&mut run, "model_output", &say("Two"))
            .await
            .unwrap();
        let (chat, _) = store.chat_snapshot("live-session").await.unwrap();
        assert_eq!(ids(chat.clone()), ["live:live-run:2:0"]);
        assert_eq!(chat[0]["content"], "Two");
        // A user message closes the slot; the next update opens a new one below it.
        sqlx::query("INSERT INTO chat(id,session_id,run_id,role,content,created_at) VALUES('user:next','live-session','next','user',?,1)")
            .bind(store.encode_user_record(&json!("?")).unwrap())
            .execute(&store.pool).await.unwrap();
        run["model_turn"] = json!(3);
        store
            .save_run(&mut run, "model_output", &say("Three"))
            .await
            .unwrap();
        let payload = json!({"id":"working:live-run:3:0","text":"Published","replaces_live":true});
        store
            .save_run(&mut run, "working_message", &payload)
            .await
            .unwrap();
        run["model_turn"] = json!(4);
        store
            .save_run(&mut run, "model_output", &say("Four"))
            .await
            .unwrap();
        let (chat, _) = store.chat_snapshot("live-session").await.unwrap();
        assert_eq!(
            ids(chat),
            [
                "live:live-run:2:0",
                "user:next",
                "working:live-run:3:0",
                "live:live-run:4:0"
            ]
        );
        run["model_turn"] = json!(5);
        run["status"] = json!("completed");
        let mut terminal = say("Done");
        terminal["terminal_text"] = json!("Done");
        store
            .save_run(&mut run, "model_output", &terminal)
            .await
            .unwrap();
        let (chat, _) = store.chat_snapshot("live-session").await.unwrap();
        assert_eq!(
            ids(chat),
            [
                "live:live-run:2:0",
                "user:next",
                "working:live-run:3:0",
                "assistant:live-run"
            ]
        );
    }
    /// Verify automatic working bubbles retain model order and reject oversized publication without partial changes.
    #[tokio::test]
    async fn auto_promotion_is_ordered_atomic_and_idempotent() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .put(
                "session:auto-session",
                &json!({"id":"auto-session","created_at":1}),
            )
            .await
            .unwrap();
        let mut run = json!({"id":"auto-run","session_id":"auto-session","status":"running",
            "generation":"generation","lease_epoch":0,"input":[],"turns":1});
        let output = json!([
            {"type":"message","role":"assistant","content":[{"type":"output_text","text":"First"}]},
            {"type":"function_call","call_id":"read-1","name":"file_read","arguments":"{}"},
            {"type":"message","role":"assistant","content":[{"type":"output_text","text":"Second"}]}
        ]);
        let payload = json!({"output":output,"auto_promote":true});
        store
            .save_run(&mut run, "model_output", &payload)
            .await
            .unwrap();
        store
            .save_run(&mut run, "model_output", &payload)
            .await
            .unwrap();
        let (chat, _) = store.chat_snapshot("auto-session").await.unwrap();
        assert_eq!(chat.len(), 2);
        assert_eq!(chat[0]["id"], "working:auto-run:auto:1:0");
        assert_eq!(chat[0]["content"], "First");
        assert_eq!(chat[1]["id"], "working:auto-run:auto:1:2");
        assert_eq!(chat[1]["content"], "Second");
        let activity = store
            .private_activity("auto-session", 0, false)
            .await
            .unwrap();
        assert_eq!(activity["events"].as_array().unwrap().len(), 3);
        assert_eq!(activity["segments"].as_array().unwrap().len(), 2);
        let mut oversized = json!({"id":"too-large","session_id":"auto-session","status":"running",
            "generation":"generation","lease_epoch":0,"input":[],"turns":1});
        let bad = json!({"output":[{"type":"message","content":[{"text":"x".repeat(16385)}]}],
            "auto_promote":true});
        assert!(store
            .save_run(&mut oversized, "model_output", &bad)
            .await
            .is_err());
        let (unchanged, _) = store.chat_snapshot("auto-session").await.unwrap();
        assert_eq!(unchanged.len(), 2);
    }
    /// Create a real claimed run with substantial split input for lease ownership and writer-race tests.
    async fn renewal_fixture() -> (tempfile::TempDir, Store, Value) {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .create_admin_account("root", "long-hash-placeholder", "generation")
            .await
            .unwrap();
        store
            .put(
                "session:renew-session",
                &json!({"id":"renew-session","agent_id":"shared_default","status":"active"}),
            )
            .await
            .unwrap();
        let mut run = json!({"id":"renew-run","session_id":"renew-session","status":"queued",
            "generation":"","run_revision":0,"turns":1,"updated_at":1,
            "input":(0..64).map(|i|json!({"role":"user","content":format!("{i}:{}","x".repeat(4096))})).collect::<Vec<_>>()});
        store.put("run:renew-run", &run).await.unwrap();
        assert!(store
            .claim_run(&mut run, "renew-owner", "renew-generation")
            .await
            .unwrap());
        (root, store, run)
    }

    /// The engine's and the store's finished-run shapes agree, so the engine's run fence
    /// matches what every writer stores.
    #[test]
    fn engine_and_store_trim_finished_runs_the_same_way() {
        for status in ["completed", "cancelled", "failed", "running"] {
            let run = json!({"id":"r","status":status,"input":[{"role":"user","content":"hi"}],
                "tool_result_projection":{"revision":1}});
            let stored = webagent_storage::recovery::finished_run(&run);
            assert_eq!(stored, webagent_engine::repository::finished_record(&run));
            assert_eq!(
                webagent_storage::recovery::finished_run(&stored),
                webagent_engine::repository::finished_record(&stored)
            );
        }
    }

    /// A run that finishes drops its stored input copy and duplicate-result tracking; the
    /// session keeps the tracking for the next run. A finished run written outside the
    /// engine (here the user's cancel) is stored the same way.
    #[tokio::test]
    async fn finished_run_drops_its_input_copy_and_keeps_session_projection() {
        let (_root, store, mut run) = renewal_fixture().await;
        run["tool_result_projection"] = json!({"revision":1,"origins":{}});
        run["status"] = json!("cancelled");
        store
            .save_run_override(&mut run, "run_status", &json!({"id":"renew-run"}))
            .await
            .unwrap();
        let rows: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM recovery_input WHERE run_id='renew-run'")
                .fetch_one(&store.pool)
                .await
                .unwrap();
        assert_eq!(rows, 0);
        let stored = store.get("run:renew-run").await.unwrap().unwrap();
        assert_eq!(stored["status"], "cancelled");
        assert_eq!(stored["input"], json!([]));
        assert!(stored.get("tool_result_projection").is_none());
        let session = store.get("session:renew-session").await.unwrap().unwrap();
        assert_eq!(session["tool_result_projection"]["revision"], 1);
        // The cancel command saves through the shared document write, not the engine.
        let cancelled = json!({"id":"cancelled-run","session_id":"renew-session",
            "status":"cancelled","run_revision":0,"input":[{"role":"user","content":"x"}]});
        store
            .atomic_docs_event(
                vec![("run:cancelled-run".into(), cancelled.clone())],
                "renew-session",
                "run_status",
                &json!({"id":"cancelled-run","status":"cancelled"}),
            )
            .await
            .unwrap();
        let stored = store.get("run:cancelled-run").await.unwrap().unwrap();
        assert_eq!(stored["input"], json!([]));
        assert_eq!(
            stored["input_digest"],
            webagent_configuration::digest(&cancelled["input"])
        );
    }

    /// Verify renewal uses small metadata and rejects wrong generation, owner, epoch and stopped runs.
    #[tokio::test]
    async fn renewal_metadata_keeps_large_input_and_rejects_stale_ownership() {
        let (_root, store, run) = renewal_fixture().await;
        let raw: Vec<u8> = sqlx::query_scalar("SELECT value FROM docs WHERE key='run:renew-run'")
            .fetch_one(&store.pool)
            .await
            .unwrap();
        let metadata = store.unseal(&raw).unwrap();
        assert!(metadata["input"].is_null());
        assert_eq!(metadata["_recovery_input"]["count"], 64);
        assert_eq!(metadata["generation"], "renew-generation");
        assert_eq!(metadata["lease_epoch"], run["lease_epoch"]);
        sqlx::query("UPDATE run_index SET lease_expires_at=0 WHERE id='renew-run'")
            .execute(&store.pool)
            .await
            .unwrap();
        let epoch = run["lease_epoch"].as_i64().unwrap();
        assert!(store
            .renew_run_lease("renew-run", "renew-generation", "renew-owner", epoch)
            .await
            .unwrap());
        let before: i64 =
            sqlx::query_scalar("SELECT lease_expires_at FROM run_index WHERE id='renew-run'")
                .fetch_one(&store.pool)
                .await
                .unwrap();
        assert!(before > crate::now() as i64);
        for (generation, owner, attempt_epoch) in [
            ("wrong-generation", "renew-owner", epoch),
            ("renew-generation", "wrong-owner", epoch),
            ("renew-generation", "renew-owner", epoch + 1),
        ] {
            assert!(!store
                .renew_run_lease("renew-run", generation, owner, attempt_epoch)
                .await
                .unwrap());
            let after: i64 =
                sqlx::query_scalar("SELECT lease_expires_at FROM run_index WHERE id='renew-run'")
                    .fetch_one(&store.pool)
                    .await
                    .unwrap();
            assert_eq!(after, before);
        }
        assert!(!store
            .renew_run_lease("missing-run", "renew-generation", "renew-owner", epoch)
            .await
            .unwrap());
        let mut stopped = run.clone();
        stopped["status"] = json!("stopped");
        store
            .save_run(&mut stopped, "run_status", &json!({}))
            .await
            .unwrap();
        assert!(!store
            .renew_run_lease("renew-run", "renew-generation", "renew-owner", epoch)
            .await
            .unwrap());
    }

    /// Demonstrate the obsolete deferred renewal snapshot fails after a real queue commit, then exercise the reserved-writer path.
    #[tokio::test]
    async fn renewal_deferred_snapshot_reproduces_concurrent_queue_write_conflict() {
        let (_root, store, run) = renewal_fixture().await;
        let mut old = store.pool.begin().await.unwrap();
        let _: Vec<u8> = sqlx::query_scalar("SELECT value FROM docs WHERE key='run:renew-run'")
            .fetch_one(&mut *old)
            .await
            .unwrap();
        let entry = json!({"id":"queued-followup","message_id":"user:queued-followup","session_id":"renew-session",
            "agent_id":"shared_default","revision":0,"status":"pending","review_status":"acceptable","choice":"steer",
            "content":"ordinary followup","context_content":"ordinary followup","attachments":[]});
        // A real queue submission commits between the old renewal read/write.
        store
            .followup_submit(
                "renew-session",
                entry,
                vec![],
                "queued-followup",
                "digest",
                &json!({}),
            )
            .await
            .unwrap();
        let failure=sqlx::query("UPDATE run_index SET lease_expires_at=? WHERE id=? AND lease_owner=? AND lease_epoch=?")
            .bind(crate::now() as i64+30).bind("renew-run").bind("renew-owner").bind(run["lease_epoch"].as_i64().unwrap())
            .execute(&mut *old).await.unwrap_err();
        assert_eq!(
            failure
                .as_database_error()
                .and_then(|e| e.code())
                .as_deref(),
            Some("517")
        );
        old.rollback().await.unwrap();
        assert!(store
            .renew_run_lease(
                "renew-run",
                "renew-generation",
                "renew-owner",
                run["lease_epoch"].as_i64().unwrap()
            )
            .await
            .unwrap());
        assert_eq!(
            store.followup_queue("renew-session").await.unwrap()["entries"][0]["status"],
            "pending"
        );
    }

    /// Verify lease renewal waits behind an active writer without spuriously abandoning ownership.
    #[tokio::test]
    async fn renewal_waits_for_queue_writer_instead_of_cancelling_owned_run() {
        let (_root, store, run) = renewal_fixture().await;
        let epoch = run["lease_epoch"].as_i64().unwrap();
        for revision in 1..=3 {
            let mut queue_writer = store.pool.begin().await.unwrap();
            let queue = json!({"schema_version":1,"session_id":"renew-session","revision":revision,
                "held":false,"reason":null,"entries":[]});
            sqlx::query("INSERT INTO docs(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value")
                .bind("followup_queue:renew-session").bind(store.seal(&queue).unwrap()).execute(&mut *queue_writer).await.unwrap();
            let renewed_store = store.clone();
            let (started, ready) = tokio::sync::oneshot::channel();
            let renewal = tokio::spawn(async move {
                started.send(()).unwrap();
                renewed_store
                    .renew_run_lease("renew-run", "renew-generation", "renew-owner", epoch)
                    .await
            });
            ready.await.unwrap();
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            assert!(
                !renewal.is_finished(),
                "Renewal must wait behind an existing writer, not fail a read-to-write upgrade"
            );
            queue_writer.commit().await.unwrap();
            assert!(
                tokio::time::timeout(std::time::Duration::from_secs(10), renewal)
                    .await
                    .unwrap()
                    .unwrap()
                    .unwrap()
            );
            assert_eq!(
                store.followup_queue("renew-session").await.unwrap()["revision"],
                revision
            );
            assert_eq!(
                store.get("run:renew-run").await.unwrap().unwrap()["generation"],
                "renew-generation"
            );
        }
    }

    /// Verify command acknowledgment, takeover and lease expiry preserve exactly one authorized terminal publication.
    #[tokio::test]
    async fn command_ack_and_lease_takeover_fence_terminal_publication() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        if store.account_by_id("admin").await.unwrap().is_none() {
            store
                .create_admin_account("root", "long-hash-placeholder", "generation")
                .await
                .unwrap();
        }

        store
            .put(
                "session:s1",
                &json!({"id":"s1","agent_id":"shared_default","status":"active"}),
            )
            .await
            .unwrap();
        let run = json!({"id":"r1","session_id":"s1","status":"queued","generation":"",
            "input":[],"turns":1,"updated_at":1});
        store
            .atomic_docs_event(
                vec![
                    ("run:r1".into(), run.clone()),
                    (
                        "receipt:message:s1:one".into(),
                        json!({"result":{"run_id":"r1"}}),
                    ),
                ],
                "s1",
                "message",
                &json!({"role":"user","content":"hello","run_id":"r1"}),
            )
            .await
            .unwrap();
        assert_eq!(store.acknowledge_loop_commands().await.unwrap(), 1);
        assert_eq!(store.acknowledge_loop_commands().await.unwrap(), 0);
        let mut first = store.get("run:r1").await.unwrap().unwrap();
        assert!(store
            .claim_run(&mut first, "loop-a", "generation-a")
            .await
            .unwrap());
        let mut stale_http = first.clone();
        first["pending"] = json!({"state":"executing","name":"file_write"});
        store
            .save_run(&mut first, "run_status", &json!({}))
            .await
            .unwrap();
        stale_http["status"] = json!("stopped");
        assert!(store
            .save_run(&mut stale_http, "run_status", &json!({}))
            .await
            .is_err());
        assert_eq!(
            store.get("run:r1").await.unwrap().unwrap()["pending"]["state"],
            "executing"
        );
        let rejected = store
            .atomic_docs_event(
                vec![
                    ("run:r1".into(), stale_http.clone()),
                    ("receipt:run:r1:cancel:stale".into(), json!({"result":{}})),
                ],
                "s1",
                "run_status",
                &json!({"id":"r1","status":"stopped"}),
            )
            .await;
        assert!(rejected.is_err());
        assert!(store
            .get("receipt:run:r1:cancel:stale")
            .await
            .unwrap()
            .is_none());
        first["status"] = json!("queued");
        store
            .save_run(&mut first, "run_status", &json!({}))
            .await
            .unwrap();
        let mut second = store.get("run:r1").await.unwrap().unwrap();
        assert!(store
            .claim_run(&mut second, "loop-b", "generation-b")
            .await
            .unwrap());
        sqlx::query("UPDATE run_index SET lease_expires_at=0 WHERE id='r1'")
            .execute(&store.pool)
            .await
            .unwrap();
        let mut expired = second.clone();
        expired["status"] = json!("completed");
        assert!(store
            .save_run(
                &mut expired,
                "model_output",
                &json!({"output":[],"terminal_text":"expired"})
            )
            .await
            .is_err());
        sqlx::query("UPDATE run_index SET lease_expires_at=strftime('%s','now')+30 WHERE id='r1'")
            .execute(&store.pool)
            .await
            .unwrap();
        first["status"] = json!("completed");
        assert!(store
            .save_run(
                &mut first,
                "model_output",
                &json!({"output":[],"terminal_text":"stale"})
            )
            .await
            .is_err());
        let policy = crate::workflow::Policy::resolve(None).unwrap();
        crate::publication::terminal(&store, &mut second, &[], "accepted", &policy)
            .await
            .unwrap();
        crate::publication::terminal(&store, &mut second, &[], "accepted", &policy)
            .await
            .unwrap();
        let chat_count: i64 =
            sqlx::query_scalar("SELECT count(*) FROM chat WHERE terminal_run_id='r1'")
                .fetch_one(&store.pool)
                .await
                .unwrap();
        let outbox_count: i64 =
            sqlx::query_scalar("SELECT count(*) FROM publication_outbox WHERE run_id='r1'")
                .fetch_one(&store.pool)
                .await
                .unwrap();
        assert_eq!((chat_count, outbox_count), (1, 1));
        let observer = Store::open(root.path()).await.unwrap();
        assert_eq!(
            observer.get("run:r1").await.unwrap().unwrap()["status"],
            "completed"
        );
    }
    /// Status-only saves must leave large history ciphertext untouched, while
    /// append and replacement publish complete recovery state atomically.
    #[tokio::test]
    async fn recovery_input_deltas_survive_reopen_and_reject_incomplete_rows() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .put(
                "session:s",
                &json!({"id":"s","agent_id":"shared_default","status":"active"}),
            )
            .await
            .unwrap();
        let mut run = json!({"id":"delta","session_id":"s","status":"queued",
            "input":[{"role":"user","content":"雪".repeat(1000)}]});
        store.put("run:delta", &run).await.unwrap();
        let original: Vec<u8> = sqlx::query_scalar(
            "SELECT item FROM recovery_input WHERE run_id='delta' AND ordinal=0",
        )
        .fetch_one(&store.pool)
        .await
        .unwrap();
        store
            .save_run(&mut run, "run_status", &json!({}))
            .await
            .unwrap();
        let unchanged: Vec<u8> = sqlx::query_scalar(
            "SELECT item FROM recovery_input WHERE run_id='delta' AND ordinal=0",
        )
        .fetch_one(&store.pool)
        .await
        .unwrap();
        assert_eq!(original, unchanged);
        run["input"]
            .as_array_mut()
            .unwrap()
            .push(json!({"type":"function_call_output","call_id":"c","output":"ok"}));
        store
            .save_run(&mut run, "tool_result", &json!({}))
            .await
            .unwrap();
        let reopened = Store::open(root.path()).await.unwrap();
        assert_eq!(reopened.get("run:delta").await.unwrap().unwrap(), run);
        assert_eq!(reopened.list("run:").await.unwrap(), vec![run.clone()]);
        let raw: Vec<u8> = sqlx::query_scalar("SELECT value FROM docs WHERE key='run:delta'")
            .fetch_one(&store.pool)
            .await
            .unwrap();
        let metadata = store.unseal(&raw).unwrap();
        assert!(metadata.get("input").is_none());
        assert_eq!(metadata["_recovery_input"]["count"], 2);
        // A failed terminal save must roll back metadata and any item changes.
        let before = run.clone();
        run["status"] = json!("completed");
        run["turns"] = json!(1);
        assert!(store
            .save_run(
                &mut run,
                "model_output",
                &json!({"output":[],"terminal_text":""})
            )
            .await
            .is_err());
        assert_eq!(store.get("run:delta").await.unwrap().unwrap(), before);
        run = before;
        run["input"] = json!([{"role":"user","content":"replacement"}]);
        store
            .save_run(&mut run, "run_status", &json!({}))
            .await
            .unwrap();
        assert_eq!(store.get("run:delta").await.unwrap().unwrap(), run);
        sqlx::query("DELETE FROM recovery_input WHERE run_id='delta'")
            .execute(&store.pool)
            .await
            .unwrap();
        assert!(store
            .get("run:delta")
            .await
            .unwrap_err()
            .to_string()
            .contains("Incomplete recovery"));
        // RECOVERY-WRITE-REGRESSION: corruption cannot be healed by a status save.
        assert!(store
            .save_run(&mut run, "run_status", &json!({}))
            .await
            .is_err());
        store.delete("run:delta").await.unwrap();
        assert!(store.get("run:delta").await.unwrap().is_none());
        assert_eq!(
            sqlx::query_scalar::<_, i64>(
                "SELECT COUNT(*) FROM recovery_input WHERE run_id='delta'"
            )
            .fetch_one(&store.pool)
            .await
            .unwrap(),
            0
        );
    }

    /// Verify old inline input remains readable and upgrades through the normal checkpoint writer.
    #[tokio::test]
    async fn legacy_inline_recovery_remains_readable_and_upgrades_on_save() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .put(
                "session:s",
                &json!({"id":"s","agent_id":"shared_default","status":"active"}),
            )
            .await
            .unwrap();
        let mut run = json!({"id":"legacy-input","session_id":"s","status":"queued","input":[{"role":"user","content":"old"}]});
        sqlx::query("INSERT INTO docs(key,value) VALUES('run:legacy-input',?)")
            .bind(store.seal(&run).unwrap())
            .execute(&store.pool)
            .await
            .unwrap();
        assert_eq!(store.get("run:legacy-input").await.unwrap().unwrap(), run);
        store
            .save_run(&mut run, "run_status", &json!({}))
            .await
            .unwrap();
        assert_eq!(store.get("run:legacy-input").await.unwrap().unwrap(), run);
    }

    /// RECOVERY-HASH-REGRESSION: streaming and buffered hashes agree for nested
    /// objects, escapes, Unicode, numeric values, empty input and large results.
    #[test]
    fn recovery_streaming_digest_matches_compact_json() {
        for item in [
            Value::Null,
            json!([]),
            json!({"text":"雪\n\"", "nested":[true,1,1.25]}),
            json!({"output":"x".repeat(100_000)}),
        ] {
            assert_eq!(
                recovery_item_digest(&item).unwrap(),
                recovery_digest(&serde_json::to_vec(&item).unwrap())
            );
        }
    }

    /// RECOVERY-MANIFEST-REGRESSION: exercise old split records, authenticated
    /// commitments, corruption rejection, and rollback using temporary state only.
    #[tokio::test]
    async fn recovery_manifest_upgrades_legacy_split_and_rejects_corruption() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .put(
                "session:s",
                &json!({"id":"s","agent_id":"shared_default","status":"active"}),
            )
            .await
            .unwrap();
        let mut run = json!({"id":"manifest","session_id":"s","status":"queued",
            "input":[{"role":"user","content":"雪"},{"role":"assistant","content":"reply"}]});
        store.put("run:manifest", &run).await.unwrap();
        let raw: Vec<u8> = sqlx::query_scalar("SELECT value FROM docs WHERE key='run:manifest'")
            .fetch_one(&store.pool)
            .await
            .unwrap();
        let mut legacy = store.unseal(&raw).unwrap();
        legacy["_recovery_input"]
            .as_object_mut()
            .unwrap()
            .remove("manifest");
        sqlx::query("UPDATE docs SET value=? WHERE key='run:manifest'")
            .bind(store.seal(&legacy).unwrap())
            .execute(&store.pool)
            .await
            .unwrap();
        let before: Vec<Vec<u8>> = sqlx::query_scalar(
            "SELECT item FROM recovery_input WHERE run_id='manifest' ORDER BY ordinal",
        )
        .fetch_all(&store.pool)
        .await
        .unwrap();
        assert_eq!(store.get("run:manifest").await.unwrap().unwrap(), run);
        store
            .save_run(&mut run, "run_status", &json!({}))
            .await
            .unwrap();
        let metadata_raw: Vec<u8> =
            sqlx::query_scalar("SELECT value FROM docs WHERE key='run:manifest'")
                .fetch_one(&store.pool)
                .await
                .unwrap();
        let metadata = store.unseal(&metadata_raw).unwrap();
        assert_eq!(
            metadata["_recovery_input"]["manifest"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        let after: Vec<Vec<u8>> = sqlx::query_scalar(
            "SELECT item FROM recovery_input WHERE run_id='manifest' ORDER BY ordinal",
        )
        .fetch_all(&store.pool)
        .await
        .unwrap();
        assert_eq!(before, after);
        // A valid ciphertext from another ordinal must also fail, not just junk.
        for damaged in [vec![0u8; 10], before[1].clone()] {
            sqlx::query("UPDATE recovery_input SET item=? WHERE run_id='manifest' AND ordinal=0")
                .bind(damaged)
                .execute(&store.pool)
                .await
                .unwrap();
            assert!(store.get("run:manifest").await.is_err());
            let revision = run["revision"].clone();
            assert!(store
                .save_run(&mut run, "run_status", &json!({}))
                .await
                .is_err());
            assert_eq!(run["revision"], revision);
            let retained: Vec<u8> =
                sqlx::query_scalar("SELECT value FROM docs WHERE key='run:manifest'")
                    .fetch_one(&store.pool)
                    .await
                    .unwrap();
            assert_eq!(metadata_raw, retained);
        }
        sqlx::query("UPDATE recovery_input SET item=? WHERE run_id='manifest' AND ordinal=0")
            .bind(&before[0])
            .execute(&store.pool)
            .await
            .unwrap();
        let mut malformed = metadata.clone();
        malformed["_recovery_input"]["manifest"] = json!([]);
        sqlx::query("UPDATE docs SET value=? WHERE key='run:manifest'")
            .bind(store.seal(&malformed).unwrap())
            .execute(&store.pool)
            .await
            .unwrap();
        assert!(store.get("run:manifest").await.is_err());
        assert!(store
            .save_run(&mut run, "run_status", &json!({}))
            .await
            .is_err());
    }

    /// One retained LRU serves all accounts; identical session IDs remain isolated.
    #[tokio::test]
    async fn shared_context_cache_is_account_scoped_and_reconfiguration_is_global() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        // Fixture-only account creation; exercise the real lazy user-handle path.
        sqlx::query("INSERT INTO user_accounts(user_id,username,value) VALUES('other','other',?)")
            .bind(
                store
                    .seal(&json!({"user_id":"other","username":"other"}))
                    .unwrap(),
            )
            .execute(&store.app_pool)
            .await
            .unwrap();
        let other = store.for_user("other").await.unwrap();
        assert!(Arc::ptr_eq(&store.context_cache, &other.context_cache));
        for (handle, text) in [(&store, "admin text"), (&other, "other text")] {
            handle.put("session:s",&json!({"id":"s","checkpoint_input":[{"role":"user","content":text}],"checkpoint_through":0})).await.unwrap();
            assert_eq!(handle.context("s").await.unwrap()[0]["content"], text);
        }
        assert_eq!(
            store.context("s").await.unwrap()[0]["content"],
            "admin text"
        );
        other
            .put(
                "session:s",
                &json!({"id":"s","checkpoint_input":[],"checkpoint_through":0}),
            )
            .await
            .unwrap();
        assert!(store
            .context_cache
            .lock()
            .unwrap()
            .get(&store.context_cache_key("s"), 0, 0)
            .is_some());
        other.configure_cache(0);
        assert!(store
            .context_cache
            .lock()
            .unwrap()
            .get(&store.context_cache_key("s"), 0, 0)
            .is_none());
        assert_eq!(
            store.context("s").await.unwrap()[0]["content"],
            "admin text"
        );
        assert!(store
            .context_cache
            .lock()
            .unwrap()
            .get(&store.context_cache_key("s"), 0, 0)
            .is_none());
    }
}

#[cfg(test)]
mod recovery_measurements {
    use super::*;
    // RECOVERY-SAVE-BENCHMARK: opt-in, temporary encrypted state only. Measure
    // real transactional saves and reopen, not provider latency or total RSS.
    #[tokio::test]
    #[ignore = "repeatable recovery timing fixture"]
    async fn repeated_recovery_save_measurement() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        let input = (0..512)
            .map(|i| json!({"role":"user","content":format!("{i}:{}","x".repeat(100))}))
            .collect::<Vec<_>>();
        let mut run =
            json!({"id":"bench","session_id":"bench-session","status":"queued","input":input});
        store.put("run:bench", &run).await.unwrap();
        let original: Vec<Vec<u8>> = sqlx::query_scalar(
            "SELECT item FROM recovery_input WHERE run_id='bench' ORDER BY ordinal",
        )
        .fetch_all(&store.pool)
        .await
        .unwrap();
        let start = std::time::Instant::now();
        for i in 0..50 {
            run["updated_at"] = json!(i);
            store
                .save_run(&mut run, "run_status", &json!({}))
                .await
                .unwrap();
        }
        let elapsed = start.elapsed();
        let retained: Vec<Vec<u8>> = sqlx::query_scalar(
            "SELECT item FROM recovery_input WHERE run_id='bench' ORDER BY ordinal",
        )
        .fetch_all(&store.pool)
        .await
        .unwrap();
        assert_eq!(original, retained);
        let start = std::time::Instant::now();
        let reopened = Store::open(root.path()).await.unwrap();
        assert_eq!(reopened.get("run:bench").await.unwrap().unwrap(), run);
        println!("recovery measurement: items=512 status_saves=50 save_total={elapsed:?} reopen_and_read={:?} unchanged_ciphertext_rows=512",start.elapsed());
    }
}

#[cfg(test)]
mod admin_storage_policy_tests {
    use super::*;
    /// Write an isolated administrator encryption policy for plaintext-envelope compatibility tests.
    fn configure(root: &Path, enabled: bool) {
        std::fs::create_dir_all(root.join("config")).unwrap();
        std::fs::write(
            root.join("config/storage-settings.json"),
            serde_json::to_vec(&json!({"admin_database_encryption":{"enabled":enabled}})).unwrap(),
        )
        .unwrap();
    }
    /// Verify live administrator plaintext policy changes preserve authentication and never weaken other storage planes.
    #[tokio::test]
    async fn admin_plaintext_is_scoped_authenticated_and_backward_compatible() {
        let root = tempfile::tempdir().unwrap();
        let old = Store::open(root.path()).await.unwrap();
        let value = json!({"private":"readable admin fixture"});
        old.put("memory:old", &value).await.unwrap();
        configure(root.path(), false);
        let store = Store::open(root.path()).await.unwrap();
        assert_eq!(store.get("memory:old").await.unwrap(), Some(value.clone()));
        store.put("memory:new", &value).await.unwrap();
        let raw: Vec<u8> = sqlx::query_scalar("SELECT value FROM docs WHERE key='memory:new'")
            .fetch_one(&store.pool)
            .await
            .unwrap();
        let mut envelope: Value = serde_json::from_slice(&raw).unwrap();
        assert_eq!(envelope["value"], value);
        configure(root.path(), true);
        store.put("memory:live_encrypted", &value).await.unwrap();
        let live_encrypted: Vec<u8> =
            sqlx::query_scalar("SELECT value FROM docs WHERE key='memory:live_encrypted'")
                .fetch_one(&store.pool)
                .await
                .unwrap();
        assert!(serde_json::from_slice::<Value>(&live_encrypted).is_err());
        configure(root.path(), false);
        store.put("memory:live_plaintext", &value).await.unwrap();
        let live_plaintext: Vec<u8> =
            sqlx::query_scalar("SELECT value FROM docs WHERE key='memory:live_plaintext'")
                .fetch_one(&store.pool)
                .await
                .unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&live_plaintext).unwrap()["value"],
            value
        );
        envelope["value"]["private"] = json!("tampered");
        assert!(store
            .unseal(&serde_json::to_vec(&envelope).unwrap())
            .is_err());
        store.put("credential:fixture", &value).await.unwrap();
        let secret: Vec<u8> =
            sqlx::query_scalar("SELECT value FROM docs WHERE key='credential:fixture'")
                .fetch_one(&store.models_pool)
                .await
                .unwrap();
        assert!(serde_json::from_slice::<Value>(&secret).is_err());
        store.put("agent:shared_default", &value).await.unwrap();
        let agent: Vec<u8> =
            sqlx::query_scalar("SELECT value FROM docs WHERE key='agent:shared_default'")
                .fetch_one(&store.agent_pool)
                .await
                .unwrap();
        assert!(serde_json::from_slice::<Value>(&agent).is_err());
        let mut other = store.clone();
        other.user_id = "other".into();
        assert!(
            serde_json::from_slice::<Value>(&other.encode_user_record(&value).unwrap()).is_err()
        );
        assert!(serde_json::from_slice::<Value>(&store.seal(&value).unwrap()).is_err());
        configure(root.path(), true);
        let reopened = Store::open(root.path()).await.unwrap();
        assert_eq!(
            reopened.get("memory:new").await.unwrap(),
            Some(value.clone())
        );
        reopened
            .put("memory:encrypted_again", &value)
            .await
            .unwrap();
        let raw: Vec<u8> =
            sqlx::query_scalar("SELECT value FROM docs WHERE key='memory:encrypted_again'")
                .fetch_one(&reopened.pool)
                .await
                .unwrap();
        assert!(serde_json::from_slice::<Value>(&raw).is_err());
    }
    /// Verify an invalid encryption-policy type prevents storage initialization.
    #[tokio::test]
    async fn invalid_admin_storage_policy_fails_closed() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("config")).unwrap();
        std::fs::write(
            root.path().join("config/storage-settings.json"),
            br#"{"admin_database_encryption":{"enabled":"false"}}"#,
        )
        .unwrap();
        assert!(Store::open(root.path()).await.is_err());
    }
}

// Storage primitives decode through this handle's agent key and plaintext policy.
impl webagent_storage::ScopedCodec for Store {
    fn seal(&self, value: &Value) -> Result<Vec<u8>> {
        StoreCore::seal(self, value)
    }
    fn unseal(&self, data: &[u8]) -> Result<Value> {
        StoreCore::unseal(self, data)
    }
    fn encode_user_record(&self, value: &Value) -> Result<Vec<u8>> {
        StoreCore::encode_user_record(self, value)
    }
}

// The codec itself lives on StoreCore in host-core; Store forwards for modules bound to it.
impl webagent_access::storage::RecordCodec for Store {
    fn seal(&self, value: &Value) -> Result<Vec<u8>> {
        self.core.seal(value)
    }
    fn unseal(&self, value: &[u8]) -> Result<Value> {
        self.core.unseal(value)
    }
    fn encode_application(&self, value: &Value) -> Result<Vec<u8>> {
        webagent_access::storage::RecordCodec::encode_application(&self.core, value)
    }
    fn seal_agent(&self, value: &Value) -> Result<Vec<u8>> {
        self.core.seal_agent(value)
    }
    fn unseal_agent(&self, value: &[u8]) -> Result<Value> {
        self.core.unseal_agent(value)
    }
    fn seal_agent_for(&self, agent: &str, value: &Value) -> Result<Vec<u8>> {
        self.core.seal_agent_for(agent, value)
    }
    fn unseal_agent_for(&self, agent: &str, value: &[u8]) -> Result<Value> {
        self.core.unseal_agent_for(agent, value)
    }
    fn session_record_in<'a>(
        &'a self,
        connection: &'a mut sqlx::SqliteConnection,
        sid: &'a str,
    ) -> impl std::future::Future<Output = Result<Option<Value>>> + Send + 'a {
        StoreCore::session_record_in(self, connection, sid)
    }
}
impl Store {
    pub(crate) fn access_repository(&self) -> webagent_access::storage::Repository<'_, Self> {
        webagent_access::storage::Repository::new(
            &self.root,
            &self.app_pool,
            &self.agent_pool,
            &self.agent_id,
            &self.user_id,
            self,
        )
    }
}

impl webagent_models::storage::RuntimeStorage for Store {
    fn models_pool(&self) -> &SqlitePool {
        &self.models_pool
    }
    fn models_seal(&self, value: &Value) -> Result<Vec<u8>> {
        self.models_cipher.seal(value)
    }
    fn models_unseal(&self, data: &[u8]) -> Result<Value> {
        self.models_cipher.unseal(data)
    }
    fn user_models<'a>(
        &'a self,
        user: &'a str,
    ) -> impl std::future::Future<Output = Result<webagent_models::storage::UserModels>> + Send + 'a
    {
        async move {
            let (pool, cipher) = StoreCore::user_models_db(self, user).await?;
            let opener = cipher.clone();
            Ok(webagent_models::storage::UserModels::new(
                user,
                pool,
                move |value| cipher.seal(value),
                move |data| opener.unseal(data),
            ))
        }
    }
    fn agent_pool<'a>(
        &'a self,
        agent: &'a str,
    ) -> impl std::future::Future<Output = Result<SqlitePool>> + Send + 'a {
        async move {
            if !access::valid_agent_id(agent) {
                return Err(anyhow!("Invalid agent identity"));
            }
            // Catalog transactions already hold an app connection; initialized handles avoid pool reentry.
            if let Some(pool) = self.agent_states.read().await.get(agent).cloned() {
                return Ok(pool);
            }
            Ok(self.for_agent(agent).await?.agent_pool.clone())
        }
    }
    fn user_pool<'a>(
        &'a self,
        user: &'a str,
    ) -> impl std::future::Future<Output = Result<SqlitePool>> + Send + 'a {
        async move { Ok(self.for_user(user).await?.pool.clone()) }
    }
    /// Read through that agent's own view, so its records decode with its key.
    fn agent_document<'a>(
        &'a self,
        agent: &'a str,
        key: &'a str,
    ) -> impl std::future::Future<Output = Result<Option<Value>>> + Send + 'a {
        async move {
            let view = self.for_agent(agent).await?;
            let raw: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
                .bind(key)
                .fetch_optional(&view.agent_pool)
                .await?;
            raw.map(|raw| StoreCore::unseal(&view, &raw)).transpose()
        }
    }
}
impl Store {
    pub(crate) fn models_repository(&self) -> webagent_models::storage::Repository<'_, Self> {
        webagent_models::storage::Repository::new(
            &self.root,
            &self.app_pool,
            &self.agent_pool,
            &self.agent_id,
            &self.user_id,
            self,
        )
    }
}

impl webagent_manager::storage::RecordEffects for Store {
    fn unseal_agent(&self, agent: &str, bytes: &[u8]) -> Result<Value> {
        StoreCore::unseal_agent_for(self, agent, bytes)
    }
    fn unseal(&self, value: &[u8]) -> Result<Value> {
        StoreCore::unseal(self, value)
    }
    fn encode_user_record(&self, value: &Value) -> Result<Vec<u8>> {
        StoreCore::encode_user_record(self, value)
    }
    fn public_usage(&self, value: &Value) -> Value {
        crate::usage::public(value)
    }
    fn record_usage(&self, record: &mut Value, response: &Value) {
        crate::usage::record(record, response)
    }
    async fn agent_pool<'a>(&'a self, id: &'a str) -> Result<SqlitePool> {
        Ok(self.for_agent(id).await?.agent_pool.clone())
    }
    async fn list_documents<'a>(&'a self, prefix: &'a str) -> Result<Vec<Value>> {
        self.list(prefix).await
    }
    async fn read_document<'a>(&'a self, key: &'a str) -> Result<Option<Value>> {
        self.get(key).await
    }
    async fn requester_claim_ready<'a>(&'a self, run: &'a Value) -> Result<bool> {
        Store::requester_claim_ready(self, run).await
    }
    async fn participation_allows_run<'a>(&'a self, run: &'a Value) -> Result<bool> {
        Store::participation_allows_run(self, run).await
    }
    async fn reconcile_requester_slots(&self) -> Result<()> {
        Store::reconcile_requester_slots(self).await
    }
    async fn require_active_session_in<'a, 'c>(
        &'a self,
        tx: &'a mut sqlx::Transaction<'c, sqlx::Sqlite>,
        sid: &'a str,
    ) -> Result<()>
    where
        'c: 'a,
    {
        self.require_active_session(tx, sid).await
    }
    async fn write_document_in<'a, 'c>(
        &'a self,
        tx: &'a mut sqlx::Transaction<'c, sqlx::Sqlite>,
        key: &'a str,
        value: &'a Value,
    ) -> Result<()>
    where
        'c: 'a,
    {
        self.write_document(tx, key, value).await
    }
    async fn admit_message_in<'a, 'c>(
        &'a self,
        tx: &'a mut sqlx::Transaction<'c, sqlx::Sqlite>,
        id: &'a str,
        sid: &'a str,
        run: &'a Value,
        message: &'a Value,
        command_id: &'a str,
    ) -> Result<()>
    where
        'c: 'a,
    {
        self.require_active_session(tx, sid).await?;
        self.require_participation(tx, run).await?;
        let count:i64=sqlx::query_scalar("SELECT COUNT(*) FROM run_index WHERE session_id=? AND status NOT IN ('completed','cancelled','failed','parked')")
                .bind(sid).fetch_one(&mut **tx).await?;
        if count != 0 {
            return Err(anyhow!("Session already has unresolved work"));
        }
        self.write_document(tx, &format!("run:{id}"), run).await?;
        self.index_run(tx, run).await?;
        self.write_document(
            tx,
            &format!("message_meta:{id}"),
            &json!({"author_id":message["author_id"],"context_eligible":true,"queued":false}),
        )
        .await?;
        // Naming begins only after the manager admits the message.
        self.begin_session_naming(tx, sid, id, message).await?;
        let text = message["context_content"]
            .as_str()
            .or_else(|| message["content"].as_str())
            .ok_or_else(|| anyhow!("Review message missing"))?;
        self.insert_interaction(tx, sid, id, "user", &json!({"role":"user","content":text}))
            .await?;
        sqlx::query("INSERT INTO loop_commands(command_id,run_id,schema_version,kind,payload,created_at) VALUES(?,?,1,'message',?,strftime('%s','now'))")
                .bind(command_id).bind(id).bind(self.encode_user_record(&json!({"schema_version":1,"run_id":id,"kind":"message","status":"queued"}))?)
                .execute(&mut **tx).await?;
        Ok(())
    }
}

impl webagent_webapp::preferences::RecordCodec for Store {
    fn encode_user_record(&self, value: &Value) -> Result<Vec<u8>> {
        StoreCore::encode_user_record(self, value)
    }
    fn unseal(&self, value: &[u8]) -> Result<Value> {
        StoreCore::unseal(self, value)
    }
}

#[cfg(test)]
mod core_private_namespace_tests {
    use super::*;
    #[tokio::test]
    async fn core_records_route_to_the_current_user_database() {
        let (_root, app) = crate::runtime_tests::fixture_uninitialized().await;
        let first = app
            .store
            .create_user_account("core-first", "fixture-password-hash-placeholder")
            .await
            .unwrap();
        let second = app
            .store
            .create_user_account("core-second", "fixture-password-hash-placeholder")
            .await
            .unwrap();
        let first = app
            .store
            .for_user(first["user_id"].as_str().unwrap())
            .await
            .unwrap();
        let second = app
            .store
            .for_user(second["user_id"].as_str().unwrap())
            .await
            .unwrap();
        for prefix in [
            "core_visual:",
            "core_vault:",
            "receipt:core_vault:",
            "receipt:core_image:",
            "core_tool:",
            "core_profile:",
            "core_rating:",
            "core_webhook:",
            "core_webhook_log:",
            "core_spawn_origin:",
            "base_tasks:",
            "base_component:",
            "receipt:base:",
        ] {
            let key = format!("{prefix}same-id");
            first.put(&key, &json!({"owner":"first"})).await.unwrap();
            assert_eq!(first.get(&key).await.unwrap().unwrap()["owner"], "first");
            assert!(second.get(&key).await.unwrap().is_none(), "{prefix}");
            assert_eq!(first.list(prefix).await.unwrap().len(), 1);
            assert!(second.list(prefix).await.unwrap().is_empty());
            let leaked: i64 = sqlx::query_scalar("SELECT count(*) FROM docs WHERE key=?")
                .bind(key)
                .fetch_one(&app.store.app_pool)
                .await
                .unwrap();
            assert_eq!(leaked, 0);
        }
    }
}

#[cfg(test)]
mod run_save_shared_read_tests;
