pub(crate) use webagent_engine::tools::outcome;
// Single and parallel turns share the same Rust dispatch for native and worker tools.
#[cfg(feature = "administrator")]
pub(crate) mod administrator;
#[cfg(not(feature = "administrator"))]
#[path = "administrator_absent.rs"]
pub(crate) mod administrator;
#[path = "../../../crates/modules/accounts/host/account_tools.rs"]
pub(crate) mod core_account;
#[path = "../../../crates/modules/abilities/host/agent_management.rs"]
pub(crate) mod core_agent_management;
#[path = "../../../crates/modules/abilities/host/app_control.rs"]
pub(crate) mod core_app_control;
#[path = "../../../crates/modules/abilities/host/authority.rs"]
pub(crate) mod core_authority;
#[path = "../../../crates/modules/inference/host/tools.rs"]
pub(crate) mod core_config_controller;
#[path = "../../../crates/modules/abilities/host/base/elements_adapter.rs"]
pub(crate) mod core_elements;
#[path = "../../../crates/modules/media/host/image_generation.rs"]
pub(crate) mod core_image_generation;
#[path = "../../../crates/modules/abilities/host/base/mode_adapter.rs"]
pub(crate) mod core_mode;
#[path = "../../../crates/modules/abilities/host/base/prompt_adapter.rs"]
pub(crate) mod core_prompt;
#[path = "../../../crates/modules/abilities/host/base/recall_adapter.rs"]
pub(crate) mod core_recall;
#[path = "../../../crates/modules/abilities/host/base/scripts_adapter.rs"]
pub(crate) mod core_scripts;
#[path = "../../../crates/modules/abilities/host/base/session_adapter.rs"]
pub(crate) mod core_session;
#[path = "../../../crates/modules/abilities/host/base/skills_adapter.rs"]
pub(crate) mod core_skills;
#[path = "../../../crates/modules/abilities/host/vault.rs"]
pub(crate) mod core_vault;
#[path = "../../../crates/modules/abilities/host/webhooks.rs"]
pub(crate) mod core_webhooks;
mod dispatch;
#[path = "../../../crates/modules/abilities/host/native_host.rs"]
pub(crate) mod native_host;
pub(crate) use webagent_native_tools as native;
pub(crate) mod failure;
#[path = "../../../crates/modules/abilities/host/web_search.rs"]
pub(crate) mod web_search;
#[path = "../../../crates/modules/abilities/host/widget_control.rs"]
pub(crate) mod widget_control;
#[cfg(test)]
pub(crate) use dispatch::call;
pub(crate) use dispatch::call_foreground;
#[cfg(test)]
pub(crate) use dispatch::call_raw;
use serde_json::{json, Value};
use std::sync::OnceLock;
// The tool policy (repeat risk, read-only tools, Codebase Admin and workspace tool lists)
// lives in the native catalog crate, below the root.
pub use webagent_native_catalog::{is_read, retry};
pub(crate) use webagent_native_catalog::{CODEBASE_TOOLS, WORKSPACE_TOOLS};
// The native tool schema lists (folder handlers, core and live schemas, normalization and the
// startup definition check) live there too.
#[cfg(test)]
use webagent_native_catalog::advertise_repeat;
pub(crate) use webagent_native_catalog::{
    core_native_supported, definition_problems, folder_handlers, folder_schemas, live_tool_names,
    native_schemas, native_schemas_without_administrator, normalize_native_schemas,
};

/// Default access for a tool defined in a tool folder; `None` keeps the earlier Auto for
/// tools still defined only in code.
pub(crate) fn tool_defaults(name: &str, rungs: &[String]) -> Option<webagent_access::Permission> {
    // Role defaults edited in the live checkout apply at once.
    if let Some(definition) = crate::ability_drift::current().definition(name) {
        return Some(definition.default_for(rungs));
    }
    webagent_abilities::tool_definitions::get(name).map(|definition| definition.default_for(rungs))
}

/// Let capability levels fall back to tool defaults, owners' tiers gate abilities and
/// tools by their `owner_tier`, and built-in roles by their `role_access`; once per process.
pub(crate) fn install_tool_defaults() {
    webagent_access::capabilities::install_tool_defaults(tool_defaults);
    webagent_access::capabilities::install_ability_defaults(
        webagent_abilities::ability_access::default_for,
        webagent_abilities::ability_access::default_map,
    );
    webagent_access::install_tier_access(
        webagent_abilities::ability_access::ability_allows,
        tool_tiers,
        webagent_abilities::ability_access::administrator_ability,
    );
    webagent_access::install_role_access(
        webagent_abilities::ability_access::ability_role_allows,
        tool_roles,
    );
    webagent_access::install_agent_access(
        webagent_abilities::ability_access::ability_agent_allows,
        tool_agents,
    );
    webagent_access::install_tool_changes(tool_changes);
}

/// Whether a tool's own `agent_access` admits this agent. Live checkout edits apply at once.
fn tool_agents(name: &str, own: bool, app: bool) -> bool {
    let current = crate::ability_drift::current();
    let definition = current
        .definition(name)
        .or_else(|| webagent_abilities::tool_definitions::get(name));
    webagent_abilities::ability_access::agent_admitted(
        definition.and_then(|definition| definition.agent_access.as_ref()),
        own,
        app,
    )
}

/// Whether a tool changes anything; one nobody knows does. Live checkout edits apply at once.
fn tool_changes(name: &str) -> bool {
    let current = crate::ability_drift::current();
    current
        .definition(name)
        .or_else(|| webagent_abilities::tool_definitions::get(name))
        .map_or_else(
            || !webagent_native_catalog::is_read(name),
            |definition| definition.critical || !definition.is_read(),
        )
}

/// A tool's own `owner_tier` for an owner holding `owner_tiers` (the owner's tier and every
/// tier below it): any of them listed admits it. Live checkout edits apply at once.
fn tool_tiers(name: &str, owner_tiers: &[String]) -> bool {
    let current = crate::ability_drift::current();
    current
        .definition(name)
        .or_else(|| webagent_abilities::tool_definitions::get(name))
        .and_then(|definition| definition.owner_tier.as_ref())
        .is_none_or(|tiers| tiers.iter().any(|allowed| owner_tiers.contains(allowed)))
}

/// A tool's own `role_access` for a level's rungs; `None` when the tool sets none, so its
/// abilities' lists decide. Live checkout edits apply at once.
fn tool_roles(name: &str, rungs: &[String]) -> Option<bool> {
    let current = crate::ability_drift::current();
    let role = webagent_abilities::ability_access::built_in_role(rungs);
    current
        .definition(name)
        .or_else(|| webagent_abilities::tool_definitions::get(name))
        .and_then(|definition| definition.role_access.as_ref())
        .map(|roles| roles.iter().any(|allowed| allowed == role))
}

pub use webagent_native_catalog::tool_schemas as schemas;
/// Argument types of the tools decoded outside the native-tools crate: in root host
/// adapters, the engine and the Administration host.
#[cfg(test)]
pub(crate) fn host_argument_types(
) -> impl Iterator<Item = &'static webagent_abilities::tool_arguments::ArgumentType> {
    [
        administrator::ARGUMENT_TYPES,
        core_config_controller::ARGUMENT_TYPES,
        core_account::ARGUMENT_TYPES,
        core_image_generation::ARGUMENT_TYPES,
        core_scripts::ARGUMENT_TYPES,
        core_skills::ARGUMENT_TYPES,
        crate::api::sessions::ARGUMENT_TYPES,
        crate::api::designer::ARGUMENT_TYPES,
        crate::session_messaging::ARGUMENT_TYPES,
        crate::source_control::ARGUMENT_TYPES,
        webagent_engine::runtime::background::ARGUMENT_TYPES,
        crate::cloudflare::ARGUMENT_TYPES,
        crate::git_hosts::ARGUMENT_TYPES,
    ]
    .into_iter()
    .flatten()
}

pub use webagent_engine::tools::transport::{execute, execute_host_trusted, execute_trusted};

#[cfg(test)]
mod definition_tests {
    /// Native tools still reading their arguments without a registered type. Shrinks as
    /// families convert to `webagent_abilities::tool_arguments`; never grows. "Worker
    /// passthrough" tools go to the tool worker as raw JSON, which decodes and checks them;
    /// "broker passthrough" tools go to the build broker the same way.
    const UNREGISTERED: &[&str] = &[
        "agent_review",
        "broker_events",    // Broker passthrough.
        "broker_incidents", // Broker passthrough.
        "browser_input",
        "browser_read",
        "browser_record",
        "browser_sign_in",
        "browser_status",
        "browser_test",
        "build_edit",    // Broker passthrough, run as build_work.
        "build_release", // Broker passthrough, run as build_work.
        "build_status",  // Broker passthrough, run as build_work.
        "build_work",
        "checkout_edit",   // Worker passthrough.
        "commit_and_push", // Worker passthrough.
        "create_agent",
        "edit_agent_prompt",
        "file_edit",
        "file_list",
        "file_read",
        "file_search",
        "file_write",
        "get_agent",
        "get_tunnel_url",
        "git_tool", // Worker passthrough.
        "knowledge_file_list",
        "list_agent_templates",
        "list_agent_tools",
        "list_my_agents",
        "manage_agent_chat_config",
        "manage_agent_skills",
        "manage_session",
        "manage_widget_triggers",
        "performance_work",
        "python",
        "read_diagnostics",
        "request_site",
        "save_site",
        "resolve_conflict", // Worker passthrough.
        "sandbox_elements",
        "script_list",
        "set_agent_ability",
        "set_agent_tool",
        "shell",
        "source_patch",  // Broker passthrough.
        "source_review", // Broker passthrough.
        "start_tunnel",
        "steward_action", // Broker passthrough.
        "terminal_close",
        "terminal_list",
        "terminal_open",
        "terminal_read",
        "terminal_send",
        "terminal_wait",
        "test_owner_purchase",
        "update_agent",
        "watch_sessions",
        "web_read",
        "web_search",
        "widget_settings_write",
        "widget_status",
        "widget_verify",
        "workspace_seed", // Broker passthrough.
    ];

    #[test]
    fn native_tools_register_their_argument_types() {
        assert_eq!(
            webagent_abilities::tool_arguments::registry_problems(super::host_argument_types()),
            Vec::<String>::new()
        );
        let registered: std::collections::BTreeSet<&str> = super::native::argument_types()
            .chain(super::host_argument_types())
            .map(|entry| entry.tool)
            .collect();
        let mut missing = Vec::new();
        for schema in super::native_schemas() {
            let name = schema["name"].as_str().unwrap_or_default().to_owned();
            if !registered.contains(name.as_str()) && !UNREGISTERED.contains(&name.as_str()) {
                missing.push(name);
            }
        }
        missing.sort();
        let stale: Vec<&&str> = UNREGISTERED
            .iter()
            .filter(|name| registered.contains(**name))
            .collect();
        assert!(
            missing.is_empty(),
            "register these tools' argument types: {missing:?}"
        );
        assert!(
            stale.is_empty(),
            "remove registered tools from UNREGISTERED: {stale:?}"
        );
    }

    #[test]
    fn every_folder_handler_and_definition_match() {
        assert_eq!(super::definition_problems(), Vec::<String>::new());
    }

    /// change_app_setting is for administrator owners only: a saved allow on a Free or Plus
    /// owner's agent still decides Off, and an administrator owner's agent is not Off. Runs the
    /// installed tier check over the shipped definition.
    #[test]
    fn change_app_setting_works_only_on_administrators_agents() {
        use webagent_access::{Permission, Reason, ToolFactors};
        let definition = webagent_abilities::tool_definitions::get("change_app_setting").unwrap();
        assert_eq!(
            definition.owner_tier.as_deref(),
            Some(&["administrator".to_owned()][..])
        );
        let decide = |owner_tiers: &[&str]| {
            let owner_tiers: Vec<String> = owner_tiers.iter().map(|t| (*t).to_owned()).collect();
            let tier = if super::tool_tiers("change_app_setting", &owner_tiers) {
                Permission::Auto
            } else {
                Permission::Off
            };
            // `agent: Auto` is the agent's saved allow.
            ToolFactors {
                tier,
                agent: Permission::Auto,
                ability: Permission::Auto,
                account_active: true,
                relationship: true,
                agent_enabled: true,
                available: true,
                visible: true,
            }
            .resolve()
        };
        for owner in [&["free"][..], &["plus", "free"][..]] {
            let decision = decide(owner);
            assert_eq!(decision.permission, Permission::Off, "{owner:?}");
            assert_eq!(decision.reason, Reason::TierDenied, "{owner:?}");
        }
        assert_ne!(
            decide(&["administrator", "plus", "free"]).permission,
            Permission::Off
        );
    }

    #[test]
    fn guarded_tools_declare_repeat_of_and_reads_do_not() {
        let mut schemas = vec![
            serde_json::json!({"name":"file_write","parameters":{"properties":{"path":{}}}}),
            serde_json::json!({"name":"file_read","parameters":{"properties":{"path":{}}}}),
            serde_json::json!({"name":"file_write","strict":true,"parameters":{"properties":{"path":{}}}}),
        ];
        super::advertise_repeat(&mut schemas);
        assert_eq!(
            schemas[0]["parameters"]["properties"]["_repeat_of"]["type"],
            "string"
        );
        assert!(schemas[1]["parameters"]["properties"]
            .get("_repeat_of")
            .is_none());
        assert!(schemas[2]["parameters"]["properties"]
            .get("_repeat_of")
            .is_none());
    }
}
