//! Session naming settings as the naming records read them: the installation's live prompt files,
//! or the defaults directory; tests may place a prompt tree in their state root.
use anyhow::Result;
use serde_json::Value;
use std::path::{Path, PathBuf};
use webagent_chat::naming::Config;

/// The installation defaults directory; the repository's `config` tree in tests.
fn fallback_directory() -> PathBuf {
    if cfg!(any(test, feature = "test-support")) {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../config")
    } else {
        PathBuf::from("/usr/local/share/webagent/defaults")
    }
}

/// Tests may place a prompt tree in their state root; installations always read the live files.
#[cfg(any(test, feature = "test-support"))]
fn fixture_source(root: &Path) -> Option<&Path> {
    root.join(webagent_configuration::prompts::PROMPTS)
        .is_dir()
        .then_some(root)
}
#[cfg(not(any(test, feature = "test-support")))]
fn fixture_source(_root: &Path) -> Option<&Path> {
    None
}

/// The naming settings in force for this installation root.
pub fn load(root: &Path) -> Result<Config> {
    Config::load_at(root, fixture_source(root), &fallback_directory())
}

/// The naming settings recorded on a session.
pub fn for_session(session: &Value) -> Result<Config> {
    Config::for_session_at(session, None, &fallback_directory())
}
