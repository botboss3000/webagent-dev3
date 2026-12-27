//! Content-free call inclusion reports and a static boundary to the authoritative Abilities catalog.
use anyhow::Result;
use serde_json::Value;
use std::path::Path;
pub use webagent_context_contracts::abilities::{AbilityContext, AbilityInclusion, SkillInclusion};

/// Abilities retains source selection, classification, availability and native/plugin declarations.
/// The Engine borrows already-authorized views; implementations do not receive App or Engine state bundles.
pub trait Catalog: Clone + Send + Sync + 'static {
    fn all_schemas(&self) -> Vec<Value>;
    fn capability_guidance(
        &self,
        entries: &[Value],
        schemas: &[Value],
        visibility: &Value,
        state: &Value,
        loaded: &Value,
        loaded_skills: &Value,
    ) -> Vec<webagent_capability_contracts::Guidance>;
    fn catalog_with(&self, visibility: &Value, state: &Value) -> Vec<Value>;
    /// LOOP-CPU fix 2: what decides "installed" (drift, live module and MCP names), read once at
    /// the run step's top for that step's selection, gates, description and guidance below.
    fn step_presence(&self) -> webagent_abilities::Presence;
    fn selected_state_in(
        &self,
        visibility: &Value,
        state: &Value,
        loaded: &Value,
        presence: &webagent_abilities::Presence,
    ) -> Value;
    fn tool_gates_in(
        &self,
        visibility: &Value,
        state: &Value,
        loaded: &Value,
        presence: &webagent_abilities::Presence,
    ) -> std::collections::BTreeMap<String, webagent_abilities::ToolGate>;
    fn catalog_with_in(
        &self,
        visibility: &Value,
        state: &Value,
        presence: &webagent_abilities::Presence,
    ) -> Vec<Value>;
    #[allow(clippy::too_many_arguments)]
    fn capability_guidance_in(
        &self,
        entries: &[Value],
        schemas: &[Value],
        visibility: &Value,
        state: &Value,
        loaded: &Value,
        loaded_skills: &Value,
        presence: &webagent_abilities::Presence,
    ) -> Vec<webagent_capability_contracts::Guidance>;
    fn context_inclusion(
        &self,
        entries: &[Value],
        schemas: &[Value],
        visibility: &Value,
        state: &Value,
        loaded: &Value,
        loaded_skills: &Value,
    ) -> Vec<AbilityInclusion>;
    fn live_version(&self) -> String;
    fn plugin_binding(&self, name: &str) -> Option<Value>;
    fn published(&self) -> bool;
    fn schemas_with(&self, loaded: &Value, visibility: &Value, state: &Value) -> Vec<Value>;
    fn required_model_roles(&self, visibility: &Value, state: &Value) -> Vec<(String, String)>;
    fn tool_gates(
        &self,
        visibility: &Value,
        state: &Value,
        loaded: &Value,
    ) -> std::collections::BTreeMap<String, webagent_abilities::ToolGate>;
    fn schemas_gated(
        &self,
        gates: &std::collections::BTreeMap<String, webagent_abilities::ToolGate>,
    ) -> Vec<Value>;
    fn selected_state(&self, visibility: &Value, state: &Value, loaded: &Value) -> Value;
    fn snapshot_root(&self) -> &Path;
    fn source_root(&self) -> Option<&Path>;
    fn version(&self) -> &str;
    fn tool_gate(
        &self,
        name: &str,
        visibility: &Value,
        state: &Value,
        loaded: &Value,
    ) -> (bool, bool);
    fn tool_abilities(
        &self,
        name: &str,
        visibility: &Value,
        state: &Value,
        loaded: &Value,
    ) -> Vec<String>;
    /// The abilities whose skills can be listed with these rights.
    fn skill_abilities(
        &self,
        visibility: &Value,
        state: &Value,
        allow_ability: &dyn Fn(&str) -> bool,
        allow_tool: &dyn Fn(&str) -> bool,
    ) -> Vec<String>;
    fn tool_off(&self, name: &str, visibility: &Value) -> bool;
    /// Whether an Administrator-group ability provides the tool.
    fn administrator_tool(&self, name: &str) -> bool;
    fn native_snapshot_current(&self) -> Result<bool>;
    fn current(&self) -> Result<Self>;
}

impl<H: webagent_abilities::Host> Catalog for webagent_abilities::Catalog<H> {
    fn all_schemas(&self) -> Vec<Value> {
        webagent_abilities::Catalog::<H>::all_schemas(self)
    }
    fn capability_guidance(
        &self,
        entries: &[Value],
        schemas: &[Value],
        visibility: &Value,
        state: &Value,
        loaded: &Value,
        loaded_skills: &Value,
    ) -> Vec<webagent_capability_contracts::Guidance> {
        webagent_abilities::Catalog::<H>::capability_guidance(
            self,
            entries,
            schemas,
            visibility,
            state,
            loaded,
            loaded_skills,
        )
    }
    fn catalog_with(&self, visibility: &Value, state: &Value) -> Vec<Value> {
        webagent_abilities::Catalog::<H>::catalog_with(self, visibility, state)
    }
    fn step_presence(&self) -> webagent_abilities::Presence {
        webagent_abilities::Catalog::<H>::step_presence()
    }
    fn selected_state_in(
        &self,
        visibility: &Value,
        state: &Value,
        loaded: &Value,
        presence: &webagent_abilities::Presence,
    ) -> Value {
        webagent_abilities::Catalog::<H>::selected_state_in(
            self, visibility, state, loaded, presence,
        )
    }
    fn tool_gates_in(
        &self,
        visibility: &Value,
        state: &Value,
        loaded: &Value,
        presence: &webagent_abilities::Presence,
    ) -> std::collections::BTreeMap<String, webagent_abilities::ToolGate> {
        webagent_abilities::Catalog::<H>::tool_gates_in(self, visibility, state, loaded, presence)
    }
    fn catalog_with_in(
        &self,
        visibility: &Value,
        state: &Value,
        presence: &webagent_abilities::Presence,
    ) -> Vec<Value> {
        webagent_abilities::Catalog::<H>::catalog_with_in(self, visibility, state, presence)
    }
    fn capability_guidance_in(
        &self,
        entries: &[Value],
        schemas: &[Value],
        visibility: &Value,
        state: &Value,
        loaded: &Value,
        loaded_skills: &Value,
        presence: &webagent_abilities::Presence,
    ) -> Vec<webagent_capability_contracts::Guidance> {
        webagent_abilities::Catalog::<H>::capability_guidance_in(
            self,
            entries,
            schemas,
            visibility,
            state,
            loaded,
            loaded_skills,
            presence,
        )
    }
    fn context_inclusion(
        &self,
        entries: &[Value],
        schemas: &[Value],
        visibility: &Value,
        state: &Value,
        loaded: &Value,
        loaded_skills: &Value,
    ) -> Vec<AbilityInclusion> {
        webagent_abilities::Catalog::<H>::context_inclusion(
            self,
            entries,
            schemas,
            visibility,
            state,
            loaded,
            loaded_skills,
        )
    }
    fn live_version(&self) -> String {
        webagent_abilities::Catalog::<H>::live_version(self)
    }
    fn plugin_binding(&self, name: &str) -> Option<Value> {
        webagent_abilities::Catalog::<H>::plugin_binding(self, name)
    }
    fn published(&self) -> bool {
        webagent_abilities::Catalog::<H>::published(self)
    }
    fn schemas_with(&self, loaded: &Value, visibility: &Value, state: &Value) -> Vec<Value> {
        webagent_abilities::Catalog::<H>::schemas_with(self, loaded, visibility, state)
    }
    fn required_model_roles(&self, visibility: &Value, state: &Value) -> Vec<(String, String)> {
        webagent_abilities::Catalog::<H>::required_model_roles(self, visibility, state)
    }
    fn tool_gates(
        &self,
        visibility: &Value,
        state: &Value,
        loaded: &Value,
    ) -> std::collections::BTreeMap<String, webagent_abilities::ToolGate> {
        webagent_abilities::Catalog::<H>::tool_gates(self, visibility, state, loaded)
    }
    fn schemas_gated(
        &self,
        gates: &std::collections::BTreeMap<String, webagent_abilities::ToolGate>,
    ) -> Vec<Value> {
        webagent_abilities::Catalog::<H>::schemas_gated(self, gates)
    }
    fn selected_state(&self, visibility: &Value, state: &Value, loaded: &Value) -> Value {
        webagent_abilities::Catalog::<H>::selected_state(self, visibility, state, loaded)
    }
    fn snapshot_root(&self) -> &Path {
        webagent_abilities::Catalog::<H>::snapshot_root(self)
    }
    fn source_root(&self) -> Option<&Path> {
        webagent_abilities::Catalog::<H>::source_root(self)
    }
    fn version(&self) -> &str {
        webagent_abilities::Catalog::<H>::version(self)
    }
    fn tool_gate(
        &self,
        name: &str,
        visibility: &Value,
        state: &Value,
        loaded: &Value,
    ) -> (bool, bool) {
        webagent_abilities::Catalog::<H>::tool_gate(self, name, visibility, state, loaded)
    }
    fn tool_abilities(
        &self,
        name: &str,
        visibility: &Value,
        state: &Value,
        loaded: &Value,
    ) -> Vec<String> {
        webagent_abilities::Catalog::<H>::tool_abilities(self, name, visibility, state, loaded)
    }
    fn skill_abilities(
        &self,
        visibility: &Value,
        state: &Value,
        allow_ability: &dyn Fn(&str) -> bool,
        allow_tool: &dyn Fn(&str) -> bool,
    ) -> Vec<String> {
        webagent_abilities::Catalog::<H>::skill_abilities(
            self,
            visibility,
            state,
            allow_ability,
            allow_tool,
        )
    }
    fn tool_off(&self, name: &str, visibility: &Value) -> bool {
        webagent_abilities::Catalog::<H>::tool_off(self, name, visibility)
    }
    fn administrator_tool(&self, name: &str) -> bool {
        webagent_abilities::Catalog::<H>::administrator_tool(self, name)
    }
    fn native_snapshot_current(&self) -> Result<bool> {
        webagent_abilities::Catalog::<H>::native_snapshot_current(self)
    }
    fn current(&self) -> Result<Self> {
        if let Some(root) = H::selected_source()? {
            webagent_abilities::Catalog::<H>::snapshot_current(self, &root.join("abilities"))
        } else {
            webagent_abilities::Catalog::<H>::load_current(self.snapshot_root())
        }
    }
}
