//! Thin composition of current Abilities catalog and existing trusted worker transport.
use crate::*;
pub(crate) use webagent_abilities::package::automation_service;
pub(crate) fn current_schemas() -> Vec<Value> {
    static EMPTY: std::sync::OnceLock<Arc<abilities::Catalog>> = std::sync::OnceLock::new();
    let catalog = match crate::live_assets::catalog(
        EMPTY.get_or_init(|| Arc::new(abilities::Catalog::empty())),
    ) {
        Ok(value) => value,
        Err(_) => {
            tracing::error!("Ability catalog unavailable");
            return Vec::new();
        }
    };
    catalog
        .all_schemas()
        .into_iter()
        .filter(|s| {
            catalog
                .plugin_binding(s["name"].as_str().unwrap_or(""))
                .is_some()
        })
        .collect()
}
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
        webagent_abilities::package::Invocation::Ready(trusted) => {
            let result = crate::tools::execute_trusted(
                "ability_plugin_invoke",
                args,
                sid,
                &app.tool_socket,
                Some(trusted),
                cancel.clone(),
            )
            .await?;
            if matches!(name, "prebuild_audit_verdict" | "postbuild_audit_verdict")
                && result["status"] == "success"
            {
                #[cfg(feature = "administrator")]
                return forward_verdict(app, sid, name, result, cancel).await;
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
    let request = verdict_request(sid, &result);
    let user = app.store.current_user_id();
    let fingerprint = json!(crate::digest(&json!(["v3_build_audit", user])));
    let session = webagent_administration::dashboard::DASHBOARD_SESSION;
    let identity = webagent_administration_host::trusted(user, session, &fingerprint, true);
    let response = crate::tools::execute_host_trusted(
        "v3_build_audit",
        &request,
        session,
        &app.build_socket,
        Some(identity),
        cancel,
    )
    .await;
    let response = match response {
        Ok(response) => response,
        Err(error) => {
            return Ok(json!({
                "status": "failed",
                "error_kind": "broker_unavailable",
                "output": format!(
                    "The build broker could not be reached to record this verdict: {error}. Call {name} again to record it."
                ),
            }));
        }
    };
    if response["status"] != "success" {
        let reason = match &response["output"] {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        };
        return Ok(json!({
            "status": "failed",
            "error_kind": "broker_refused",
            "output": format!("The build broker did not record this verdict: {reason}"),
        }));
    }
    Ok(result)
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
    use super::verdict_request;
    use serde_json::json;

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
