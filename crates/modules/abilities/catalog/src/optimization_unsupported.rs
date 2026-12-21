//! The optimization plugin pins its package through `/proc` descriptors and talks to a
//! peer-checked Unix socket, so it is a Linux server feature. Elsewhere it is never
//! installed: no declaration, no generation, and `init` starts nothing.
use serde_json::Value;
use std::path::{Path, PathBuf};

pub fn folder() -> PathBuf {
    webagent_configuration::paths::checkout()
        .join("plugins")
        .join("optimization")
}
pub fn declaration() -> anyhow::Result<Option<(String, Value)>> {
    Ok(None)
}
pub fn generation() -> Option<String> {
    None
}
pub fn available() -> bool {
    false
}
pub fn guidance() -> Option<String> {
    None
}
pub async fn init(_root: &Path, _role: &str) {}
pub fn installed() -> bool {
    false
}
pub fn installed_generation() -> Option<String> {
    None
}
pub fn installed_guidance() -> Option<String> {
    None
}
