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
}
