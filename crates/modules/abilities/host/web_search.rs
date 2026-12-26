//! Web Search runs as an ability plugin (`abilities/Web/web_search`) through
//! `crate::extension_plugins`; the app makes each provider call it declares. This file
//! keeps its tool list for schemas and the startup check.
use crate::{App, CancellationToken};
use anyhow::Result;
use serde_json::{json, Value};

/// Tool folders of the ability; their schemas live in `tools/<tool>/<tool>.tool.json`.
pub const TOOLS: &[&str] = webagent_native_catalog::tool_lists::WEB_SEARCH;

/// Whether the plugin serves `name`.
pub fn owns(name: &str) -> bool {
    TOOLS.contains(&name)
}

pub fn schemas() -> Vec<Value> {
    crate::tools::folder_schemas(TOOLS)
}

#[allow(clippy::too_many_arguments)]
pub async fn execute(
    app: &App,
    sid: &str,
    rid: &str,
    generation: &str,
    pending: &str,
    name: &str,
    args: &Value,
    cancel: CancellationToken,
) -> Result<Value> {
    if let Some(refused) = refused(args, &webagent_webapp::pages::public_origin()) {
        return Ok(refused);
    }
    crate::extension_plugins::execute(crate::extension_plugins::Call {
        app,
        sid,
        run_id: rid,
        generation,
        pending,
        name,
        args,
        cancel,
        ability: "Web/web_search",
    })
    .await
}

/// The refusal of a page that is a link for the person: reading it would send the link to the
/// service that fetches pages.
fn refused(args: &Value, origin: &str) -> Option<Value> {
    let handover = |url| webagent_browser::opens_handover(url, origin);
    args["url"].as_str().is_some_and(handover).then(
        || json!({"status":"denied","no_effect":true,"output":webagent_browser::HANDOVER_REFUSED}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_for_the_person_is_not_read() {
        let refused = |url: &str| refused(&json!({"url":url}), "https://app.example");
        let denied = refused("https://app.example/handover#link");
        assert_eq!(
            denied.map(|said| said["status"].clone()),
            Some(json!("denied"))
        );
        assert_eq!(refused("https://other.example/handover"), None);
        assert_eq!(
            super::refused(&json!({"query":"a"}), "https://app.example"),
            None
        );
    }
}
