//! Thin composition of current Abilities catalog and existing trusted worker transport.
use crate::*;
pub(crate) use webagent_abilities::package::automation_service;
pub(crate) async fn execute(
    app: &App,
    sid: &str,
    name: &str,
    args: &Value,
    invocation: &str,
    binding: &Value,
    cancel: CancellationToken,
) -> Result<Value> {
    let current = crate::live_assets::catalog(&app.abilities)?;
    match webagent_abilities::package::prepare_invocation(
        &current, name, args, invocation, binding,
    )? {
        webagent_abilities::package::Invocation::Denied(value) => Ok(value),
        webagent_abilities::package::Invocation::Ready { trusted, args } => {
            let result = crate::tools::execute_trusted(
                "ability_plugin_invoke",
                &args,
                sid,
                &app.tool_socket,
                Some(trusted),
                cancel.clone(),
            )
            .await?;
            if result["status"] == "success" {
                match name {
                    "prebuild_audit_verdict" | "prebuild_audit_dispute_result" => {
                        #[cfg(feature = "administrator")]
                        return forward_verdict(app, sid, name, result, cancel).await;
                    }
                    "prebuild_audit_task_view" => {
                        #[cfg(feature = "administrator")]
                        return Ok(
                            match call_broker(app, &task_view_request(sid, &args), name, cancel)
                                .await
                            {
                                Ok(response) => {
                                    json!({"status": "success", "output": response["output"]})
                                }
                                Err(failed) => failed,
                            },
                        );
                    }
                    _ => {}
                }
            }
            Ok(result)
        }
    }
}

/// Records a successful auditor verdict with the build broker through its audit tool.
#[cfg(feature = "administrator")]
async fn forward_verdict(
    app: &App,
    sid: &str,
    name: &str,
    result: Value,
    cancel: CancellationToken,
) -> Result<Value> {
    let request = if name == "prebuild_audit_dispute_result" {
        dispute_request(sid, &result)
    } else {
        verdict_request(sid, &result)
    };
    match call_broker(app, &request, name, cancel).await {
        Ok(_) => Ok(result),
        Err(failed) => Ok(failed),
    }
}

/// How long an auditor tool waits for the build broker before refusing with a clear reason.
#[cfg(feature = "administrator")]
const BROKER_CALL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

/// The pause before a read is sent to a restarting build broker again.
#[cfg(feature = "administrator")]
const BROKER_RETRY_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// Sends one audit request to the build broker; a failed tool result when it is unreachable,
/// slow or refuses.
#[cfg(feature = "administrator")]
async fn call_broker(
    app: &App,
    request: &Value,
    name: &str,
    cancel: CancellationToken,
) -> std::result::Result<Value, Value> {
    let user = app.store.current_user_id();
    let fingerprint = json!(crate::digest(&json!(["v3_build_audit", user])));
    let session = webagent_administration::dashboard::DASHBOARD_SESSION;
    let identity = webagent_administration_host::trusted(user, session, &fingerprint, true);
    // A restarting broker drops the call: a read is safe to ask again until the time is up.
    let read_only = request["action"] == "task_view";
    let call = async {
        loop {
            let answer = crate::tools::execute_host_trusted(
                "v3_build_audit",
                request,
                session,
                &app.build_socket,
                Some(identity.clone()),
                cancel.clone(),
            )
            .await;
            if answer.is_ok() || !read_only || cancel.is_cancelled() {
                break answer;
            }
            tokio::time::sleep(BROKER_RETRY_WAIT).await;
        }
    };
    let response = match tokio::time::timeout(BROKER_CALL_TIMEOUT, call).await {
        Err(_) => return Err(broker_timeout(name)),
        Ok(Err(error)) => {
            return Err(json!({
                "status": "failed",
                "error_kind": "broker_unavailable",
                "output": format!(
                    "The build broker could not be reached for {name}: {error}. Call {name} again."
                ),
            }));
        }
        Ok(Ok(response)) => response,
    };
    if response["status"] != "success" {
        let reason = match &response["output"] {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        };
        return Err(json!({
            "status": "failed",
            "error_kind": "broker_refused",
            "output": format!("The build broker refused {name}: {reason}"),
        }));
    }
    Ok(response)
}

/// The refusal an auditor reads when the build broker did not answer in time.
#[cfg(feature = "administrator")]
fn broker_timeout(name: &str) -> Value {
    json!({
        "status": "failed",
        "error_kind": "broker_timeout",
        "output": format!(
            "The build broker did not answer {name} within {} seconds, so nothing was recorded. Call {name} once more; if it times out again, end your turn and say the broker timed out.",
            BROKER_CALL_TIMEOUT.as_secs()
        ),
    })
}

/// The broker request for an auditor's read-only view of its own task: only the caller's
/// authenticated session names it, never a model argument; the model may only pick one file's
/// whole diff with `path`.
#[cfg(feature = "administrator")]
fn task_view_request(sid: &str, args: &Value) -> Value {
    let mut request = json!({"action": "task_view", "session_id": sid});
    for field in ["path", "offset", "file", "from_line"] {
        if !args[field].is_null() {
            request[field] = args[field].clone();
        }
    }
    request
}

/// The broker request that records a dispute check: only the caller's own session names it.
#[cfg(feature = "administrator")]
fn dispute_request(sid: &str, result: &Value) -> Value {
    json!({"action": "dispute_result", "session_id": sid,
        "results": result["output"]["results"].clone()})
}

/// The broker request that records one auditor tool result's verdict.
#[cfg(feature = "administrator")]
fn verdict_request(sid: &str, result: &Value) -> Value {
    json!({
        "action": "verdict",
        "session_id": sid,
        "verdict": result["output"]["verdict"].as_str().unwrap_or_default(),
        "findings": result["output"]["findings"].clone(),
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn closed_schema_rejects_unknown_and_wrong_types() {
        webagent_abilities::plugins_testing::tests::closed_schema_rejects_unknown_and_wrong_types::<
            crate::abilities::NativeHost,
        >();
    }
}
#[cfg(all(test, feature = "administrator"))]
mod verdict_tests {
    use super::{broker_timeout, dispute_request, task_view_request, verdict_request};
    use serde_json::json;

    #[test]
    fn task_view_names_only_the_callers_own_session() {
        assert_eq!(
            task_view_request("auditor-sid", &json!({"session_id": "other"})),
            json!({"action": "task_view", "session_id": "auditor-sid"})
        );
        assert_eq!(
            task_view_request("auditor-sid", &json!({"path": "docs/a.md"})),
            json!({"action": "task_view", "session_id": "auditor-sid", "path": "docs/a.md"})
        );
        assert_eq!(
            task_view_request("auditor-sid", &json!({"path": "docs/a.md", "offset": 90}))["offset"],
            90
        );
        assert_eq!(
            task_view_request("auditor-sid", &json!({"file": "src/a.rs", "from_line": 40})),
            json!({"action": "task_view", "session_id": "auditor-sid", "file": "src/a.rs", "from_line": 40})
        );
    }

    #[test]
    fn a_broker_timeout_refuses_with_a_clear_reason() {
        let refusal = broker_timeout("prebuild_audit_verdict");
        assert_eq!(refusal["status"], "failed");
        assert_eq!(refusal["error_kind"], "broker_timeout");
        let text = refusal["output"].as_str().unwrap();
        assert!(text.contains("did not answer prebuild_audit_verdict within 60 seconds"));
        assert!(text.contains("nothing was recorded"));
    }

    #[test]
    fn verdict_request_forwards_the_recorded_verdict_and_findings() {
        let result = json!({
            "status": "success",
            "output": {"verdict": "revise", "findings": [{"criterion": "t1"}]}
        });
        assert_eq!(
            verdict_request("sid-1", &result),
            json!({
                "action": "verdict",
                "session_id": "sid-1",
                "verdict": "revise",
                "findings": [{"criterion": "t1"}]
            })
        );
    }

    #[test]
    fn dispute_request_carries_the_callers_session_and_the_results_only() {
        let results = json!([{"number": 3, "result": "stands", "evidence": "traced"}]);
        let result = json!({
            "status": "success",
            "output": {"results": results, "session_id": "forged", "verdict": "pass"}
        });
        assert_eq!(
            dispute_request("sid-1", &result),
            json!({"action": "dispute_result", "session_id": "sid-1", "results": results})
        );
    }
}
#[cfg(test)]
mod catalog_tests {
    #[test]
    fn new_tools_and_guidance_are_loaded_without_native_registration() {
        webagent_abilities::plugins_testing::catalog_tests::new_tools_and_guidance_are_loaded_without_native_registration::<crate::abilities::NativeHost>();
    }
    #[test]
    fn helper_and_runtime_asset_updates_change_generation_while_legacy_bindings_remain_verifiable()
    {
        webagent_abilities::plugins_testing::catalog_tests::helper_and_runtime_asset_updates_change_generation_while_legacy_bindings_remain_verifiable::<crate::abilities::NativeHost>();
    }
    #[test]
    fn pending_packages_withdraw_bindings_and_cannot_declare_trusted_core_kind() {
        webagent_abilities::plugins_testing::catalog_tests::pending_packages_withdraw_bindings_and_cannot_declare_trusted_core_kind::<crate::abilities::NativeHost>();
    }
    #[test]
    fn runtime_asset_declarations_do_not_change_the_compile_cache_key() {
        webagent_abilities::plugins_testing::catalog_tests::runtime_asset_declarations_do_not_change_the_compile_cache_key::<crate::abilities::NativeHost>();
    }
    #[test]
    fn incompatible_protocol_and_core_schema_collision_are_rejected() {
        webagent_abilities::plugins_testing::catalog_tests::incompatible_protocol_and_core_schema_collision_are_rejected::<crate::abilities::NativeHost>();
    }
    #[test]
    fn plugin_tools_need_declared_tool_folders() {
        webagent_abilities::plugins_testing::catalog_tests::plugin_tools_need_declared_tool_folders::<
            crate::abilities::NativeHost,
        >();
    }
}
#[cfg(test)]
mod native_automation_contract_tests {
    #[test]
    fn native_registration_rejects_host_and_tool_escalation() {
        webagent_abilities::plugins_testing::native_automation_contract_tests::native_registration_rejects_host_and_tool_escalation::<crate::abilities::NativeHost>();
    }
    #[test]
    fn native_inputs_reject_filesystem_substitution() {
        webagent_abilities::plugins_testing::native_automation_contract_tests::native_inputs_reject_filesystem_substitution::<crate::abilities::NativeHost>();
    }
    #[test]
    fn native_artifact_and_assets_have_independent_version_bindings() {
        webagent_abilities::plugins_testing::native_automation_contract_tests::native_artifact_and_assets_have_independent_version_bindings::<crate::abilities::NativeHost>();
    }
}
