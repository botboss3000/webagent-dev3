//! Namespace routing: each document key belongs to exactly one authority plane.
use anyhow::{anyhow, Result};
use sqlx::SqlitePool;

/// The three storage authorities.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Plane {
    Application,
    User,
    Agent,
}

/// Route each known namespace to its user, agent or application authority; conversation assets stay user-owned.
pub fn plane_for(key: &str) -> Plane {
    if key.starts_with("agent:") || key.starts_with("agent_abilities:") {
        Plane::Agent
    } else if key == "migration:conversation_privacy_v1"
        || key.starts_with("module_state:")
        || key.starts_with("core_source_control:")
        || key.starts_with("core_vault:")
        || key.starts_with("receipt:core_vault:")
        // Retired Visualizer mini apps: old rows stay in their owner's database and are
        // erased with their session.
        || key.starts_with("core_visual:")
        || key.starts_with("core_tool:")
        || key.starts_with("core_profile:")
        || key.starts_with("core_rating:")
        || key.starts_with("core_webhook:")
        || key.starts_with("core_webhook_log:")
        || key.starts_with("core_spawn_origin:")
        || key.starts_with("base_tasks:")
        || key.starts_with("base_component:")
        || key.starts_with("receipt:base:")
        || key.starts_with("receipt:core_image:")
        || key.starts_with("receipt:module:")
        || key.starts_with("session:")
        || key.starts_with("turn:")
        || key.starts_with("access_notice:")
        || key.starts_with("manager_review:")
        || key.starts_with("manager_pending:")
        || key.starts_with("followup_queue:")
        || key.starts_with("messaging_route:")
        // Saved tool approvals, one document per agent in the chat owner's store.
        || key.starts_with("saved_approvals:")
        || key.starts_with("background_notice:")
        || key.starts_with("receipt:background_notice:")
        || key.starts_with("receipt:agent_message:")
        || key.starts_with("receipt:messaging_route:")
        || key.starts_with("receipt:queue:")
        || key.starts_with("user_agent_page_preferences:")
        || key.starts_with("user_app_page_preferences:")
        || key.starts_with("message_meta:")
        // Marks a session holding queued messages, beside the session it points to.
        || key.starts_with("message_queued:")
        || key.starts_with("shared_help:")
        || key.starts_with("receipt:shared_help:")
        || key.starts_with("receipt:participation:")
        || key.starts_with("session_mode:")
        || key.starts_with("session_checkpoint:")
        || key.starts_with("session_stopped:")
        || key.starts_with("session_chat_controls:")
        || key.starts_with("session_naming:")
        || key.starts_with("receipt:chat_controls:")
        || key.starts_with("compaction_segment:")
        || key.starts_with("context_compaction_job:")
        || key.starts_with("keep_alive:")
        || key.starts_with("keep_alive_request:")
        || key.starts_with("keep_alive_visit:")
        || key.starts_with("compaction_request:")
        // A chat's last model call, which tells whether that model's cache is still warm.
        || key.starts_with("model_cache:")
        || key.starts_with("compaction_panel:")
        || key.starts_with("compaction_asked:")
        || key.starts_with("panel_notes:")
        || key.starts_with("session_ability_state:")
        || key.starts_with("session_context_assets:")
        || key.starts_with("session_main_notes:")
        || key.starts_with("session_scripts:")
        || key.starts_with("saved_scripts:")
        || key.starts_with("action:")
        // The session's newest request linked to an action ledger record.
        || key.starts_with("action_link:")
        || key.starts_with("background_task:")
        || key.starts_with("run:")
        || key.starts_with("run_view:")
        || key.starts_with("administrator_receipt:")
        || key.starts_with("administrator_browser:")
        || key.starts_with("administrator_host:")
        || key.starts_with("administrator_notice:")
        || key.starts_with("attachment:")
        || key == "storage_state"
        || key == "storage_cleanup_policy"
        || key.starts_with("session_usage:")
        || key == "attachment_quota"
        || key.starts_with("attachment_quota:")
        || key.starts_with("message_attachments:")
        || key.starts_with("reply_attachments:")
        || key.starts_with("memory:")
        || key.starts_with("promotion:")
        || key.starts_with("receipt:session:")
        || key.starts_with("receipt:direct_message:")
        || key.starts_with("receipt:message:")
        || key.starts_with("receipt:run:")
        || key.starts_with("receipt:session_mode:")
        || key.starts_with("receipt:approval:")
    {
        Plane::User
    } else {
        Plane::Application
    }
}

/// User-plane namespaces that stay AEAD-encrypted even when the administrator
/// plaintext policy is enabled.
pub fn always_sealed(key: &str) -> bool {
    key.starts_with("core_source_control:")
        || key.starts_with("module_state:")
        || key.starts_with("receipt:module:")
        || key.starts_with("session_context_assets:")
        || key.starts_with("session_main_notes:")
        || key.starts_with("session_scripts:")
        || key.starts_with("saved_scripts:")
}

/// Reject document access naming an agent other than the handle's bound agent.
pub fn validate_agent_doc_key(agent_id: &str, key: &str) -> Result<()> {
    if let Some(rest) = key.strip_prefix("agent:") {
        if rest != agent_id && !rest.starts_with(&format!("{agent_id}:")) {
            return Err(anyhow!("Agent view mismatch"));
        }
    }
    if let Some(rest) = key.strip_prefix("agent_abilities:") {
        if rest != agent_id {
            return Err(anyhow!("Agent view mismatch"));
        }
    }
    Ok(())
}

/// Borrowed pools of one bound storage view.
#[derive(Clone, Copy)]
pub struct Planes<'a> {
    pub application: &'a SqlitePool,
    pub user: &'a SqlitePool,
    pub agent: &'a SqlitePool,
}

impl<'a> Planes<'a> {
    /// Select the pool that owns `key`.
    pub fn for_key(&self, key: &str) -> &'a SqlitePool {
        match plane_for(key) {
            Plane::Agent => self.agent,
            Plane::User => self.user,
            Plane::Application => self.application,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fold requests, compaction panels and panel notes belong to the conversation's owner.
    #[test]
    fn compaction_and_panel_records_are_user_owned() {
        for key in [
            "context_compaction_job:s",
            "compaction_request:s",
            "compaction_panel:s",
            "compaction_asked:s",
            "panel_notes:s",
            "keep_alive:s",
            "keep_alive_request:s",
            "keep_alive_visit:s",
            "model_cache:s",
        ] {
            assert_eq!(plane_for(key), Plane::User, "{key}");
        }
    }
}
