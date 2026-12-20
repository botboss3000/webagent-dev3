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

pub mod account_levels;
pub mod activity;
pub mod agent_pages;
pub mod app_pages;
pub mod base_task;
pub mod execution_metadata;
pub mod mode_names;
pub mod own_skills;
pub mod reasoning_cleanup;
pub mod review;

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

// Page preferences seal through this handle's codec.
impl webagent_webapp::preferences::RecordCodec for StorageStore {
    fn encode_user_record(&self, value: &Value) -> Result<Vec<u8>> {
        StoreCore::encode_user_record(self, value)
    }
    fn unseal(&self, value: &[u8]) -> Result<Value> {
        StoreCore::unseal(self, value)
    }
}
