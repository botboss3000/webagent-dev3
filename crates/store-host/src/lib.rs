//! The storage core on [`StorageStore`] (root split P2b): chat session, participation, naming,
//! messaging, follow-up, main-notes and history records; files usage and history retention;
//! the engine repository; and the storage handle's foreign port impls (engine, usage, models,
//! manager, codecs). These call each other in one cycle, so they live in one crate. Import the
//! area trait to call its methods on the root's `Store` (an alias of `StorageStore`).
// The test-support feature carries fault knobs (FAIL_AFTER_RESERVE) and test-only methods. Only
// the root's dev-dependency enables it, for unoptimized test builds; an optimized build with it
// on can only be a mistake, so it fails here instead of shipping the knobs.
#[cfg(all(feature = "test-support", not(debug_assertions)))]
compile_error!("webagent-store-host: test-support must not be enabled in an optimized build");
pub use webagent_host_core::StoreCore;
pub use webagent_storage_host::StorageStore;
/// The application's storage handle: the storage-host handle plus the storage core's records
/// (the area traits below) and the engine, usage, models and manager ports. Everything on
/// `StorageStore` is reached through `Deref`.
#[derive(Clone)]
pub struct Store(pub StorageStore);

impl std::ops::Deref for Store {
    type Target = StorageStore;
    fn deref(&self) -> &StorageStore {
        &self.0
    }
}

impl std::ops::DerefMut for Store {
    fn deref_mut(&mut self) -> &mut StorageStore {
        &mut self.0
    }
}

impl From<StorageStore> for Store {
    fn from(storage: StorageStore) -> Self {
        Self(storage)
    }
}

impl Store {
    /// Select an existing account database while sharing cache budgets and invalidation gates.
    pub async fn for_user(&self, user_id: &str) -> anyhow::Result<Self> {
        Ok(Self(self.0.for_user(user_id).await?))
    }
    /// `for_user` for a request's caller (see `StorageStore::for_identity`).
    pub async fn for_identity(
        &self,
        identity: &webagent_access::identity::Identity,
    ) -> anyhow::Result<Self> {
        Ok(Self(self.0.for_identity(identity).await?))
    }
    /// Select a registered agent database without changing the canonical user authority.
    pub async fn for_agent(&self, agent_id: &str) -> anyhow::Result<Self> {
        Ok(Self(self.0.for_agent(agent_id).await?))
    }
}

pub mod actions_ledger;
pub mod attachments;
pub mod background_tasks;
pub mod context_assets;
pub mod conversation_history;
pub mod deleted_cleanup;
pub mod engine;
pub mod followup_queue;
pub mod history_retention;
pub mod issue_consent;
pub mod kept_chats;
pub mod main_notes;
pub mod message_admission;
pub mod model_notices;
pub mod module_records;
pub mod naming;
pub mod own_messages;
pub mod participation;
pub mod review_context;
pub mod review_late;
pub mod review_outcome;
pub mod run_observation;
pub mod session;
pub mod session_messaging;
pub mod store;

// Shared imports of the moved modules (each has `use super::*`).
#[allow(unused_imports)]
use anyhow::{anyhow, bail, Result};
#[allow(unused_imports)]
use serde_json::{json, Value};
#[allow(unused_imports)]
use sqlx::{Row, SqlitePool};
#[allow(unused_imports)]
use std::path::Path;
#[allow(unused_imports)]
use std::{collections::HashMap, sync::Arc};
#[allow(unused_imports)]
use tokio::sync::RwLock;
#[allow(unused_imports)]
use webagent_access as access;
#[allow(unused_imports)]
use webagent_access_host_storage::{AccessPolicyStore, AccessRepositoryStore, AccountsInit};
#[allow(unused_imports)]
use webagent_accounts_host::AccountsStore;
#[allow(unused_imports)]
use webagent_actions_host_storage::ActionStore;
#[allow(unused_imports)]
use webagent_chat_host_storage::{ArtifactStore, SharedChatStore, TaskListStore};
#[allow(unused_imports)]
use webagent_files_host_storage::{AttachmentStoreExt, StorageLimitsStoreExt};
#[allow(unused_imports)]
use webagent_storage::{
    codec::{AgentKeys, Codec},
    docs,
    pool::UserPlane,
};
#[allow(unused_imports)]
use webagent_storage_host::open_pool;
#[allow(unused_imports)]
use webagent_storage_host::prompt_slots::{
    PROMPT_SLOT_CONTENT_MAX, PROMPT_SLOT_COUNT_MAX, PROMPT_SLOT_TOTAL_MAX,
};
#[allow(unused_imports)]
use {
    background_tasks::BackgroundTaskStoreExt, context_assets::ContextAssetsStoreExt,
    engine::EngineRepositoryExt, message_admission::ManagerStoreExt,
    module_records::ModuleRecordsStoreExt, store::StoreExt,
};
#[allow(unused_imports)]
use {
    naming::SessionNamingStoreExt, participation::ParticipationStoreExt,
    session::ChatSessionStoreExt, session_messaging::SessionMessagingStoreExt,
};
