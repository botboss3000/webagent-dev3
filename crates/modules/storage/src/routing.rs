//! Namespace routing: each document key belongs to exactly one authority plane.
use anyhow::{anyhow, Result};
use sqlx::SqlitePool;

/// The storage authorities.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Plane {
    Application,
    User,
    Agent,
    /// The Model Catalog's own database (`db/models.db`), sealed with its own key.
    Models,
}

/// Whether `key` is a model record. The platform roster, its keys and the catalog's bridge link
/// live in the Model Catalog database; each account's model partition, credentials, adoption
/// records and preferences live in that account's own model database
/// (`user_data/<uid>/models.db`, reached through `webagent_models::storage::UserModels`), so a
/// generic read of those keys here finds nothing.
pub fn is_model_key(key: &str) -> bool {
    key.starts_with("model_selection:")
        || key.starts_with("platform_catalog:")
        || key.starts_with("platform_credential:")
        || key.starts_with("harness_bridge_platform:")
        || key.starts_with("provider_credential:")
        || key == "provider_tokens"
        || key.starts_with("credential:")
        || key.starts_with("account_models:")
        || key.starts_with("model_adoption:")
        || key.starts_with("receipt:model-adoption:")
}

/// Route each known namespace to its user, agent or application authority; conversation assets stay user-owned.
pub fn plane_for(key: &str) -> Plane {
    if is_model_key(key) {
        Plane::Models
    } else if key.starts_with("agent:") || key.starts_with("agent_abilities:") {
        Plane::Agent
    } else if key.starts_with("module_state:")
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
        || key.starts_with("core_webhook_setup:")
        || key.starts_with("core_spawn_origin:")
        || key.starts_with("base_tasks:")
        || key.starts_with("base_component:")
        || key.starts_with("receipt:base:")
        || key.starts_with("receipt:core_image:")
        || key.starts_with("receipt:module:")
        || key.starts_with("session:")
        || key.starts_with("turn:")
        // Failed reviews that gave a person's message back today, per agent.
        || key.starts_with("turn_failed:")
        || key.starts_with("access_notice:")
        || key.starts_with("manager_review:")
        || key.starts_with("manager_pending:")
        || key.starts_with("followup_queue:")
        || key.starts_with("messaging_route:")
        // Saved tool approvals, one document per agent in the chat owner's store.
        || key.starts_with("saved_approvals:")
        // What the critical tool guard was shown with the person's answers, kept by choice.
        || key.starts_with("guard_examples:")
        || key.starts_with("background_notice:")
        || key.starts_with("receipt:background_notice:")
        || key.starts_with("receipt:agent_message:")
        || key.starts_with("receipt:messaging_route:")
        || key.starts_with("receipt:queue:")
        || key.starts_with("user_agent_page_preferences:")
        || key.starts_with("user_app_page_preferences:")
        || key.starts_with("user_agent_sidebar:")
        || key.starts_with("message_meta:")
        // Which chat holds an outside agent's direct calls of one conversation label.
        || key.starts_with("outside_chat:")
        // Marks a session holding queued messages, beside the session it points to.
        || key.starts_with("message_queued:")
        || key.starts_with("shared_help:")
        || key.starts_with("receipt:shared_help:")
        || key.starts_with("session_mode:")
        // A chat's Auto-plus counts and moves (docs/auto-plus.md), beside its mode.
        || key.starts_with("auto_plus:")
        || key.starts_with("session_checkpoint:")
        || key.starts_with("session_projection:")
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
        // A session's improvement reports and the build friction waiting for them.
        || key.starts_with("session_improvements:")
        || key.starts_with("improvement_pending:")
        // Issue reports waiting for their reporter's Send (docs/issue-reporting.md).
        || key.starts_with("issue_consent:")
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
        // The owner's plan summary from billing (docs/billing.md).
        || key == "billing_plan_summary"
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
        // #462: a webhook's readable token until its one showing.
        || key.starts_with("core_webhook_setup:")
}

/// Whether `key` names a sign-in record or the first administrator's old record. Only the
/// accounts crate reads and writes those. The old registration policy (`auth:registration_policy`)
/// is not one of them: it is read once, when the policy file is made.
pub fn is_account_key(key: &str) -> bool {
    key == "admin" || (key.starts_with("auth:") && key != "auth:registration_policy")
}

/// The general record functions refuse the accounts' own records, so no code can go on using
/// rows the accounts no longer use.
pub fn refuse_account_key(key: &str) -> Result<()> {
    if is_account_key(key) {
        return Err(anyhow!("Sign-in records are kept by Accounts only"));
    }
    Ok(())
}

/// [`refuse_account_key`] for a list: also a beginning that would include such records.
pub fn refuse_account_prefix(prefix: &str) -> Result<()> {
    if "auth:".starts_with(prefix) || "admin".starts_with(prefix) {
        return Err(anyhow!("Sign-in records are kept by Accounts only"));
    }
    refuse_account_key(prefix)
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
    pub models: &'a SqlitePool,
}

impl<'a> Planes<'a> {
    /// Select the pool that owns `key`.
    pub fn for_key(&self, key: &str) -> &'a SqlitePool {
        match plane_for(key) {
            Plane::Agent => self.agent,
            Plane::User => self.user,
            Plane::Application => self.application,
            Plane::Models => self.models,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A chat's Auto-plus record belongs to the conversation's owner, beside its mode.
    #[test]
    fn auto_plus_records_are_user_owned() {
        assert_eq!(plane_for("auto_plus:s"), Plane::User);
        assert_eq!(plane_for("guard_examples:s"), Plane::User);
        assert_eq!(plane_for("session_mode:s"), Plane::User);
        assert_eq!(plane_for("outside_chat:d"), Plane::User);
    }

    /// One key for everybody, so in the shared database each owner's would replace the last one's.
    #[test]
    fn a_plan_summary_is_user_owned() {
        assert_eq!(plane_for("billing_plan_summary"), Plane::User);
    }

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

    /// Catalog records and connection keys live in the Model Catalog database, never app.db.
    #[test]
    fn model_records_route_to_the_model_catalog_database() {
        for key in [
            "model_selection:catalog:v1",
            "platform_catalog:v1",
            "platform_credential:v1:e",
            "harness_bridge_platform:grok_bridge",
            "provider_credential:x",
            "provider_tokens",
        ] {
            assert_eq!(plane_for(key), Plane::Models, "{key}");
        }
        assert_eq!(plane_for("agent:a:model_roster:h"), Plane::Agent);
        assert_eq!(plane_for("session:s"), Plane::User);
        assert_eq!(plane_for("agent_directory"), Plane::Application);
    }
}
