//! The optimization plugin's host side lives in `webagent_native_catalog::optimization`
//! (root split 3b, release 4). This module keeps the root's names and the lifecycle probe test,
//! which `tests/optimization_plugin_acceptance.py` runs as `optimization::tests::probe_loop_generation`.
pub(crate) use webagent_native_catalog::optimization::{
    available, declaration, folder, generation, init, installed, installed_generation,
    installed_guidance,
};
#[cfg(test)]
use serde_json::json;
#[cfg(test)]
use std::path::PathBuf;

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    #[ignore = "external API/loop lifecycle acceptance helper"]
    async fn probe_loop_generation() {
        let root = PathBuf::from(std::env::var("V3_STATE_ROOT").expect("isolated state root"));
        init(&root, "loop").await;
        let expected = std::env::var("OPTIMIZATION_EXPECTED_AVAILABLE")
            .expect("expected availability")
            == "true";
        assert_eq!(available(), expected);
        let catalog = crate::abilities::Catalog::load(&PathBuf::from(
            std::env::var("V3_ABILITIES_ROOT")
                .unwrap_or_else(|_| format!("{}/abilities", env!("CARGO_MANIFEST_DIR"))),
        ))
        .unwrap();
        assert_eq!(catalog.known("optimization"), expected);
        let names = catalog.schemas_with(
            &json!([]),
            &json!({"visibility":{"optimization":"loaded"}}),
            &json!({"active":[],"suppressed":[]}),
        );
        assert_eq!(
            names.iter().any(|s| s["name"] == "performance_work"),
            expected
        );
        assert_eq!(installed_guidance().is_some(), expected);
    }
}
