//! The host owns authority and encrypted connections; the live package only transports MCP.
pub(crate) use webagent_extensions::mcp_bridge as bridge;
mod connections;
use crate::{json, App, CancellationToken, Result, Value};
pub(crate) use connections::{configured, inspect, put, read, remove, search};

// The schema side (tool list, ownership, schemas) lives in the native catalog crate.
pub(crate) use webagent_native_catalog::mcp::{all_schemas, owns, schemas, TOOLS};
pub(crate) async fn execute(
    app: &App,
    sid: &str,
    name: &str,
    args: &Value,
    cancel: CancellationToken,
) -> Result<Value> {
    if !bridge::available() {
        return Ok(json!({"status":"denied","output":"MCP plugin is unavailable"}));
    }
    let agent = crate::session_agent_id(app, sid).await?;
    // Shared runs keep the owner's storage while the sealed requester supplies authority.
    let access =
        crate::shared_chat::live_access(&app.store, crate::shared_chat::actor(app), sid, &agent)
            .await?;
    anyhow::ensure!(access.admitted(), "MCP access revoked");
    match name {
        "mcp_list_connections" => connections::model_connections(app, &agent).await,
        "mcp_list_tools" => connections::model_tools(app, &agent, args).await,
        "mcp_inspect_server" => {
            bridge::call(
                json!({"version":1,"operation":"inspect","endpoint":args["endpoint"]}),
                cancel,
            )
            .await
        }
        "mcp_search_servers" => {
            bridge::call(
                json!({"version":1,"operation":"search","query":args["query"]}),
                cancel,
            )
            .await
        }
        "mcp_add_connection" => connections::model_add(app, &agent, args, cancel).await,
        "mcp_call_tool" => connections::model_call(app, &agent, args, cancel).await,
        _ => anyhow::bail!("Unknown MCP operation"),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn remote_arguments_remain_open_for_provider_function_calling() {
        let schemas = super::all_schemas();
        let call = schemas
            .iter()
            .find(|v| v["name"] == "mcp_call_tool")
            .unwrap();
        assert_eq!(call["strict"], false);
        assert!(call["parameters"]["properties"]["arguments"]
            .get("additionalProperties")
            .is_none());
    }
    #[test]
    fn connection_management_and_remote_calls_are_independent_mutations() {
        assert!(!crate::tools::is_read("mcp_add_connection"));
        assert!(!crate::tools::is_read("mcp_call_tool"));
        assert!(!crate::tool_execution::background_capable("mcp_call_tool"));
    }
}
