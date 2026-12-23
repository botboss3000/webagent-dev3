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
///
/// A build-time boundary (`webagent_boundary::future`): with `dev-boundaries` on, the body is
/// compiled once, here, not again in every crate that awaits it; off (stable), it is the
/// plain future and inlines as before.
pub fn execute<'a>(
    host: &'a dyn NativeHost,
    call: Call<'a>,
    name: &'a str,
    args: &'a Value,
    cancel: CancellationToken,
) -> impl std::future::Future<Output = Result<Value>> + Send + 'a {
    webagent_boundary::future(execute_body(host, call, name, args, cancel))
}

async fn execute_body(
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
    // Everyone writes; only an administrator searches, reads or manages the tracker, so a
    // write's answer to anyone else shows no other entry's words (reporter_answer).
    let administrator = host
        .session_access(call.sid, &agent)
        .await?
        .principal
        .administrator();
    if let Some(reason) = issues::check_administrator(administrator || name == issues::TOOL_WRITE) {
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
            // Each action has its own store call; occurrence and comment name `entry`.
            let entry = request.entry.unwrap_or_default();
            let written = match request.action.trim() {
                "occurrence" => {
                    store
                        .occurrence(
                            entry,
                            request.note.as_deref().unwrap_or(""),
                            request.error_signature.as_deref().unwrap_or(""),
                            call.sid,
                            host.actor(),
                        )
                        .await?
                }
                "comment" if administrator => {
                    store
                        .comment(entry, request.body.as_deref().unwrap_or(""), host.actor())
                        .await?
                }
                "comment" => {
                    let body = request.body.as_deref().unwrap_or("");
                    let own = store.comment_own(entry, body, host.actor()).await?;
                    if own.is_none() {
                        return Ok(rejected(format!(
                            "No entry numbered {entry} that you filed; you can comment only on your own entries."
                        )));
                    }
                    own
                }
                _ => store.submit(&request, call.sid, host.actor()).await?,
            };
            let written = if administrator || request.action.trim() == "comment" {
                written
            } else {
                let occurrence_of = match request.action.trim() {
                    "occurrence" => Some(entry),
                    _ => request.add_to,
                };
                issues::reporter_answer(written, occurrence_of)
            };
            let output = match written {
                Some(output) => output,
                None => {
                    return Ok(rejected(format!(
                        "No entry is numbered {}; search the tracker before adding to one.",
                        request.add_to.unwrap_or(entry)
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
                "calibration" => {
                    Ok(json!({"status":"success","output":store.calibration().await?}))
                }
                _ => match store.get(request.entry.unwrap_or_default()).await? {
                    Some(output) => {
                        Ok(json!({"status":"success","output":newest_occurrences(output)}))
                    }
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
            let output = store.manage(&request, host.actor()).await?;
            Ok(json!({"status":"success","output":output}))
        }
        _ => bail!("Unknown issue reporting tool"),
    }
}

/// Occurrences an `issue_read get` result lists; `causes` still groups every one.
const SHOWN_OCCURRENCES: usize = 10;

/// Keep only an entry's newest occurrences, saying how many there are in all.
fn newest_occurrences(mut output: serde_json::Value) -> serde_json::Value {
    if let Some(list) = output["occurrences"].as_array_mut() {
        let total = list.len();
        if total > SHOWN_OCCURRENCES {
            list.drain(..total - SHOWN_OCCURRENCES);
            output["occurrences_total"] = json!(total);
            output["occurrences_note"] = json!(format!("Newest {SHOWN_OCCURRENCES} of {total} occurrences shown; causes groups all of them with counts and an example. The Issues admin page lists every occurrence."));
        }
    }
    output
}

#[cfg(test)]
mod tests {
    #[test]
    fn get_lists_only_the_newest_occurrences() {
        let many: Vec<_> = (1..=25)
            .map(|i| serde_json::json!({"occurrence": i}))
            .collect();
        let out = super::newest_occurrences(serde_json::json!({"occurrences": many, "causes": []}));
        assert_eq!(out["occurrences"].as_array().unwrap().len(), 10);
        assert_eq!(out["occurrences"][0]["occurrence"], 16);
        assert_eq!(out["occurrences_total"], 25);
        let few =
            super::newest_occurrences(serde_json::json!({"occurrences": [{"occurrence": 1}]}));
        assert!(few.get("occurrences_total").is_none());
    }

    #[test]
    fn schemas_match_owned_tools() {
        let names: Vec<_> = crate::schemas(super::TOOLS)
            .iter()
            .map(|schema| schema["name"].as_str().unwrap_or_default().to_owned())
            .collect();
        assert_eq!(names, ["issue_write", "issue_read", "issue_manage"]);
    }
}
