//! The native tool catalog's host side, built below the root package (root split 3b): what the
//! root's `NativeHost` and `NativeSchemas` need to answer catalog and schema questions without
//! application state. Today the tool policy: repeat risk, read-only tools and the Codebase
//! Admin / workspace tool lists. The root re-exports these under `crate::tools`.

pub mod abilities;
pub mod ability_drift;
pub mod runtime_config;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
pub mod administrator;
#[cfg_attr(not(target_os = "linux"), path = "optimization_unsupported.rs")]
pub mod optimization;
pub mod optimization_settings;
pub mod mcp;
mod schemas;
pub mod tool_execution;
pub mod tool_lists;
pub use schemas::{
    actions_default_on, actions_supported, advertise_repeat, core_native_supported, definition_problems,
    folder_handlers, folder_schemas, live_tool_names, native_schemas,
    native_schemas_without_administrator, normalize_native_schemas,
};

/// Source Control's read-only tools, from the optional Administrator pack's
/// `git_control/remote/reads.rs` (the pack's own `is_read` is the same function).
#[cfg(administrator_pack)]
#[path = "../../../../../abilities/Administrator/git_control/remote/reads.rs"]
mod source_control_reads;

#[cfg(administrator_pack)]
fn source_control_is_read(name: &str) -> bool {
    source_control_reads::is_read(name)
}
#[cfg(not(administrator_pack))]
fn source_control_is_read(_: &str) -> bool {
    false
}

/// A tool's repeat policy: reads are never repeat-guarded; a write uses its `<tool>.tool.json`
/// retry fields. Without them, workspace-confined coding tools (shell, python) are low
/// risk, since their effects can be inspected and reverted, and every other write is high.
pub fn retry(name: &str) -> webagent_engine::tools::retry_guard::Retry {
    use webagent_abilities::tool_definitions::RetryRisk;
    use webagent_engine::tools::retry_guard::{Retry, Risk, EXEMPT};
    if EXEMPT.contains(&name) {
        return Retry {
            risk: Risk::Exempt,
            ..Retry::default()
        };
    }
    if is_read(name) {
        return Retry {
            risk: Risk::None,
            ..Retry::default()
        };
    }
    let fallback = || Retry {
        risk: if webagent_engine::tools::execution::workspace_confined(name) {
            Risk::Low
        } else {
            Risk::High
        },
        ..Retry::default()
    };
    webagent_abilities::tool_definitions::get(name).map_or_else(fallback, |definition| Retry {
        risk: match definition.repeat_guard.risk {
            Some(RetryRisk::None) => Risk::None,
            Some(RetryRisk::Low) => Risk::Low,
            Some(RetryRisk::High) | None => Risk::High,
        },
        hint: definition.repeat_guard.hint.clone(),
        warning: definition.repeat_guard.warning.clone(),
    })
}

/// Whether a tool only reads. A tool folder's `effect` decides; tools still defined in
/// code use the lists below, and an unknown tool counts as a write.
pub fn is_read(name: &str) -> bool {
    if let Some(definition) = webagent_abilities::tool_definitions::get(name) {
        return definition.is_read();
    }
    source_control_is_read(name)
        || webagent_extensions_registry::is_read(name)
        || matches!(
            name,
            "file_list"
                | "file_read"
                | "file_search"
                | "source_review"
                | "state_inspect"
                | "prompt_slot_read"
        )
}

/// Codebase Admin tools handled here, defined in `abilities/Administrator/codebase_admin/tools/`.
/// Without the Administrator pack their folders are absent and the tools unavailable.
pub const CODEBASE_TOOLS: [&str; 11] = [
    "file_list",
    "file_read",
    "file_search",
    "file_edit",
    "file_write",
    "checkout_edit",
    "prompt_slot_read",
    "prompt_slot_write",
    "state_inspect",
    "shell",
    "python",
];

/// Session-workspace source tools handled here, defined in
/// `abilities/Administrator/native_tools/tools/` since no ability attaches them. Without the
/// Administrator pack their folders are absent and the tools unavailable.
pub const WORKSPACE_TOOLS: [&str; 3] = ["workspace_seed", "source_review", "source_patch"];

/// Every tool schema the model may see: the native lists plus the current ability plugins'.
pub fn tool_schemas() -> Vec<serde_json::Value> {
    let mut schemas = native_schemas();
    schemas.extend(abilities::current_schemas());
    schemas
}
