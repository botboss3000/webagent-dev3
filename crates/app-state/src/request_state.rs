//! The app as a request handler receives it (moved verbatim from the root's `ability_state.rs`):
//! one ability catalog pinned per request, the loop runtime settings re-read, and the API's catalog
//! and engine component adoption recorded. Every handler takes `State<App>` from here, never axum's
//! `State`, so a handler moved out of the root keeps this per-request behaviour.
use crate::App;
use anyhow::{anyhow, Result};
use axum::http::StatusCode;
use serde_json::{json, Value};
use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use webagent_host_core::ApiError;
use webagent_native_catalog::abilities;

/// Pin one catalog per request; authentication keeps its existing caller routing.
pub struct State<T>(pub T);
impl axum::extract::FromRequestParts<App> for State<App> {
    type Rejection = ApiError;
    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        state: &App,
    ) -> std::result::Result<Self, Self::Rejection> {
        let catalog = if let Some(snapshot) = parts.extensions.get::<Arc<abilities::Catalog>>() {
            snapshot.clone()
        } else {
            let snapshot = abilities::catalog(&state.abilities).map_err(|_| {
                tracing::error!("Published ability catalog unavailable");
                ApiError(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "Ability catalog unavailable".into(),
                )
            })?;
            parts.extensions.insert(snapshot.clone());
            snapshot
        };
        let mut app = state.clone();
        app.abilities = catalog;
        if let Ok(config) = webagent_native_catalog::runtime_config::Config::read(&app.runtime_path)
        {
            let mut previous = app.runtime.write().await;
            if previous.cache.context_budget_bytes != config.cache.context_budget_bytes {
                app.store.configure_cache(config.cache.context_budget_bytes);
            }
            *previous = config;
        }
        let _ = record_adoption(&app.store.root, "api", &app.abilities);
        let _ = webagent_engine::components::adoption(&app.store.root, "api");
        Ok(Self(app))
    }
}

/// The selected published release, when publication is configured (`V3_UI_ROOT`).
pub fn published_root() -> Option<PathBuf> {
    published_root_at(&PathBuf::from(std::env::var_os("V3_UI_ROOT")?)).ok()
}
fn published_root_at(ui: &std::path::Path) -> Result<PathBuf> {
    webagent_configuration::prompts::published_root_at(ui)
}

/// Atomically acknowledge the revision actually held by an API or loop catalog.
pub fn record_adoption(
    root: &std::path::Path,
    role: &str,
    catalog: &abilities::Catalog,
) -> Result<()> {
    let Some(selected) = published_root() else {
        return Ok(());
    };
    // A catalog holds the selected release either directly or as the live snapshot of
    // checkout ability edits laid over it (checked against that release before use).
    let loaded = catalog.snapshot_root();
    let holds_selected = loaded == selected.join("abilities")
        || loaded
            .parent()
            .and_then(webagent_abilities::live::built_on)
            .is_some_and(|base| base == selected);
    if !holds_selected {
        anyhow::bail!("Catalog adoption not confirmed");
    }
    let revision = selected
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|s| s.to_str())
        .ok_or_else(|| anyhow!("Invalid revision"))?;
    let engine = webagent_engine::components::catalog()?;
    let value = json!({"revision":revision,"catalog_version":catalog.version(),"engine_revision":engine.revision});
    let dir = root.join("publication");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("{role}.json"));
    if std::fs::read(&path)
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        == Some(value.clone())
    {
        return Ok(());
    }
    let mut file = tempfile::NamedTempFile::new_in(&dir)?;
    file.write_all(&serde_json::to_vec(&value)?)?;
    file.as_file().sync_all()?;
    file.persist(path).map_err(anyhow::Error::from)?;
    Ok(())
}
