//! The MCP tools' schema side (moved from the root's extensions host `mcp/mod.rs`, which
//! re-exports it); the host keeps authority, connections and execution.
use serde_json::Value;
use webagent_extensions::mcp_bridge as bridge;

/// Handled by the root's MCP host; schemas and guidance live in `abilities/Core/mcp`.
pub const TOOLS: &[&str] = &[
    "mcp_list_connections",
    "mcp_search_servers",
    "mcp_inspect_server",
    "mcp_list_tools",
    "mcp_call_tool",
    "mcp_add_connection",
];
pub fn owns(name: &str) -> bool {
    TOOLS.contains(&name)
}
/// Schemas from the MCP tool folders; a missing or invalid folder drops only its tool.
pub fn all_schemas() -> Vec<Value> {
    TOOLS
        .iter()
        .filter_map(|name| webagent_abilities::tool_definitions::get(name))
        .map(webagent_abilities::tool_definitions::ToolDefinition::schema)
        .collect()
}
pub fn schemas() -> Vec<Value> {
    if bridge::available() {
        all_schemas()
    } else {
        Vec::new()
    }
}
