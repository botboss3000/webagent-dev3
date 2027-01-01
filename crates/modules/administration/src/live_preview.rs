//! The live preview's request as the page sends it (docs/live-preview.md).
use serde_json::{json, Value};

/// One change to what the caller sees.
#[derive(serde::Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    /// The caller's own switch.
    Switch { on: bool },
    /// Leave a task out, or show it (also one that needs back-end changes).
    LeaveOut { task: String, out: bool },
    /// Which task of a group is shown.
    Pick { group: String, task: String },
    /// Use a one-use pass: this browser sees one task until [`Request::Close`].
    Redeem { pass: String },
    /// This browser goes back to what its account sees.
    Close {},
}

impl Request {
    /// The broker call for the browser whose sign-in is known as `mark`.
    #[must_use]
    pub fn arguments(&self, mark: &str) -> Value {
        match self {
            Self::Switch { on } => json!({"action":"switch","on":on}),
            Self::LeaveOut { task, out } => json!({"action":"leave_out","task":task,"out":out}),
            Self::Pick { group, task } => json!({"action":"pick","group":group,"task":task}),
            Self::Redeem { pass } => json!({"action":"redeem","pass":pass,"session":mark}),
            Self::Close {} => json!({"action":"close","session":mark}),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_request_becomes_one_broker_call_and_never_names_a_browser() {
        for (sent, call) in [
            (
                json!({"action":"switch","on":true}),
                json!({"action":"switch","on":true}),
            ),
            (
                json!({"action":"leave_out","task":"k","out":true}),
                json!({"action":"leave_out","task":"k","out":true}),
            ),
            (
                json!({"action":"pick","group":"g","task":"k"}),
                json!({"action":"pick","group":"g","task":"k"}),
            ),
            (
                json!({"action":"redeem","pass":"p"}),
                json!({"action":"redeem","pass":"p","session":"mark"}),
            ),
            (
                json!({"action":"close"}),
                json!({"action":"close","session":"mark"}),
            ),
        ] {
            let request = serde_json::from_value::<Request>(sent).ok();
            assert_eq!(request.map(|one| one.arguments("mark")), Some(call));
        }
        for refused in [
            json!({"action":"close","session":"another"}),
            json!({"action":"open","task_id":"t","session":"another"}),
            json!({"action":"switch"}),
        ] {
            assert!(serde_json::from_value::<Request>(refused).is_err());
        }
    }
}
