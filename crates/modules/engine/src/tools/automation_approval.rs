//! Critical tools a person approves when an automation is set up (docs/tool-policy.md, section
//! 8). The call that saves the automation names them in `critical_tools`; it always waits for the
//! person's approval, whatever the mode or the guard says. From then on the automation's own
//! runs may use them without asking, until it ends or changes. Pure rules.
use super::critical_guard::Mode;
use serde_json::{json, Value};
use webagent_abilities::tool_definitions::{self, ToolDefinition};

/// The argument that names the tools: `[{"tool","purpose","only":{argument: value}}]`.
pub const ARG: &str = "critical_tools";

/// The critical tools call `name(args)` asks to have approved for an automation, if any.
#[must_use]
pub fn asked<'a>(name: &str, args: &'a Value) -> Option<&'a Vec<Value>> {
    if !matches!(
        name,
        "schedule_task" | "event_subscribe" | "update_automation"
    ) {
        return None;
    }
    args[ARG].as_array().filter(|tools| !tools.is_empty())
}

/// Tools whose approval for an automation must fix these arguments in `only`: one generic tool
/// that reaches many remote actions would otherwise be approved for all of them at once.
const MUST_FIX: &[(&str, &[&str])] = &[("mcp_call_tool", &["connection_id", "tool"])];

/// Refuses a list the person could not judge: a tool that does not exist or needs no such
/// approval, or a limit on an argument the tool does not have.
pub fn check(name: &str, args: &Value) -> Result<(), String> {
    check_with(name, args, tool_definitions::get)
}

fn check_with<'d>(
    name: &str,
    args: &Value,
    find: impl Fn(&str) -> Option<&'d ToolDefinition>,
) -> Result<(), String> {
    for entry in asked(name, args).into_iter().flatten() {
        let tool = entry["tool"].as_str().unwrap_or("");
        let Some(definition) = find(tool) else {
            return Err(format!(
                "{name} critical_tools: there is no tool \"{tool}\""
            ));
        };
        if !definition.critical {
            return Err(format!(
                "{name} critical_tools: \"{tool}\" is not a critical tool, leave it out"
            ));
        }
        if let Some((_, keys)) = MUST_FIX.iter().find(|(fixed, _)| *fixed == tool) {
            let missing: Vec<&str> = keys
                .iter()
                .copied()
                .filter(|key| !entry["only"][*key].is_string())
                .collect();
            if !missing.is_empty() {
                return Err(format!(
                    "{name} critical_tools: \"{tool}\" must fix {} in only, for example \
                     \"only\":{{\"connection_id\":\"...\",\"tool\":\"...\"}}",
                    missing.join(" and ")
                ));
            }
        }
        let unknown = entry["only"].as_object().and_then(|only| {
            only.keys()
                .find(|key| definition.parameters["properties"].get(*key).is_none())
        });
        if let Some(key) = unknown {
            return Err(format!(
                "{name} critical_tools: \"{tool}\" has no argument \"{key}\" to limit in only"
            ));
        }
    }
    Ok(())
}

/// Marks `pending` as a request to approve an automation's critical tools, which only the
/// person may answer (`retry_guard::needs_specific_approval`); the card lists them.
pub fn hold(pending: &mut Value, name: &str, args: &Value) {
    if let Some(tools) = asked(name, args) {
        pending["automation_tools"] = json!(tools);
    }
}

/// The approval that covers call `name(args)` of `run`: the run is an automation's own, nobody
/// else's agent started it, and the person approved this tool with these values. A call that
/// itself asks for tools to be approved is never covered.
#[must_use]
pub fn covering<'a>(run: &'a Value, name: &str, args: &Value) -> Option<&'a Value> {
    let binding = &run["module_binding"];
    if binding["id"] != "automation" || !run["outside"].is_null() || asked(name, args).is_some() {
        return None;
    }
    binding["critical_tools"].as_array()?.iter().find(|entry| {
        entry["tool"] == name
            && match &entry["only"] {
                Value::Null => true,
                Value::Object(only) => only.iter().all(|(key, value)| args.get(key) == Some(value)),
                _ => false,
            }
    })
}

/// The guard record of a call an automation's approval covers: no model is asked.
#[must_use]
pub fn record(run: &Value, mode: Mode) -> Value {
    json!({"verdict":null,"confidence":null,"message":null,"model":null,"mode":mode.as_str(),
        "passed":true,"error":null,"at":crate::now(),
        "automation":run["module_binding"]["automation_id"],
        "line":"You approved this tool when the automation was set up"})
}

/// The approval as [`crate::runtime::policy::approve_by_saved`] records it.
#[must_use]
pub fn entry(run: &Value, approval: &Value) -> Value {
    json!({"id":format!("automation:{}",
        run["module_binding"]["automation_id"].as_str().unwrap_or("")),
    "reach":"automation",
    "match":if approval["only"].as_object().is_some_and(|only| !only.is_empty()) {
        "values"
    } else {
        "any"
    }})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(tools: Value) -> Value {
        json!({"module_binding":{"id":"automation","automation_id":"job","critical_tools":tools}})
    }

    #[test]
    fn an_approval_covers_only_its_tool_values_and_the_automations_own_run() {
        let send = |to: &str| json!({"to":to,"text":"hi"});
        let limited = run(json!([{"tool":"send","only":{"to":"a"}}]));
        assert!(covering(&limited, "send", &send("a")).is_some());
        assert!(covering(&limited, "send", &send("b")).is_none());
        assert!(covering(&limited, "send", &json!({"text":"hi"})).is_none());
        assert!(covering(&limited, "pay", &send("a")).is_none());
        let any = run(json!([{"tool":"send"}]));
        assert!(covering(&any, "send", &send("b")).is_some());
        // A malformed limit covers nothing.
        let broken = run(json!([{"tool":"send","only":"a"}]));
        assert!(covering(&broken, "send", &send("a")).is_none());
        for other in [
            json!({}),
            json!({"module_binding":{"id":"webhooks","critical_tools":[{"tool":"send"}]}}),
            json!({"outside":{"way":"mcp"},
                "module_binding":{"id":"automation","critical_tools":[{"tool":"send"}]}}),
        ] {
            assert!(covering(&other, "send", &send("a")).is_none(), "{other}");
        }
    }

    #[test]
    fn asking_for_approvals_always_waits_for_the_person() {
        let args = json!({"critical_tools":[{"tool":"send"}]});
        let any = run(json!([{"tool":"schedule_task"}]));
        for name in ["schedule_task", "event_subscribe", "update_automation"] {
            let mut pending = json!({"guard_hold":false});
            hold(&mut pending, name, &args);
            assert!(super::super::retry_guard::needs_specific_approval(&pending));
        }
        assert!(covering(&any, "schedule_task", &args).is_none());
        assert!(covering(&any, "schedule_task", &json!({"prompt":"p"})).is_some());
        // Naming none, or another tool with such an argument, asks for nothing.
        for (name, args) in [
            ("update_automation", json!({"critical_tools":[]})),
            ("schedule_task", json!({})),
            ("send", args),
        ] {
            let mut pending = json!({});
            hold(&mut pending, name, &args);
            assert_eq!(pending, json!({}));
        }
    }

    #[test]
    fn a_list_the_person_could_not_judge_is_refused() {
        let tool = |critical: bool| -> ToolDefinition {
            let mut tool: ToolDefinition = serde_json::from_value(json!({"name":"send",
                "description":"d","effect":"write",
                "record":if critical {"ledger_guarded"} else {"kept"},
                "parameters":{"type":"object","properties":{"to":{}}}}))
            .unwrap();
            tool.apply_record();
            tool
        };
        let (critical, plain) = (tool(true), tool(false));
        let verdict = |entry: Value| {
            check_with(
                "schedule_task",
                &json!({"critical_tools":[entry]}),
                |name| match name {
                    "send" => Some(&critical),
                    "read" => Some(&plain),
                    _ => None,
                },
            )
        };
        assert!(verdict(json!({"tool":"send","only":{"to":"a"}})).is_ok());
        assert!(verdict(json!({"tool":"send","only":{"cc":"a"}})).is_err());
        assert!(verdict(json!({"tool":"read"})).is_err());
        assert!(verdict(json!({"tool":"gone"})).is_err());
    }

    #[test]
    fn a_remote_tool_call_is_approved_only_for_one_connection_and_tool() {
        let mut call: ToolDefinition = serde_json::from_value(json!({"name":"mcp_call_tool",
            "description":"d","effect":"write","record":"ledger_guarded","parameters":{"type":"object",
            "properties":{"connection_id":{},"tool":{},"arguments":{}}}}))
        .unwrap();
        call.apply_record();
        let verdict = |entry: Value| {
            check_with("schedule_task", &json!({"critical_tools":[entry]}), |_| {
                Some(&call)
            })
        };
        assert!(verdict(json!({"tool":"mcp_call_tool",
            "only":{"connection_id":"shop","tool":"refund"}}))
        .is_ok());
        for only in [
            json!(null),
            json!({"connection_id":"shop"}),
            json!({"tool":"refund"}),
            json!({"connection_id":"shop","tool":null}),
        ] {
            let error = verdict(json!({"tool":"mcp_call_tool","only":only})).unwrap_err();
            assert!(error.contains("must fix"), "{error}");
        }
    }
}
