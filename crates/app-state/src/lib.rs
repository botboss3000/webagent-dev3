//! Application state shared by the HTTP handlers and the loop, outside the root package.

use serde::{Deserialize, Serialize};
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
