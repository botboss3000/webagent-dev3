//! The Administrator tools' schema side (moved from the root's `tools/administrator.rs` and
//! `tools/administrator_absent.rs`, which re-export it). Without the `administrator` feature
//! there are no Administrator schemas.
use serde_json::Value;

/// Whether `name` is an Administrator native tool.
#[cfg(feature = "administrator")]
pub fn supported_schema_name(name: &str) -> bool {
    webagent_administration::tools::supported(name)
}
/// Whether `name` is an Administrator native tool: never in this build.
#[cfg(not(feature = "administrator"))]
pub fn supported_schema_name(_: &str) -> bool {
    false
}

#[cfg(feature = "administrator")]
pub fn pack_tools() -> Vec<String> {
    if !webagent_administration::tools::installed() {
        return Vec::new();
    }
    webagent_administration::tools::TOOLS
        .iter()
        .map(|name| (*name).to_owned())
        .collect()
}
/// Tool folders of an installed Administrator pack, which this build has no handlers for:
/// the definition check counts them as handled, since the catalog skips that group and
/// they report unavailable like a missing ability.
#[cfg(not(feature = "administrator"))]
pub fn pack_tools() -> Vec<String> {
    use webagent_abilities::tool_definitions as definitions;
    let Some(root) = definitions::root() else {
        return Vec::new();
    };
    std::fs::read_dir(root.join("Administrator"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|ability| definitions::read_folder(&ability.path()).ok().flatten())
        .flatten()
        .map(|tool| tool.name)
        .collect()
}

/// Administrator schemas from the tool folders this process reads definitions from,
/// normalized for the model. Catalog snapshots carry their own copy.
#[cfg(feature = "administrator")]
pub fn schemas() -> Vec<Value> {
    let definitions = webagent_administration::tools::TOOLS
        .iter()
        .filter_map(|name| webagent_abilities::tool_definitions::get(name))
        .map(webagent_abilities::tool_definitions::ToolDefinition::schema)
        .collect();
    crate::normalize_native_schemas(definitions)
}
/// Administrator schemas: none in this build.
#[cfg(not(feature = "administrator"))]
pub fn schemas() -> Vec<Value> {
    Vec::new()
}
