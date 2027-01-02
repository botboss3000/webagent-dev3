//! Shared host layer for module host crates.
//!
//! The root binary's `Store` wraps [`StoreCore`] and dereferences to it, so root code keeps
//! its field and method paths while module host crates add storage behaviour through
//! extension traits on `StoreCore`. Everything links into the one program.
pub mod account_groups;
mod documents;
mod error;
mod module_state;
mod notifications;
mod run_fence;
mod store;

pub use error::{
    bad, conflict, file_server_errors, finish_account_changes, retryable_capacity, Api, ApiError,
    BrokerUnreachable,
};
pub use store::{AccountsPlace, StoreCore};
pub use webagent_configuration::digest;
// For crates that see the storage handle but not the storage crate.
pub use webagent_storage::agent_stop;

use std::time::{SystemTime, UNIX_EPOCH};

/// Current Unix time in whole seconds.
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock is after the Unix epoch")
        .as_secs()
}

/// A fresh random identifier.
pub fn uuid() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// Namespaced document key `prefix:id`.
pub fn key(prefix: &str, id: &str) -> String {
    format!("{prefix}:{id}")
}

// `test_support` reads and writes records the general functions refuse. An optimized build with
// it on can only be a mistake, so it fails here (as in the store-host crate).
#[cfg(all(feature = "test-support", not(debug_assertions)))]
compile_error!("webagent-host-core: test-support must not be enabled in an optimized build");
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
#[cfg(test)]
mod tests;
