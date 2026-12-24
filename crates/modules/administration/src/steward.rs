//! Broker steward events the app reports (docs/broker-steward.md): which kinds exist, the
//! detail each carries, and the request sent to the broker's `steward_event`. The writers
//! are fire and forget: nothing here may fail or delay a run, a turn or an approval.
use serde_json::{json, Value};

/// Every event kind the app reports to the broker steward.
pub const KINDS: [&str; 4] = [
    "approval_opened",
    "approval_decided",
    "turn_needs_input",
    "provider_error_stop",
];

/// The largest detail object sent, in bytes of JSON; a larger one is sent without detail.
pub const DETAIL_BYTES: usize = 4096;

/// How long a writer waits for the broker before giving up, in seconds.
pub const TIMEOUT_SECONDS: u64 = 3;

/// The `steward_event` request for `kind` with `detail`, or `None` for an unknown kind.
#[must_use]
pub fn request(kind: &str, detail: Value) -> Option<Value> {
    if !KINDS.contains(&kind) {
        return None;
    }
    let fits = detail.is_object() && detail.to_string().len() <= DETAIL_BYTES;
    Some(if fits {
        json!({"kind":kind,"detail":detail})
    } else {
        json!({"kind":kind})
    })
}

/// A text field cut to at most `max` characters.
fn short(value: &Value, max: usize) -> Value {
    value.as_str().map_or(Value::Null, |text| {
        json!(text.chars().take(max).collect::<String>())
    })
}

/// The detail of an approval card that just opened: its tool and approval id. Tool
/// arguments are never copied.
#[must_use]
pub fn approval_opened(pending: &Value) -> Value {
    json!({"tool":short(&pending["name"], 120),"approval_id":short(&pending["id"], 120)})
}

/// The detail of a decided approval card: its tool and id, the decision, who decided and
/// how long the card waited (from its `waiting_since`, when recorded).
#[must_use]
pub fn approval_decided(pending: &Value, decision: &str, decided_by: &str, now: u64) -> Value {
    let waited = pending["waiting_since"]
        .as_u64()
        .map(|since| now.saturating_sub(since));
    json!({"tool":short(&pending["name"], 120),"approval_id":short(&pending["id"], 120),
        "decision":short(&json!(decision), 40),"decided_by":short(&json!(decided_by), 120),
        "waited_seconds":waited})
}

/// The decision an approval request body carries (`decision` or `action`), if any.
#[must_use]
pub fn decision(body: &Value) -> &str {
    body["decision"]
        .as_str()
        .or_else(|| body["action"].as_str())
        .unwrap_or("unknown")
}

/// The detail of a turn that ended asking the user for input.
#[must_use]
pub fn turn_needs_input(run_id: &str) -> Value {
    json!({"run_id":short(&json!(run_id), 120)})
}

/// The detail of a run stopped by a provider error: the run and a short error line.
#[must_use]
pub fn provider_error_stop(run: &Value, error: &str) -> Value {
    json!({"run_id":short(&run["id"], 120),"error":short(&json!(error), 300)})
}

/// Every tool an unattended Steward run may have. Its chat asks for no approvals, and the broker
/// limits only that chat's own broker requests, so each of these reads, works on the chat itself
/// or goes through the broker. A tool that is not listed keeps runs from starting.
const RUN_TOOLS: [&str; 30] = [
    "action_ledger_read",
    "ask_user_form",
    "background_calls_cancel",
    "background_calls_read",
    "broker_events",
    "broker_incidents",
    "build_edit",
    "build_release",
    "build_status",
    "build_work",
    "context_assets",
    "file_edit",
    "file_list",
    "file_read",
    "file_search",
    "file_write",
    "list_delegatable_agents",
    "list_sessions",
    "list_skills",
    "load_skill",
    "publish_main_message",
    "read_attachment",
    "read_session",
    "recall_compacted",
    "search_sessions",
    "search_this_session",
    "set_execution_mode",
    "steward_action",
    "task_list_read",
    "task_list_write",
];

/// The tools of an Abilities page listing that the agent can use but an unattended run may not
/// have. A tool without a readable permission counts as usable.
#[must_use]
pub fn tools_beyond_a_run(abilities: &Value) -> Vec<String> {
    let mut beyond: Vec<String> = abilities
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|ability| ability["tools"].as_array())
        .flatten()
        .filter(|tool| tool["effective"]["permission"] != "off")
        .filter_map(|tool| tool["name"].as_str())
        .filter(|name| !RUN_TOOLS.contains(name))
        .map(str::to_owned)
        .collect();
    beyond.sort();
    beyond.dedup();
    beyond
}

/// What an incident says when no run started because of `beyond`, within the broker's 500 characters.
#[must_use]
pub fn refused_run(beyond: &[String]) -> String {
    let named = beyond
        .iter()
        .take(8)
        .map(String::as_str)
        .collect::<Vec<_>>();
    let more = beyond.len() - named.len();
    let rest = if more > 0 {
        format!(" and {more} more")
    } else {
        String::new()
    };
    let text = format!(
        "No Steward run started: turn these tools off for the assigned agent first, because an \
         unattended run could reach past its limits with them: {}{rest}",
        named.join(", ")
    );
    text.chars().take(500).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_known_kinds_make_a_request() {
        assert!(request("approval_opened", json!({})).is_some());
        assert!(request("build_finished", json!({})).is_none());
    }

    #[test]
    fn oversized_or_non_object_detail_is_dropped() {
        let big = json!({"text":"x".repeat(DETAIL_BYTES)});
        assert_eq!(
            request("turn_needs_input", big),
            Some(json!({"kind":"turn_needs_input"}))
        );
        assert_eq!(
            request("turn_needs_input", json!("text")),
            Some(json!({"kind":"turn_needs_input"}))
        );
        assert_eq!(
            request("turn_needs_input", json!({"run_id":"r"})),
            Some(json!({"kind":"turn_needs_input","detail":{"run_id":"r"}}))
        );
    }

    #[test]
    fn decided_approval_reports_who_and_how_long_without_arguments() {
        let pending = json!({"id":"a1","name":"build_work","waiting_since":100,
            "arguments":{"secret":"SECRET"}});
        let detail = approval_decided(&pending, "approve", "user-1", 160);
        assert_eq!(detail["waited_seconds"], 60);
        assert_eq!(detail["decided_by"], "user-1");
        assert_eq!(detail["tool"], "build_work");
        assert!(!detail.to_string().contains("SECRET"));
        assert!(!approval_opened(&pending).to_string().contains("SECRET"));
        let unknown = approval_decided(&json!({"id":"a2"}), "deny", "u", 5);
        assert!(unknown["waited_seconds"].is_null());
    }

    #[test]
    fn decision_reads_either_field() {
        assert_eq!(decision(&json!({"decision":"deny"})), "deny");
        assert_eq!(decision(&json!({"action":"approve"})), "approve");
        assert_eq!(decision(&json!({})), "unknown");
    }

    #[test]
    fn provider_error_line_is_bounded() {
        let detail = provider_error_stop(&json!({"id":"r1"}), &"e".repeat(1000));
        assert_eq!(detail["error"].as_str().map(str::len), Some(300));
        assert_eq!(detail["run_id"], "r1");
    }

    #[test]
    fn a_run_needs_an_agent_without_tools_that_reach_past_its_chat() {
        let tool = |name: &str, permission: &str| json!({"name": name, "effective": {"permission": permission}});
        let safe = json!([
            {"tools": [tool("file_edit", "require_approval"), tool("build_release", "allow")]},
            {"tools": [tool("shell", "off"), tool("start_session", "off")]},
            {"id": "no tools"},
        ]);
        assert!(tools_beyond_a_run(&safe).is_empty());
        let reaching = json!([
            {"tools": [tool("start_session", "allow"), tool("host_admin", "require_approval")]},
            {"tools": [{"name": "brand_new_tool"}, tool("start_session", "allow")]},
        ]);
        let beyond = tools_beyond_a_run(&reaching);
        assert_eq!(beyond, ["brand_new_tool", "host_admin", "start_session"]);
        assert!(refused_run(&beyond).ends_with("brand_new_tool, host_admin, start_session"));
        let many =
            vec!["a_tool_with_a_rather_long_name_of_sixty_characters_or_nearly".to_owned(); 40];
        assert!(refused_run(&many).chars().count() <= 500);
    }
}
