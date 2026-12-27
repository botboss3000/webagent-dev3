//! Chat's storage records on the storage handle, compiled outside the root package:
//! session artifacts, private session search, the shared-session directory, alerts about
//! requests for staff, session task lists and the check of held run-notice cards. Each area but
//! the alerts (plain functions) is an extension trait implemented for
//! [`webagent_storage_host::StorageStore`]; root callers import the trait and call the methods
//! on `Store`. Chat records that need root-compiled code (sessions, history, participation,
//! follow-ups, messaging, naming, Main Notes) stay in `crates/modules/chat/host/storage/`.
pub mod artifacts;
pub mod chat_config;
pub mod held_notices;
pub mod help_alerts;
pub mod search;
pub mod shared_chat;
pub mod task_list;

pub use artifacts::ArtifactStore;
pub use held_notices::HeldNotices;
pub use search::SessionSearch;
pub use shared_chat::SharedChatStore;
pub use task_list::TaskListStore;
