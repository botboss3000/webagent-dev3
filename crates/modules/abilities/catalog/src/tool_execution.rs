//! The Engine's action catalog for the native tools (`NativeActions`) and the tool execution
//! settings bound to it, moved from the root's `src/tool_execution.rs` (root split T2a), so the
//! Engine's generic execution code is instantiated here, not in the root.
use anyhow::Result;
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NativeActions;
impl webagent_engine::tools::execution::ActionCatalog for NativeActions {
    type Protection = webagent_actions::Protection;
    fn supported(name: &str) -> bool {
        crate::actions_supported(name)
    }
    fn default_protection(name: &str) -> Option<Self::Protection> {
        crate::actions_default_on(name).then_some(webagent_actions::Protection::On)
    }
    fn is_read(name: &str) -> bool {
        crate::is_read(name)
    }
    fn retry(name: &str) -> webagent_engine::tools::retry_guard::Retry {
        crate::retry(name)
    }
}
pub type Settings = webagent_engine::tools::execution::Settings<NativeActions>;
pub fn advanced_policies(name: &str) -> Value {
    webagent_engine::tools::execution::advanced_policies::<NativeActions>(name)
}
pub fn resolve(value: &Value, name: &str) -> Result<Settings> {
    webagent_engine::tools::execution::resolve::<NativeActions>(value, name)
}
