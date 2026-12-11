//! improvement_write: draft or settle one of the session's improvement reports
//! (docs/improvement-reports.md). The rules are in `webagent-improvement-reports`; this
//! adapter reads and saves the session's reports under fresh run authority.
use crate::{Call, NativeHost};
use anyhow::{bail, Result};
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;
use webagent_improvement_reports::{self as rules, Reports};

/// The chat's Improvements panel reads the session's reports with these (src/api/user.rs).
pub use rules::{key as reports_key, panel};

/// Tools this adapter executes; their schemas live in the ability's `tools/<tool>/<tool>.tool.json`.
pub const TOOLS: &[&str] = &[rules::TOOL];
/// Whether this adapter executes tool `name`.
#[must_use]
pub fn owns(name: &str) -> bool {
    TOOLS.contains(&name)
}
/// Argument types of this family's tools, checked against their tool.json by the crate test.
pub const ARGUMENT_TYPES: &[webagent_abilities::tool_arguments::ArgumentType] =
    &[webagent_abilities::argument_type!(
        "improvement_write",
        rules::Write
    )];

/// Run `improvement_write` under fresh run authority at `call`'s position.
pub async fn execute(
    host: &dyn NativeHost,
    call: Call<'_>,
    name: &str,
    args: &Value,
    cancel: CancellationToken,
) -> Result<Value> {
    if !owns(name) {
        bail!("Unknown improvement reports tool");
    }
    // A refused argument changes nothing: say so with the reason, so the engine does not
    // report an unknown outcome and the corrected call is not held as a repeat.
    let rejected = |error: anyhow::Error| {
        json!({"status":"rejected","no_effect":true,"error_kind":"invalid_arguments",
            "output":error.to_string()})
    };
    let request: rules::Write = match webagent_abilities::tool_arguments::read(name, args) {
        Ok(request) => request,
        Err(error) => return Ok(rejected(error)),
    };
    host.authorize(call, name, args, &cancel).await?;
    let key = rules::key(call.sid);
    let mut reports: Reports = match host.store().get(&key).await? {
        Some(value) => serde_json::from_value(value)?,
        None => Reports::default(),
    };
    let change = match rules::write(&mut reports, request) {
        Ok(change) => change,
        Err(error) => return Ok(rejected(error)),
    };
    host.store()
        .put(&key, &serde_json::to_value(&reports)?)
        .await?;
    let left = rules::unsettled(&reports);
    Ok(json!({"status":"success","output":{"change":change,
        "unsettled":if left.is_empty() { "none".to_owned() } else { left.join(", ") }}}))
}

#[cfg(test)]
mod tests {
    #[test]
    fn schemas_match_owned_tools() {
        let names: Vec<_> = crate::schemas(super::TOOLS)
            .iter()
            .map(|s| s["name"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(names, ["improvement_write"]);
    }
}
