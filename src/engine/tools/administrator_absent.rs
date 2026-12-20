//! The Administration module's root surface in a build without the `administrator`
//! feature: no Administrator tools or schemas, no live-checkout grants, and every
//! broker or source request is refused. The app runs as a non-coding platform.
use super::failure::{Code, Delivery, Failure, Stage};
use crate::App;
use anyhow::{bail, Result};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

/// No broker steward in this build: events are dropped.
pub(crate) fn steward_event(_: &std::path::Path, _: &str, _: &str, _: &str, _: Value) {}

pub(crate) use webagent_native_catalog::administrator::{pack_tools, schemas, supported_schema_name};

/// No Administrator tool has a plugin in this build.
pub(crate) fn plugin(_: &str) -> Option<&'static str> {
    None
}

/// Whether the Administrator handlers execute `name`: never in this build.
pub fn owns(_: &str) -> bool {
    false
}

/// No Administrator tool decodes arguments in this build.
#[cfg(test)]
pub(crate) const ARGUMENT_TYPES: &[webagent_abilities::tool_arguments::ArgumentType] = &[];

/// Without the Administration module nothing grants live-checkout access.
pub(crate) async fn checkout_grant(
    _: &App,
    _: &str,
    _: &Value,
    _: &str,
    trusted: Option<Value>,
) -> Option<Value> {
    trusted
}

pub fn build_socket(app: &App) -> std::path::PathBuf {
    app.build_socket.clone()
}

/// No caller holds Administrator authority in this build.
pub(crate) async fn host_fingerprint(_: &App, _: &str, _: &str, _: &str) -> Result<String> {
    Err(Failure::new(
        Stage::Authorization,
        Code::AuthorizationRejected,
        Delivery::NotSent,
    )
    .into())
}

pub async fn workspace_host(
    _: &App,
    _: &str,
    name: &str,
    _: &Value,
    _: Option<Value>,
    _: CancellationToken,
) -> Result<Value> {
    bail!("{name} needs the Administrator tier")
}

#[allow(clippy::too_many_arguments)]
pub async fn execute(
    _: &App,
    _: &str,
    _: &str,
    name: &str,
    _: &Value,
    _: &str,
    _: u64,
    _: CancellationToken,
) -> Result<Value> {
    bail!("{name} needs the Administrator tier")
}
