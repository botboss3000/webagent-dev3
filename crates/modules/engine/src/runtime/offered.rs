//! The tools one run may use now: what its model is offered.
use super::ports::{
    AgentPolicy, ChatAuthority, NativePolicy, RunObservation, RunPresentation, ScopedStorage,
};
use super::{config, Runtime};
use crate::ports::{AdmissionEffects, ChatEffects, NotificationEffects, UsageEffects};
use serde_json::Value;
use std::collections::BTreeMap;
use webagent_abilities::ToolGate;
use webagent_access as access;

/// Tools offered and authorized in every session without loading their ability
/// (`core: true` in `<tool>.tool.json`); tool policy still applies.
pub(super) fn always_on(name: &str) -> bool {
    webagent_abilities::tool_definitions::is_core(name)
}

/// The schemas of the tools `access` may use in a run of `agent_id`: those its `gates` leave on
/// and the core tools, less what the live tool decision refuses, with the choices this agent
/// has off taken out of the arguments.
pub fn offered_tools<S, C, B, A, H, M, X>(
    app: &Runtime<S, C, B, A, H, M, X>,
    access: &access::authority::LiveAccess,
    agent_id: &str,
    visibility: &Value,
    all_schemas: Vec<Value>,
    gates: &BTreeMap<String, ToolGate>,
) -> Vec<Value>
where
    S: ScopedStorage
        + ChatEffects
        + AdmissionEffects
        + NotificationEffects
        + UsageEffects
        + RunObservation
        + RunPresentation,
    C: config::SchemaCatalog,
    B: crate::context::abilities::Catalog,
    A: super::actions::Actions<S>,
    H: ChatAuthority<S>,
    X: AgentPolicy<S> + NativePolicy,
{
    let mut schemas = webagent_abilities::ToolGate::offered(all_schemas.clone(), gates);
    // Core tools are offered without loading their ability.
    for schema in all_schemas {
        let name = schema["name"].as_str().unwrap_or("");
        if always_on(name) && !schemas.iter().any(|s| s["name"] == name) {
            schemas.push(schema);
        }
    }
    schemas
        .into_iter()
        .map(|mut schema| {
            // Without delegation, start_session only forks: the agent never
            // sees an agent_id to pass. Messaging preflight still refuses it.
            if schema["name"] == "start_session"
                && !webagent_abilities::controls::delegation_allowed(
                    &visibility["settings"]["agent_management"],
                    agent_id,
                )
            {
                if let Some(properties) = schema["parameters"]["properties"].as_object_mut() {
                    properties.remove("agent_id");
                }
            }
            // Offer only the providers this agent switched on; a refused choice
            // is not a choice.
            if schema["name"] == "web_search" {
                let providers = webagent_abilities::controls::web_search_providers(
                    &visibility["settings"]["web_search"],
                );
                if let Some(properties) = schema["parameters"]["properties"].as_object_mut() {
                    if providers.is_empty() {
                        properties.remove("provider");
                    } else {
                        properties.insert(
                            "provider".into(),
                            serde_json::json!({"type":"string","enum":providers}),
                        );
                    }
                }
            }
            schema
        })
        .filter(|schema| {
            let name = schema["name"].as_str().unwrap_or("");
            if always_on(name) {
                access.tool_decision(name, true, true).permission != access::Permission::Off
            } else {
                let gate = gates.get(name).cloned().unwrap_or_default();
                app.live_tool_decision_gated(access, name, visibility, &gate)
                    .offered()
            }
        })
        .collect()
}
