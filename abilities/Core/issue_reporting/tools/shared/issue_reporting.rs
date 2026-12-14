//! issue_reporting: report a bug, improvement or friction; read the tracker; manage entries.
//! The database, duplicate search and field rules live in `webagent-issue-reporting`; this
//! adapter takes fresh run authority, applies the administrator gate and shapes results.
use crate::{Call, NativeHost};
use anyhow::{bail, Result};
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;
use webagent_issue_reporting as issues;

/// Tools this adapter executes; their schemas live in the ability's `tools/<tool>/<tool>.tool.json`.
pub const TOOLS: &[&str] = &[issues::TOOL_WRITE, issues::TOOL_READ, issues::TOOL_MANAGE];
/// Whether this adapter executes tool `name`.
#[must_use]
pub fn owns(name: &str) -> bool {
    TOOLS.contains(&name)
}
/// Argument types of this family's tools, checked against their tool.json by the crate test.
pub const ARGUMENT_TYPES: &[webagent_abilities::tool_arguments::ArgumentType] = &[
    webagent_abilities::argument_type!("issue_write", issues::WriteArgs),
    webagent_abilities::argument_type!("issue_read", issues::ReadArgs),
    webagent_abilities::argument_type!("issue_manage", issues::ManageArgs),
];

/// Run issue reporting tool `name` under fresh run authority at `call`'s position.
pub async fn execute(
    host: &dyn NativeHost,
    call: Call<'_>,
    name: &str,
    args: &Value,
    cancel: CancellationToken,
) -> Result<Value> {
    if !owns(name) {
        bail!("Unknown issue reporting tool");
    }
    // A refused call changes nothing: say so with the reason, so the engine does not report
    // an unknown outcome and the corrected call is not held as a repeat.
    let rejected = |reason: String| {
        json!({"status":"rejected","no_effect":true,"error_kind":"invalid_arguments",
            "output":reason})
    };
    let run = host.authorize(call, name, args, &cancel).await?;
    let agent = run["agent_id"]
        .as_str()
        .unwrap_or("shared_default")
        .to_owned();
    // Everyone writes; only an administrator searches, reads or manages the tracker.
    let administrator = name == issues::TOOL_WRITE
        || host
            .session_access(call.sid, &agent)
            .await?
            .principal
            .administrator();
    if let Some(reason) = issues::check_administrator(administrator) {
        return Ok(json!({"status":"denied","no_effect":true,"output":reason}));
    }
    let store = issues::Issues::open(&host.store().root).await?;
    match name {
        issues::TOOL_WRITE => {
            let request: issues::WriteArgs =
                match webagent_abilities::tool_arguments::read(name, args) {
                    Ok(request) => request,
                    Err(error) => return Ok(rejected(error.to_string())),
                };
            if let Some(reason) = issues::check_write(&request) {
                return Ok(rejected(reason));
            }
            let output = match store.submit(&request, call.sid, host.actor()).await? {
                Some(output) => output,
                None => {
                    return Ok(rejected(format!(
                        "No entry is numbered {}; search the tracker before adding to one.",
                        request.add_to.unwrap_or_default()
                    )))
                }
            };
            Ok(json!({"status":"success","output":output}))
        }
        issues::TOOL_READ => {
            let request: issues::ReadArgs =
                match webagent_abilities::tool_arguments::read(name, args) {
                    Ok(request) => request,
                    Err(error) => return Ok(rejected(error.to_string())),
                };
            if let Some(reason) = issues::check_read(&request) {
                return Ok(rejected(reason));
            }
            match request.action.trim() {
                "search" => Ok(json!({"status":"success","output":store.search(&request).await?})),
                _ => match store.get(request.entry.unwrap_or_default()).await? {
                    Some(output) => Ok(json!({"status":"success","output":output})),
                    None => Ok(rejected(format!(
                        "No entry is numbered {}.",
                        request.entry.unwrap_or_default()
                    ))),
                },
            }
        }
        issues::TOOL_MANAGE => {
            let request: issues::ManageArgs =
                match webagent_abilities::tool_arguments::read(name, args) {
                    Ok(request) => request,
                    Err(error) => return Ok(rejected(error.to_string())),
                };
            if let Some(reason) = issues::check_manage(&request) {
                return Ok(rejected(reason));
            }
            let entries = request.entries.as_deref().unwrap_or(&[]);
            let output = match request.action.trim() {
                "claim" => {
                    store
                        .claim(
                            entries,
                            request.broker_id.as_deref().unwrap_or(""),
                            host.actor(),
                        )
                        .await?
                }
                "resolve" => {
                    let status = request
                        .status
                        .as_deref()
                        .map(str::trim)
                        .unwrap_or("resolved");
                    let commit = request.commit.as_deref().unwrap_or("");
                    let note = request.note.as_deref().unwrap_or("");
                    store.resolve(entries, status, commit, note).await?
                }
                "merge" => {
                    store
                        .merge(
                            request.entry.unwrap_or_default(),
                            request.into.unwrap_or_default(),
                            host.actor(),
                        )
                        .await?
                }
                "feature_rename" => {
                    store
                        .feature_rename(
                            request.feature.as_deref().unwrap_or(""),
                            request.name.as_deref().unwrap_or(""),
                        )
                        .await?
                }
                "feature_merge" => {
                    store
                        .feature_merge(
                            request.feature.as_deref().unwrap_or(""),
                            request.name.as_deref().unwrap_or(""),
                        )
                        .await?
                }
                "set_priority" => {
                    store
                        .set_priority(
                            entries,
                            request.priority.as_deref().unwrap_or("normal").trim(),
                        )
                        .await?
                }
                other => bail!("Unknown issue_manage action {other}"),
            };
            Ok(json!({"status":"success","output":output}))
        }
        _ => bail!("Unknown issue reporting tool"),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn schemas_match_owned_tools() {
        let names: Vec<_> = crate::schemas(super::TOOLS)
            .iter()
            .map(|schema| schema["name"].as_str().unwrap_or_default().to_owned())
            .collect();
        assert_eq!(names, ["issue_write", "issue_read", "issue_manage"]);
    }
}
