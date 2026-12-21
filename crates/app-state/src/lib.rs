//! Application state shared by the HTTP handlers and the loop, outside the root package.

use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use tokio::sync::{Mutex, RwLock, Semaphore};
use tokio_util::sync::CancellationToken;
use webagent_host_core::key;
use webagent_storage_host::StorageStore;
use webagent_chat::shared::AccessKind;

/// Resolved conversation binding: who acts, whose storage holds the session, and how.
/// It implements the Engine `SessionBinding` port, so it lives beside that port's users.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SessionAccess {
    pub actor_id: String,
    pub owner_id: String,
    pub session_id: String,
    pub agent_id: String,
    pub kind: AccessKind,
}

impl SessionAccess {
    /// Owners and participants may write; observers may not.
    pub fn can_write(&self) -> bool {
        self.kind != AccessKind::Observer
    }

    pub fn is_owner(&self) -> bool {
        self.kind == AccessKind::Owner
    }
}

impl webagent_engine::runtime::ports::SessionBinding for SessionAccess {
    fn can_write(&self) -> bool {
        SessionAccess::can_write(self)
    }

    fn session_id(&self) -> &str {
        &self.session_id
    }
}

/// The application handle every HTTP handler and loop task holds (root split T3.0). Methods that
/// need the root package's code are the root's `AppExt` trait.
#[derive(Clone)]
pub struct App {
    pub runtime: Arc<RwLock<webagent_native_catalog::runtime_config::Config>>,
    pub runtime_path: PathBuf,
    pub compaction_config_path: PathBuf,
    pub store: StorageStore,
    // Authentication actor remains distinct from canonical conversation storage.
    pub chat_actor: Option<String>,
    pub chat_access: Option<SessionAccess>,
    /// The caller of the request this handle serves, set by the authentication middleware.
    pub identity: Option<Arc<webagent_access::identity::Identity>>,
    pub abilities: Arc<webagent_native_catalog::abilities::Catalog>,
    pub gate: Arc<webagent_gate::Gate>,
    pub provider: webagent_engine::model_client::Provider,
    pub refresh: Arc<Mutex<()>>,
    pub login: Arc<RwLock<Option<Value>>>,
    pub active: Arc<Mutex<HashMap<String, CancellationToken>>>,
    pub slots: Arc<Semaphore>,
    pub ready: Arc<AtomicBool>,
    pub stop: CancellationToken,
    pub login_attempts: webagent_accounts::LoginAttempts,
    pub control_dir: PathBuf,
    pub tool_socket: PathBuf,
    pub build_socket: PathBuf,
    pub secure: bool,
    pub chat_preferences_path: PathBuf,
    pub message_api_token_hash: Option<[u8; 32]>,
}

impl App {
    pub async fn run(&self, id: &str) -> Result<Value> {
        self.store
            .get(&key("run", id))
            .await?
            .ok_or_else(|| anyhow!("Run not found"))
    }
    /// LONG-RUN S1/S2: the run's fields for a reader that only looks and reads no `input`: the
    /// shared kept copy at the counter read now, or the run without its history
    /// (`StoreCore::run_fields`; it can never be saved).
    pub async fn run_fields(&self, id: &str) -> Result<std::sync::Arc<Value>> {
        webagent_host_core::StoreCore::run_fields(&self.store, &key("run", id))
            .await?
            .ok_or_else(|| anyhow!("Run not found"))
    }
    pub async fn shutoff(&self) -> Result<bool> {
        Ok(self
            .store
            .get("control")
            .await?
            .unwrap_or(json!({"shutoff":true}))["shutoff"]
            .as_bool()
            .unwrap_or(true))
    }
}
