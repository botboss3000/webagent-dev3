//! The native tool schema lists: which compiled handlers exist, their schemas from tool
//! folders (core, live packages, MCP, the Administrator pack), the startup definition check and
//! the normalization every schema gets before the model sees it. Moved from the root's
//! `src/engine/tools/mod.rs` (root split 3b, release 3); the root re-exports these names.
use crate::{administrator, mcp, retry, tool_lists, CODEBASE_TOOLS, WORKSPACE_TOOLS};
use serde_json::{json, Value};
use std::sync::OnceLock;
use webagent_native_tools as native;

/// Whether repeat protection is on for `name` when no setting chooses otherwise. The root's
/// actions host re-exports it.
pub fn actions_default_on(name: &str) -> bool {
    webagent_actions::default_on(name)
        || webagent_abilities::tool_definitions::get(name)
            .is_some_and(|d| d.duplicate_protection.is_some())
}

/// Whether the actions ledger handles `name`: its `tool.json` declares repeat protection or
/// is on the `ledger` record rung or above (or it is the owner-purchase fixture). The root's actions host re-exports it.
pub fn actions_supported(name: &str) -> bool {
    webagent_actions::supported(name)
        || webagent_abilities::tool_definitions::get(name)
            .is_some_and(|d| d.duplicate_protection.is_some() || d.ledgered)
}

/// Compiled handlers whose schemas, effect and role defaults live in tool folders.
pub fn folder_handlers() -> impl Iterator<Item = &'static str> {
    [
        native::web_access::TOOLS,
        tool_lists::WEB_SEARCH,
        tool_lists::WIDGET_CONTROL,
        native::human_escalation::TOOLS,
        native::reply_buttons::TOOLS,
        native::sandbox::TOOLS,
        native::knowledge_files::TOOLS,
        native::task_list::TOOLS,
        native::main_notes::TOOLS,
        native::webhooks::TOOLS,
        native::wiki::TOOLS,
        native::decision::TOOLS,
        native::directory_decision::TOOLS,
        native::user_files::TOOLS,
        tool_lists::AGENT_MANAGEMENT,
        tool_lists::IMAGE_GENERATION,
        tool_lists::DESIGNER,
        tool_lists::CONFIG_CONTROLLER,
        tool_lists::ACCOUNT,
        webagent_abilities::base::FOLDER_TOOLS,
        webagent_abilities::base::CREDENTIAL_TOOLS,
        webagent_abilities::base::SELF_EDITING_TOOLS,
        webagent_abilities::base::UTILITY_TOOLS,
        webagent_abilities::scripts::TOOLS,
        native::app_control::TOOLS,
        native::orchestration::TOOLS,
        webagent_browser::TOOLS,
        webagent_cloudflare::TOOLS,
        webagent_git_hosts::TOOLS,
        native::issue_reporting::TOOLS,
        native::shop::TOOLS,
    ]
    .into_iter()
    .flatten()
    .copied()
}

/// Schemas for `names` from their tool folders. A tool whose folder is missing or invalid
/// is left out, so the model never sees it and the catalog marks it unsupported.
pub fn folder_schemas(names: &[&str]) -> Vec<Value> {
    names
        .iter()
        .filter_map(|name| webagent_abilities::tool_definitions::get(name))
        .map(webagent_abilities::tool_definitions::ToolDefinition::schema)
        .collect()
}

/// Startup check, both ways: every folder handler has a valid definition and every
/// definition has a compiled handler. Each problem disables only its own tool.
pub fn definition_problems() -> Vec<String> {
    use webagent_abilities::tool_definitions as definitions;
    let pack = administrator::pack_tools();
    let mut handlers: std::collections::BTreeSet<&str> = folder_handlers()
        .chain(
            webagent_abilities::package::AUTOMATION_TOOLS
                .iter()
                .copied(),
        )
        .chain(mcp::TOOLS.iter().copied())
        .collect();
    handlers.extend(pack.iter().map(String::as_str));
    if !pack.is_empty() {
        handlers.extend(native::user_messages::TOOLS);
        handlers.extend(CODEBASE_TOOLS);
        handlers.extend(WORKSPACE_TOOLS);
    }
    let mut problems = definitions::problems().to_vec();
    problems.extend(
        handlers
            .iter()
            .filter(|name| definitions::get(name).is_none())
            .map(|name| {
                format!("Compiled tool {name} has no tool folder definition; it is disabled")
            }),
    );
    let pending = pending_tools();
    let plugin = plugin_tools();
    problems.extend(
        definitions::definitions()
            .keys()
            .filter(|name| {
                !handlers.contains(name.as_str())
                    && !pending.contains(name.as_str())
                    && !plugin.contains(name.as_str())
            })
            .map(|name| {
                format!("Tool folder {name} has no compiled handler; it is listed but cannot run")
            }),
    );
    problems
}

/// Tools listed by abilities whose manifest says `"readiness": "pending"`: catalog-only
/// definitions that are expected to have no compiled handler yet.
fn pending_tools() -> std::collections::BTreeSet<String> {
    let Some(root) = webagent_abilities::tool_definitions::root() else {
        return Default::default();
    };
    let groups = std::fs::read_dir(root).into_iter().flatten().flatten();
    groups
        .flat_map(|group| {
            std::fs::read_dir(group.path())
                .into_iter()
                .flatten()
                .flatten()
        })
        .filter_map(|ability| {
            let id = ability.file_name().to_string_lossy().into_owned();
            let bytes = std::fs::read(ability.path().join(format!("{id}.json"))).ok()?;
            let manifest: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
            (manifest["readiness"] == "pending").then(|| manifest["tools"].clone())
        })
        .flat_map(|tools| {
            tools
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|tool| tool.as_str().map(str::to_owned))
                .collect::<Vec<_>>()
        })
        .collect()
}

/// Tools of abilities that ship a `plugin.json`: they run through the generic
/// ability-plugin executor instead of a compiled handler, so their tool folders
/// do not need a matching handler in `definition_problems`.
fn plugin_tools() -> std::collections::BTreeSet<String> {
    let Some(root) = webagent_abilities::tool_definitions::root() else {
        return Default::default();
    };
    let groups = std::fs::read_dir(root).into_iter().flatten().flatten();
    groups
        .flat_map(|group| {
            std::fs::read_dir(group.path())
                .into_iter()
                .flatten()
                .flatten()
        })
        .filter_map(|ability| {
            let id = ability.file_name().to_string_lossy().into_owned();
            if !ability.path().join("plugin.json").is_file() {
                return None;
            }
            let bytes = std::fs::read(ability.path().join(format!("{id}.json"))).ok()?;
            let manifest: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
            Some(manifest["tools"].clone())
        })
        .flat_map(|tools| {
            tools
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|tool| tool.as_str().map(str::to_owned))
                .collect::<Vec<_>>()
        })
        .collect()
}
/// Declare the reserved repeat arguments on repeat-guarded tools: tool bridges that enforce a
/// schema drop undeclared fields, which would leave a held repeat impossible to confirm.
/// Strict schemas are left alone, since strict mode requires every declared field.
pub fn advertise_repeat(schemas: &mut [Value]) {
    use webagent_engine::tools::retry_guard::{Risk, REPEAT_ARG, REPEAT_REASON_ARG};
    for schema in schemas {
        let Some(name) = schema["name"].as_str().map(str::to_owned) else {
            continue;
        };
        if schema["strict"] == true || matches!(retry(&name).risk, Risk::None | Risk::Exempt) {
            continue;
        }
        let risk = retry(&name).risk;
        if let Some(properties) = schema["parameters"]["properties"].as_object_mut() {
            properties.entry(REPEAT_ARG).or_insert_with(|| {
                json!({"type":"string","description":"Only to repeat an earlier identical call on purpose: that call's ID, as the repeat guard's result names it."})
            });
            if matches!(risk, Risk::High) {
                properties.entry(REPEAT_REASON_ARG).or_insert_with(|| {
                    json!({"type":"string","description":"Required for a high-risk repeat: a short reason why repeating this exact call is intended (shown to the user in the approval card)."})
                });
            }
        }
    }
}
pub fn native_schemas() -> Vec<Value> {
    let mut schemas = native_schemas_without_administrator();
    schemas.extend(administrator::schemas());
    schemas
}
/// The core native tool schemas (built once) and their names. LOOP-CPU fix 1: the catalog asks
/// "is this a core tool?" from the name set instead of copying the whole list per name.
fn core_native() -> &'static (Vec<Value>, std::collections::HashSet<String>) {
    static CORE: OnceLock<(Vec<Value>, std::collections::HashSet<String>)> = OnceLock::new();
    CORE.get_or_init(|| {
        let schemas = core_native_schemas();
        let names = schemas
            .iter()
            .filter_map(|schema| schema["name"].as_str().map(str::to_owned))
            .collect();
        (schemas, names)
    })
}
/// Whether `name` is a core native tool (not the live module or MCP tools).
pub fn core_native_supported(name: &str) -> bool {
    core_native().1.contains(name)
}
/// The names `native_schemas_without_administrator` adds to the core list: the live optional
/// package tools (modules, MCP), read now and never kept here.
pub fn live_tool_names() -> std::collections::HashSet<String> {
    webagent_extensions_registry::schemas()
        .iter()
        .chain(mcp::schemas().iter())
        .filter_map(|schema| schema["name"].as_str().map(str::to_owned))
        .collect()
}
pub fn native_schemas_without_administrator() -> Vec<Value> {
    let mut schemas = core_native().0.clone();
    // Optional package schemas are live; a cached core catalog cannot resurrect removed tools.
    schemas.extend(webagent_extensions_registry::schemas());
    schemas.extend(mcp::schemas());
    schemas
}
fn core_native_schemas() -> Vec<Value> {
    for problem in definition_problems() {
        eprintln!("{problem}");
    }
    let mut schemas = native::schemas(&WORKSPACE_TOOLS);
    schemas.extend(native::schemas(&CODEBASE_TOOLS));
    schemas.extend(native::schemas(native::web_access::TOOLS));
    schemas.extend(folder_schemas(tool_lists::WEB_SEARCH));
    schemas.extend(folder_schemas(tool_lists::WIDGET_CONTROL));
    schemas.extend(native::schemas(native::human_escalation::TOOLS));
    schemas.extend(native::schemas(native::reply_buttons::TOOLS));
    schemas.extend(native::schemas(native::sandbox::TOOLS));
    schemas.extend(native::schemas(native::knowledge_files::TOOLS));
    schemas.extend(native::schemas(native::task_list::TOOLS));
    schemas.extend(native::schemas(native::main_notes::TOOLS));
    schemas.extend(native::schemas(native::webhooks::TOOLS));
    schemas.extend(native::schemas(native::wiki::TOOLS));
    schemas.extend(native::schemas(native::decision::TOOLS));
    schemas.extend(native::schemas(native::directory_decision::TOOLS));
    schemas.extend(native::schemas(native::user_files::TOOLS));
    schemas.extend(folder_schemas(tool_lists::AGENT_MANAGEMENT));
    schemas.extend(folder_schemas(tool_lists::IMAGE_GENERATION));
    schemas.extend(folder_schemas(tool_lists::DESIGNER));
    schemas.extend(folder_schemas(tool_lists::CONFIG_CONTROLLER));
    schemas.extend(folder_schemas(tool_lists::ACCOUNT));
    schemas.extend(native::schemas(native::app_control::TOOLS));
    schemas.extend(native::schemas(native::orchestration::TOOLS));
    schemas.extend(native::schemas(webagent_browser::TOOLS));
    schemas.extend(native::schemas(webagent_cloudflare::TOOLS));
    schemas.extend(native::schemas(webagent_git_hosts::TOOLS));
    schemas.extend(native::schemas(webagent_abilities::base::TOOLS));
    schemas.extend(native::schemas(webagent_abilities::scripts::TOOLS));
    schemas.extend(native::schemas(webagent_abilities::base::CREDENTIAL_TOOLS));
    schemas.extend(native::schemas(
        webagent_abilities::base::SELF_EDITING_TOOLS,
    ));
    schemas.extend(native::schemas(webagent_abilities::base::UTILITY_TOOLS));
    schemas.extend(native::schemas(native::issue_reporting::TOOLS));
    schemas.extend(native::schemas(native::user_messages::TOOLS));
    schemas.extend(native::schemas(native::shop::TOOLS));
    #[cfg(any(test, feature = "test-support"))] schemas.push(json!({"type":"function","name":"test_owner_purchase","description":"Development-only owner authorization fixture",
            "authorization":{"kind":"credential_owner","credential_kind":"test"},
            "parameters":{"type":"object","properties":{},"required":[],"additionalProperties":false}}));
    normalize_native_schemas(schemas)
}
/// Apply existing fixed action/nullable-optional transformations before catalog identity is computed.
pub fn normalize_native_schemas(mut schemas: Vec<Value>) -> Vec<Value> {
    advertise_repeat(&mut schemas);
    for schema in &mut schemas {
        if actions_supported(schema["name"].as_str().unwrap_or("")) {
            schema["parameters"]["properties"]["_action"] = json!({"type":["object","null"],
                    "properties":{"id":{"type":"string","minLength":1,"maxLength":128},
                    "separate_from":{"type":["string","null"],"maxLength":128}},
                    "required":["id"],"additionalProperties":false,
                    "description":"Stable intended-action ID. Reuse for identical retries. Matching additional actions require a prior action reference, fresh user intent and human authorization; new IDs cannot bypass protection."});
        }
    }
    // Responses may require every property: nullable optional fields keep
    // live file calls and action-specific build arguments representable.
    for schema in &mut schemas {
        if matches!(
            schema["name"].as_str(),
            Some(
                "file_list"
                    | "file_read"
                    | "file_search"
                    | "file_edit"
                    | "file_write"
                    | "build_work"
                    | "build_edit"
                    | "build_release"
                    | "build_status"
            )
        ) {
            let required = schema["parameters"]["required"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            let properties = schema["parameters"]["properties"]
                .as_object_mut()
                .expect("native schemas declare properties");
            for (key, property) in properties {
                if required
                    .iter()
                    .any(|value| value.as_str() == Some(key.as_str()))
                {
                    continue;
                }
                if let Some(kind) = property["type"].as_str().map(str::to_owned) {
                    property["type"] = json!([kind, "null"]);
                }
                if let Some(values) = property.get_mut("enum").and_then(Value::as_array_mut) {
                    if !values.contains(&Value::Null) {
                        values.push(Value::Null);
                    }
                }
            }
        }
    }
    schemas
}
