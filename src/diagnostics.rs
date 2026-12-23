//! Optional installation hooks; the independent Diagnostics package owns recorder and server algorithms.
#[cfg(diagnostics_plugin)]
#[path = "diagnostics_plugin/mod.rs"]
mod installed;
#[cfg(diagnostics_plugin)]
pub(crate) use installed::*;
#[cfg(not(diagnostics_plugin))]
pub(crate) async fn init(_: &std::path::Path, _: &crate::Store, _: &str) {}
#[cfg(not(diagnostics_plugin))]
pub(crate) fn failure(_: &crate::Store, _: &serde_json::Value, _: &anyhow::Error, _: &str) {}
#[cfg(not(diagnostics_plugin))]
pub(crate) fn lifecycle(_: &str, _: serde_json::Value) {}
#[cfg(not(diagnostics_plugin))]
pub(crate) fn backend_error() {}
#[cfg(not(diagnostics_plugin))]
pub(crate) fn router() -> axum::Router<crate::App> {
    axum::Router::new()
}

#[cfg(not(diagnostics_plugin))]
pub(crate) async fn http_errors(
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    webagent_host_core::file_server_errors(request, next).await
}

#[cfg(not(diagnostics_plugin))]
pub(crate) fn provider_enabled(_: &crate::Store) -> bool {
    false
}
#[cfg(not(diagnostics_plugin))]
pub(crate) fn assembly(
    _: &crate::Store,
    _: &serde_json::Value,
    _: &crate::context_input::Request<'_>,
    _: &anyhow::Result<crate::context_assembly::Prepared<'_>>,
) -> Option<serde_json::Value> {
    None
}
#[cfg(not(diagnostics_plugin))]
pub(crate) fn validation(
    _: &crate::Store,
    _: &serde_json::Value,
    _: &'static str,
    _: &'static str,
) -> Option<serde_json::Value> {
    None
}
#[cfg(not(diagnostics_plugin))]
pub(crate) async fn context(
    _: &crate::Store,
    _: &str,
    _: &str,
    _: &str,
) -> Result<serde_json::Value, crate::ApiError> {
    Err(crate::ApiError(
        axum::http::StatusCode::NOT_FOUND,
        "Snapshot unavailable".into(),
    ))
}

#[cfg(not(diagnostics_plugin))]
pub(crate) fn summary(
    _: &crate::Store,
    _: &serde_json::Value,
    _: &crate::context_input::Request<'_>,
    _: &anyhow::Result<()>,
) -> Option<serde_json::Value> {
    None
}

#[cfg(not(diagnostics_plugin))]
pub(crate) fn background_router() -> axum::Router<crate::App> {
    axum::Router::new()
}

// The engine's RunObservation port is the storage core's; the plugin registers `committed` as
// its observer at init (`webagent_store_host::run_observation`).
