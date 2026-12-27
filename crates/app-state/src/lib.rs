//! Application state shared by the HTTP handlers and the loop, outside the root package.
mod request_state;
pub use request_state::{published_root, record_adoption, State};

use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use tokio::sync::{Mutex, RwLock, Semaphore};
use tokio_util::sync::CancellationToken;
use webagent_chat::shared::AccessKind;
use webagent_host_core::key;
use webagent_store_host::run_observation::ObservedRunSave;
use webagent_store_host::Store;

/// Resolved conversation binding: who acts, whose storage holds the session, and how.
/// It implements the Engine `SessionBinding` port, so it lives beside that port's users.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SessionAccess {
    pub actor_id: String,
    pub owner_id: String,
    pub session_id: String,
    pub agent_id: String,
    pub kind: AccessKind,
    /// The acting person's member level on the agent, for the controls they hold.
    #[serde(default)]
    pub viewer: webagent_chat::controls::Viewer,
    /// The part of the chat the acting person sees.
    pub history: webagent_access::chat_people::HistoryFrom,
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
    pub store: Store,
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
    /// [`person_only`] for the caller of the request this handle serves.
    pub fn person_only(&self) -> std::result::Result<(), webagent_host_core::ApiError> {
        let credential = self.identity.as_ref().map(|caller| caller.kind.name());
        person_only(&json!({"_credential": credential}))
    }
    /// Save the run and its public projection, telling the run observer about the write.
    pub async fn save(&self, run: &mut Value) -> Result<()> {
        // Terminal documents are immutable in storage. Preserve their last
        // timestamp so an idempotent save remains identical across seconds.
        if !matches!(
            run["status"].as_str(),
            Some("completed" | "cancelled" | "failed")
        ) || run["updated_at"].is_null()
        {
            run["updated_at"] = json!(webagent_host_core::now());
        }
        let public = webagent_run_presentation::public_run(run);
        self.store
            .save_run_observed(run, "run_status", &public)
            .await
    }
    /// As [`App::save`], for a recovery (override) save.
    pub async fn save_override(&self, run: &mut Value) -> Result<()> {
        run["updated_at"] = json!(webagent_host_core::now());
        let public = webagent_run_presentation::public_run(run);
        self.store
            .save_run_override_observed(run, "run_status", &public)
            .await
    }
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

// Small helpers every handler area uses (root split T3.3).
pub fn terminal(status: &str) -> bool {
    webagent_engine::runtime::failure::terminal(status)
}
pub fn status(run: &Value) -> &str {
    run["status"].as_str().unwrap_or("failed")
}
pub fn required<'a>(
    body: &'a Value,
    name: &str,
    max: usize,
) -> std::result::Result<&'a str, webagent_host_core::ApiError> {
    let s = body[name]
        .as_str()
        .ok_or_else(|| webagent_host_core::bad(&format!("{name} is required")))?;
    if s.is_empty() || s.len() > max {
        return Err(webagent_host_core::bad(&format!(
            "{name} has invalid length"
        )));
    }
    Ok(s)
}
pub fn default_session_mode() -> Value {
    webagent_engine::runtime::policy::default_session_mode()
}
pub fn default_session_abilities() -> Value {
    webagent_engine::runtime::policy::default_session_abilities()
}

/// Schedule a new guest's expiry check one day out (the guest retention pass reads it).
pub async fn guest_created(pool: &sqlx::SqlitePool, user: &str, now: u64) -> anyhow::Result<()> {
    webagent_engine::due::earlier(
        pool,
        user,
        webagent_accounts::guest_retention::GUEST_EXPIRY_DUE,
        now.saturating_add(86_400),
    )
    .await
}

/// Refuses an outside agent's connection where only the person may act. `identity` is the
/// request's identity document, for handlers whose app handle does not carry the caller.
pub fn person_only(identity: &Value) -> std::result::Result<(), webagent_host_core::ApiError> {
    use webagent_access::identity::{OUTSIDE_AGENT, PERSON_ONLY};
    if identity["_credential"] == OUTSIDE_AGENT {
        return Err(webagent_host_core::ApiError(
            axum::http::StatusCode::FORBIDDEN,
            PERSON_ONLY.into(),
        ));
    }
    Ok(())
}

/// The field of an identity document that names the one chat an opened handover page is for.
pub const PAGE_CHAT: &str = "_page_chat";

/// Refuses an opened handover page a chat other than its own. For the routes that name the
/// chat in the body; the sign-in layer checks the ones that name it in the address.
pub fn page_chat(
    identity: &Value,
    session: Option<&str>,
) -> std::result::Result<(), webagent_host_core::ApiError> {
    if !identity[PAGE_CHAT].is_null() && identity[PAGE_CHAT].as_str() != session {
        return Err(webagent_host_core::ApiError(
            axum::http::StatusCode::NOT_FOUND,
            "Session not found".into(),
        ));
    }
    Ok(())
}

/// The app scoped to an existing agent's database: not found when the agent is unknown.
pub async fn admin_agent_view(app: &App, id: &str) -> Result<App, webagent_host_core::ApiError> {
    let mut scoped = app.clone();
    scoped.store = app.store.for_agent(id).await.map_err(|_| {
        webagent_host_core::ApiError(axum::http::StatusCode::NOT_FOUND, "Agent not found".into())
    })?;
    let exists: Option<String> = sqlx::query_scalar("SELECT id FROM agents WHERE id=?")
        .bind(id)
        .fetch_optional(&scoped.store.agent_pool)
        .await
        .map_err(anyhow::Error::from)?;
    if exists.is_none() {
        return Err(webagent_host_core::ApiError(
            axum::http::StatusCode::NOT_FOUND,
            "Agent not found".into(),
        ));
    }
    Ok(scoped)
}
