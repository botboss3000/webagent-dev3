//! Optional Diagnostics recorder/server; no root App or Store dependency.
pub mod background;
pub mod bridge;
pub mod config;
mod recorder;
#[cfg(unix)]
pub mod server;
pub mod ui_trace;
use anyhow::Result;
pub use recorder::{
    assembly, committed, context, failure, init, lifecycle, provider_enabled, read, scope,
    settings, status, summary, validation, Filter, Recorder, Settings,
};
use serde_json::Value;
use std::future::Future;
/// Existing scoped Storage codec and session existence, without routing or new resources.
pub trait SnapshotStore: Clone + Send + Sync + 'static {
    fn current_user_id(&self) -> &str;
    fn seal(&self, value: &Value) -> Result<Vec<u8>>;
    fn unseal(&self, value: &[u8]) -> Result<Value>;
    fn session_exists<'a>(
        &'a self,
        sid: &'a str,
    ) -> impl Future<Output = Result<bool, Error>> + Send + 'a;
}
/// The caller's store for one call's reads, borrowed: no copy is made per call. An owned
/// [`SnapshotStore`] is made only where a context snapshot is captured (`snapshot_owner`).
pub trait SnapshotSource: Sync {
    type Owner: SnapshotStore;
    fn current_user_id(&self) -> &str;
    fn unseal(&self, value: &[u8]) -> Result<Value>;
    fn session_exists<'a>(
        &'a self,
        sid: &'a str,
    ) -> impl Future<Output = Result<bool, Error>> + Send + 'a;
    /// The owned store a captured snapshot keeps until it is sealed and written.
    fn snapshot_owner(&self) -> Self::Owner;
}
/// An owned store is its own source.
impl<S: SnapshotStore> SnapshotSource for S {
    type Owner = S;
    fn current_user_id(&self) -> &str {
        SnapshotStore::current_user_id(self)
    }
    fn unseal(&self, value: &[u8]) -> Result<Value> {
        SnapshotStore::unseal(self, value)
    }
    fn session_exists<'a>(
        &'a self,
        sid: &'a str,
    ) -> impl Future<Output = Result<bool, Error>> + Send + 'a {
        SnapshotStore::session_exists(self, sid)
    }
    fn snapshot_owner(&self) -> S {
        self.clone()
    }
}
#[derive(Debug)]
pub struct Error(pub axum::http::StatusCode, pub String);
impl Error {
    pub fn bad(message: &str) -> Self {
        Self(axum::http::StatusCode::BAD_REQUEST, message.into())
    }
}
impl From<anyhow::Error> for Error {
    fn from(_: anyhow::Error) -> Self {
        tracing::error!("Request storage or execution operation failed");
        Self(
            axum::http::StatusCode::INTERNAL_SERVER_ERROR,
            "Operation failed; check development logs".into(),
        )
    }
}
pub(crate) fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
}
pub(crate) fn digest<T: serde::Serialize>(value: &T) -> String {
    use sha2::Digest;
    hex::encode(sha2::Sha256::digest(serde_json::to_vec(value).unwrap()))
}
#[cfg(any(test, feature = "test-support"))]
pub mod test_support {
    pub use crate::config::{self, Config};
    pub use crate::recorder::{
        assembled_instructions, event_allowed, identifier, insert_snapshot, measure, open, permits,
        prune, read_snapshot, seed, snapshot_allowed, test_pool, test_write_errors, transition,
        Capture, Settings,
    };
}
#[cfg(test)]
mod tests;
