//! Base: the built-in core tools every agent has. Their handlers are compiled in; each
//! tool's schema, effect, policy ceiling, role defaults and skill live in its
//! `abilities/Core/base/tools/<tool>/` folder. Capability levels, saved tool
//! permissions, account tiers and installation policy still apply.

pub const ID: &str = "base";
pub const NAME: &str = "Base";
pub const DESCRIPTION: &str = "Core conversation tools for caller-owned session search, context compaction and recall, action ledger reads and declarative presentation. Remaining declarations need separate V3 contracts.";
pub const MIGRATION_NOTE: &str = "Native V3 Base tools include discovery, skills, private profiles and ratings, task artifacts, presentations, context controls and protected account/connection setup; private webhook inboxes, session scripts, the credential vault, self-editing and clock/arithmetic utilities are separate abilities (Webhooks, Scripts, Credentials & Vault, Self-Editing, Utilities). Live policy and exact owning API authority still apply.";

/// Tools of the Credentials & Vault ability (`abilities/Core/credentials`).
pub const CREDENTIAL_TOOLS: &[&str] = &["request_credential", "check_credential", "list_vault_keys"];
/// Tools of the Self-Editing ability (`abilities/Core/self_editing`).
pub const SELF_EDITING_TOOLS: &[&str] = &[
    "read_own_prompt",
    "edit_own_prompt",
    "save_own_skill",
    "remove_own_skill",
];
/// Tools of the Utilities ability (`abilities/Core/utilities`).
pub const UTILITY_TOOLS: &[&str] = &["get_time", "get_date", "calculate"];
pub const ICON: &str = "box";
pub const COLOR: &str = "#7dcfff";

/// Tool names, in catalog order.
pub const TOOLS: &[&str] = &[
    "list_skills",
    "load_skill",
    "context_assets",
    "set_execution_mode",
    "read_attachment",
    "recall_compacted",
    "search_this_session",
    "register_user",
    "action_ledger_read",
    "background_calls_read",
    "background_calls_cancel",
    "present_chat_component",
    "manage_agent_profiles",
    "rate_skill",
    "request_agent_login",
    #[cfg(feature = "test-support")]
    "test_owner_purchase",
];

/// Base tools defined by a tool folder: every tool except the test-only fixture, whose
/// owner-authorization schema stays compiled.
pub const FOLDER_TOOLS: &[&str] = TOOLS.split_at(TOOLS.len() - TEST_FIXTURES).0;
#[cfg(feature = "test-support")]
const TEST_FIXTURES: usize = 1;
#[cfg(not(feature = "test-support"))]
const TEST_FIXTURES: usize = 0;

pub fn owns(name: &str) -> bool {
    TOOLS.contains(&name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_folder_tool_is_a_base_tool() {
        assert!(FOLDER_TOOLS.iter().all(|tool| owns(tool)));
        assert!(!FOLDER_TOOLS.contains(&"test_owner_purchase"));
    }

    #[test]
    fn webhook_tools_belong_to_the_webhooks_ability() {
        for tool in ["register_webhook", "list_webhooks", "delete_webhook", "get_webhook_log"] {
            assert!(!owns(tool), "{tool} must not be a Base tool");
        }
    }

    #[test]
    fn script_tools_belong_to_the_scripts_ability() {
        for tool in crate::scripts::TOOLS {
            assert!(!owns(tool), "{tool} must not be a Base tool");
        }
    }

    #[test]
    fn credential_self_editing_and_utility_tools_are_not_base_tools() {
        for tool in CREDENTIAL_TOOLS
            .iter()
            .chain(SELF_EDITING_TOOLS)
            .chain(UTILITY_TOOLS)
        {
            assert!(!owns(tool), "{tool} must not be a Base tool");
        }
    }
}
