//! Storage-owned record methods of the storage handle, compiled outside the root package so a
//! root change does not recompile them. [`StorageStore`] wraps the shared [`StoreCore`]; the
//! root `Store` dereferences to it, so callers keep calling these methods on `Store`.
//!
//! Only methods that need nothing beyond the core's pools, codec and other module crates live
//! here. Methods that reach root-compiled host code (chat, access, files, notifications) or the
//! Engine port implementations stay on the root `Store` in `src/storage/`.
use anyhow::Result;
use serde_json::Value;
use std::ops::{Deref, DerefMut};
use webagent_host_core::StoreCore;
pub use webagent_storage::codec::NoAgentKeyYet;
pub use webagent_storage::{agent_short_names, agent_start, agent_stop, fault};

pub mod account_levels;
pub mod activity;
pub mod agent_memberships;
pub mod agent_pages;
pub mod agent_plane;
pub mod agent_profile;
pub mod agent_records;
pub mod app_pages;
pub mod base_task;
pub mod chat_reads;
pub mod execution_metadata;
pub mod guest_archives;
pub mod mode_names;
pub mod own_skills;
pub mod prompt_slots;
pub mod prompt_versions;
pub mod publication;
pub mod reasoning_cleanup;
pub mod requester_quota;
pub mod review;
pub mod review_outcomes;
pub mod review_usage;
pub mod scan;
pub mod session_migrations;
pub mod user_plane;

/// The storage handle's resources and primitives ([`StoreCore`], reached through `Deref`) with
/// the storage-owned record methods of this crate.
#[derive(Clone)]
pub struct StorageStore {
    pub core: StoreCore,
}

impl Deref for StorageStore {
    type Target = StoreCore;
    fn deref(&self) -> &StoreCore {
        &self.core
    }
}

impl DerefMut for StorageStore {
    fn deref_mut(&mut self) -> &mut StoreCore {
        &mut self.core
    }
}

// Chat-codec consumers (Actions receipts, links and intents) seal through this handle's codec.
impl webagent_chat::RecordCodec for StorageStore {
    fn seal(&self, value: &Value) -> Result<Vec<u8>> {
        StoreCore::seal(self, value)
    }
    fn unseal(&self, value: &[u8]) -> Result<Value> {
        StoreCore::unseal(self, value)
    }
    fn encode_user_record(&self, value: &Value) -> Result<Vec<u8>> {
        StoreCore::encode_user_record(self, value)
    }
    fn session_record_in<'a>(
        &'a self,
        connection: &'a mut sqlx::SqliteConnection,
        sid: &'a str,
    ) -> impl std::future::Future<Output = Result<Option<Value>>> + Send + 'a {
        StoreCore::session_record_in(self, connection, sid)
    }
}

// Page preferences seal through this handle's codec.
impl webagent_webapp::preferences::RecordCodec for StorageStore {
    fn encode_user_record(&self, value: &Value) -> Result<Vec<u8>> {
        StoreCore::encode_user_record(self, value)
    }
    fn unseal(&self, value: &[u8]) -> Result<Value> {
        StoreCore::unseal(self, value)
    }
}

/// Open a storage authority and add the notification tables its plane stages.
pub async fn open_pool(
    path: &std::path::Path,
    events: bool,
    runs: bool,
) -> Result<sqlx::SqlitePool> {
    let pool = webagent_storage::pool::open_pool(path, events, runs).await?;
    if events {
        let plane = if runs {
            webagent_notifications::Plane::User
        } else {
            webagent_notifications::Plane::Application
        };
        webagent_notifications::schema(&pool, plane).await?;
    }
    Ok(pool)
}
