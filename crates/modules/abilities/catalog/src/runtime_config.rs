//! The loop runtime configuration type, bound to the native tool schemas it validates
//! against (moved from the root's `src/runtime_config.rs`, which keeps saving and its tests).
use anyhow::Result;

#[derive(Clone)]
pub struct NativeSchemas;
impl webagent_engine::runtime::config::SchemaCatalog for NativeSchemas {
    fn schemas() -> Result<Vec<serde_json::Value>> {
        Ok(crate::tool_schemas())
    }
}
pub type Config = webagent_engine::runtime::config::Config<NativeSchemas>;
