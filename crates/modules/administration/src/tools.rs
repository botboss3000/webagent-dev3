//! The Administrator native tools. Each has a compiled handler and a tool folder under
//! `abilities/Administrator/<ability>/tools/<tool>/`. The `v3_*` entries are
//! older build and source names kept only as permission ceilings for Codebase Admin tools.
//! Tools no ability owns a folder for live under `Administrator/native_tools/`.

/// Every Administrator native tool.
pub const TOOLS: [&str; 32] = [
    "git_tool",
    "resolve_conflict",
    "commit_and_push",
    "repository_access",
    "source_remote_read",
    "source_remote_commit",
    "source_site_create",
    "source_site_status",
    "source_preview_start",
    "source_preview_stop",
    "source_publish",
    "source_rollback",
    "terminal_open",
    "terminal_read",
    "terminal_send",
    "terminal_wait",
    "terminal_list",
    "terminal_close",
    "read_diagnostics",
    "agent_review",
    "test_login",
    "start_tunnel",
    "get_tunnel_url",
    "build_work",
    // Agent-facing faces of build_work: the engine runs their calls as build_work.
    "build_edit",
    "build_release",
    "build_status",
    "performance_work",
    "host_admin",
    "broker_events",
    "broker_incidents",
    "steward_action",
];

/// Broker steward tools: each call goes to the broker request of the same name, which
/// grants it only to an administrator caller.
pub const STEWARD_TOOLS: [&str; 3] = ["broker_events", "broker_incidents", "steward_action"];

/// Codebase Admin package tools whose live-checkout fallback this module also routes.
pub const CHECKOUT_TOOLS: [&str; 6] = [
    "file_list",
    "file_read",
    "file_search",
    "file_edit",
    "file_write",
    "checkout_edit",
];

/// Broker requests whose admission pins a renewal record, so the host can keep or revoke
/// the job's lease while it runs.
#[must_use]
pub fn renews(name: &str, action: Option<&str>) -> bool {
    name == "build_work" && matches!(action, Some("finish" | "decide" | "check"))
}

/// The authority a broker request is fingerprinted under: finishing or deciding work
/// needs deployment authority, not just build authority.
#[must_use]
pub fn authority_name<'a>(name: &'a str, action: Option<&str>) -> &'a str {
    match (name, action) {
        ("build_work", Some("finish" | "decide")) => "build_work_finish",
        _ => name,
    }
}

/// The authority one build_work request is admitted under: [`authority_name`], except a
/// check that asks the broker to release when it passes (`then_release`, build-service
/// README "Release when passed"), which is a deployment request made early: its own
/// authority passes only where a finish would run without asking for approval.
#[must_use]
pub fn authority_for<'a>(name: &'a str, args: &serde_json::Value) -> &'a str {
    if then_release(name, args) {
        "build_work_then_release"
    } else {
        authority_name(name, args["action"].as_str())
    }
}

/// Whether a build_work request is a check that releases on a pass.
#[must_use]
pub fn then_release(name: &str, args: &serde_json::Value) -> bool {
    name == "build_work" && args["action"] == "check" && args["then_release"] == true
}

/// The arguments each build_work edit or release action takes besides `action`,
/// `broker_id`, `task_id` and `request_id`; read actions are not listed and pass unchanged.
const ACTION_FIELDS: &[(&str, &[&str])] = &[
    (
        "begin",
        &[
            "label",
            "summary",
            "paths",
            "on",
            "alternative_of",
            "version",
            "issues",
        ],
    ),
    ("stack_alone", &[]),
    ("withdraw", &[]),
    ("build_settings", &["audit_tries", "reason"]),
    ("lesson_flag", &["lesson_id", "reason", "proof"]),
    ("lesson_answer", &["answers", "missing"]),
    ("review", &[]),
    ("reservations", &[]),
    ("reserve", &["paths", "expected_revision", "expected_epoch"]),
    (
        "rebase",
        &[
            "expected_revision",
            "expected_epoch",
            "keep_draft",
            "take_live",
            "revert",
        ],
    ),
    ("heartbeat", &["expected_revision", "expected_epoch"]),
    ("take_over", &["reason"]),
    ("recover", &["expected_revision", "expected_epoch"]),
    ("suspend", &["reason", "task_key"]),
    ("abandon", &["reason", "task_key"]),
    ("note", &["target_task_id", "reason"]),
    ("note_remove", &["note_id", "kind", "reason"]),
    ("ui_waivers", &["ui_waivers"]),
    (
        "check",
        &[
            "check",
            "expected_inputs_sha256",
            "test_filter",
            "feature_profile",
            "ui_tests",
            "python_tests",
            "timeout_seconds",
            "source",
            "parts",
            "then_release",
            "requests",
            "part",
            "decisions",
            "fmt_write",
        ],
    ),
    (
        "finish",
        &[
            "expected_inputs_sha256",
            "requests",
            "part",
            "decisions",
            "if_checked",
            "sync_decision",
            "expected_sync_digest",
        ],
    ),
    ("reopen", &["expected_revision", "expected_epoch"]),
    ("decide", &["sync_decision", "expected_sync_digest"]),
    ("wait", &["job_id"]),
    ("cancel", &["job_id"]),
    ("pause", &["job_id", "phase_id"]),
    ("resume", &["job_id", "phase_id"]),
    ("priority", &["job_id", "phase_id", "priority"]),
    ("accept_ui_failure", &["job_id", "paths", "reason"]),
    ("evidence", &["criterion", "evidence", "checks"]),
    ("dispute", &["findings"]),
    ("reconcile", &["job_id", "reconcile", "reason"]),
    ("rebuild_checkout", &["expected_sync_digest"]),
    (
        "retry_verified_failed_release",
        &[
            "job_id",
            "expected_revision",
            "expected_epoch",
            "rebuild_if_stale",
        ],
    ),
    (
        "retry_packaging_release",
        &["job_id", "expected_revision", "expected_epoch"],
    ),
    ("prepare_dependency_cache", &["refresh", "candidate_job"]),
    ("production_request", &["bump", "notes"]),
];

/// Drop the arguments a build_work edit or release action does not take, so a stray field
/// (summary on finish, reason on reopen) is ignored instead of refused. Returns the one-line
/// warning naming what was dropped, or None when nothing was.
#[must_use]
pub fn drop_unknown_fields(args: &mut serde_json::Value) -> Option<String> {
    let action = args["action"].as_str()?.to_owned();
    let (_, fields) = ACTION_FIELDS.iter().find(|(name, _)| *name == action)?;
    let object = args.as_object_mut()?;
    let common = ["action", "broker_id", "task_id", "request_id"];
    let dropped: Vec<String> = object
        .iter()
        .filter(|(key, value)| {
            !value.is_null()
                && !key.starts_with('_')
                && !common.contains(&key.as_str())
                && !fields.contains(&key.as_str())
        })
        .map(|(key, _)| key.clone())
        .collect();
    for key in &dropped {
        object.remove(key);
    }
    (!dropped.is_empty())
        .then(|| format!("Ignored {} (not taken by {action}).", dropped.join(", ")))
}

/// The most bytes a build status read returns to the model.
pub const STATUS_LIMIT: usize = 16 * 1024;

/// Bound a build status read to [`STATUS_LIMIT`] bytes, summary first: the reply's small
/// fields stay (summary, status and state ahead of the rest), and each field that does not
/// fit is named in `omitted_fields` with its size.
#[must_use]
pub fn bound_status(mut reply: serde_json::Value) -> serde_json::Value {
    use serde_json::{json, Map, Value};
    if reply.to_string().len() <= STATUS_LIMIT {
        return reply;
    }
    let output = reply["output"].take();
    let Value::Object(fields) = output else {
        let text = output
            .as_str()
            .map_or_else(|| output.to_string(), str::to_owned);
        let cut: String = text.chars().take(STATUS_LIMIT / 2).collect();
        reply["output"] = json!(cut);
        reply["truncated"] = json!(true);
        return reply;
    };
    let first = [
        "summary",
        "status",
        "state",
        "job_id",
        "broker_id",
        "task_id",
        "next",
        "next_step",
    ];
    let mut order: Vec<(String, Value)> = fields.into_iter().collect();
    order.sort_by_key(|(key, value)| (!first.contains(&key.as_str()), value.to_string().len()));
    let budget = STATUS_LIMIT - 2048;
    let (mut kept, mut omitted, mut used) = (Map::new(), Map::new(), 0);
    for (key, value) in order {
        let size = value.to_string().len() + key.len() + 4;
        if used + size <= budget {
            used += size;
            kept.insert(key, value);
        } else {
            omitted.insert(key, json!(size));
        }
    }
    kept.insert("omitted_fields".into(), Value::Object(omitted));
    kept.insert(
        "bounded".into(),
        json!("Summary view: read an omitted field with build_status status, job_id and detail (record pages the whole job), or name one task with task_id."),
    );
    reply["output"] = Value::Object(kept);
    reply
}

/// Whether `name` is an Administrator native tool.
#[must_use]
pub fn supported(name: &str) -> bool {
    TOOLS.contains(&name)
}

/// Whether the optional Administrator pack is installed: any of its tools has a folder
/// definition in the current catalog root.
#[must_use]
pub fn installed() -> bool {
    TOOLS
        .iter()
        .any(|name| webagent_abilities::tool_definitions::get(name).is_some())
}

/// Administrator tools served by their ability's plugin (`plugin.json`, `requests_v1`)
/// rather than this module, with that ability's `Group/ability_id` folder.
pub const PLUGINS: [(&str, &str); 3] = [
    ("read_diagnostics", "Administrator/diagnostics"),
    ("agent_review", "Administrator/diagnostics"),
    ("test_login", "Administrator/diagnostics"),
];

/// The ability folder whose plugin serves `name`, if a plugin does.
#[must_use]
pub fn plugin(name: &str) -> Option<&'static str> {
    PLUGINS
        .iter()
        .find(|(tool, _)| *tool == name)
        .map(|(_, ability)| *ability)
}

/// Whether this module executes `name`.
#[must_use]
pub fn owns(name: &str) -> bool {
    CHECKOUT_TOOLS.contains(&name) || (supported(name) && plugin(name).is_none())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_names_are_unique_and_disjoint_from_checkout_tools() {
        let unique: std::collections::BTreeSet<_> = TOOLS.iter().collect();
        assert_eq!(unique.len(), TOOLS.len(), "duplicate Administrator tool");
        assert!(
            CHECKOUT_TOOLS.iter().all(|name| !supported(name)),
            "checkout tools are package tools, not native schemas"
        );
        assert!(owns("checkout_edit") && owns("build_work") && !owns("web_search"));
    }

    #[test]
    fn finishing_work_needs_deployment_authority() {
        assert_eq!(
            authority_name("build_work", Some("finish")),
            "build_work_finish"
        );
        assert_eq!(
            authority_name("build_work", Some("decide")),
            "build_work_finish"
        );
        assert_eq!(authority_name("build_work", Some("check")), "build_work");
        // A check that releases on a pass is admitted under its own, finish-gated authority.
        let authority = |args: serde_json::Value| authority_for("build_work", &args);
        let early = serde_json::json!({"action":"check","then_release":true});
        assert_eq!(authority(early), "build_work_then_release");
        let plain = serde_json::json!({"action":"check"});
        assert_eq!(authority(plain), "build_work");
        let declined = serde_json::json!({"action":"check","then_release":false});
        assert_eq!(authority(declined), "build_work");
        let finish = serde_json::json!({"action":"finish"});
        assert_eq!(authority(finish), "build_work_finish");
        assert!(renews("build_work", Some("check")) && renews("build_work", Some("finish")));
        assert!(!renews("build_work", Some("status")) && !renews("file_read", None));
    }

    #[test]
    fn edit_and_release_actions_ignore_fields_they_do_not_take() {
        let mut finish = serde_json::json!({"action":"finish","summary":"x",
            "expected_inputs_sha256":"a","broker_id":"t","reason":null,"_repeat_of":"c"});
        let warning = drop_unknown_fields(&mut finish).unwrap();
        assert_eq!(warning, "Ignored summary (not taken by finish).");
        assert!(finish.get("summary").is_none() && finish["expected_inputs_sha256"] == "a");
        let mut flag = serde_json::json!({"action":"lesson_flag","lesson_id":"x","reason":"r","proof":"file:a:1","summary":"stray"});
        let warning = drop_unknown_fields(&mut flag).unwrap();
        assert_eq!(warning, "Ignored summary (not taken by lesson_flag).");
        assert!(flag.get("summary").is_none());
        assert_eq!(flag["lesson_id"], "x");
        assert_eq!(flag["reason"], "r");
        assert_eq!(flag["proof"], "file:a:1");
        let mut reopen = serde_json::json!({"action":"reopen","reason":"r","expected_epoch":1});
        assert!(drop_unknown_fields(&mut reopen).unwrap().contains("reason"));
        let mut status = serde_json::json!({"action":"status","anything":1});
        assert!(drop_unknown_fields(&mut status).is_none() && status["anything"] == 1);
        // A combined check's parts reach the broker (build-service README "Combined checks").
        let mut combined = serde_json::json!({"action":"check","check":"combined",
            "expected_inputs_sha256":"a","parts":["compile:default","test:storage"]});
        assert!(drop_unknown_fields(&mut combined).is_none());
        assert_eq!(combined["parts"][1], "test:storage");
        // Release when passed: the flag and the finish citations a check carries reach the broker.
        let mut release = serde_json::json!({"action":"check","check":"test",
            "expected_inputs_sha256":"a","then_release":true,"requests":["u2"],"part":"R1",
            "decisions":["User: keep the old name"]});
        assert!(drop_unknown_fields(&mut release).is_none());
        assert_eq!(release["then_release"], true);
        assert_eq!(release["part"], "R1");
        assert_eq!(release["decisions"][0], "User: keep the old name");
        // fmt_write (#180): a format check that writes into the draft keeps its flag.
        let mut fmt = serde_json::json!({"action":"check","check":"fmt",
            "expected_inputs_sha256":"a","fmt_write":true});
        assert!(drop_unknown_fields(&mut fmt).is_none());
        assert_eq!(fmt["fmt_write"], true);
        // A dispute keeps its findings and drops what it does not take.
        let mut dispute = serde_json::json!({"action":"dispute","broker_id":"t","reason":"r",
            "findings":[{"number":3,"reason":"line 40 guards it"}]});
        assert!(drop_unknown_fields(&mut dispute)
            .unwrap()
            .contains("reason"));
        assert_eq!(dispute["findings"][0]["number"], 3);
        assert!(dispute.get("reason").is_none());
    }

    #[test]
    fn a_large_status_read_is_bounded_summary_first() {
        let big = "x".repeat(270 * 1024);
        let reply = serde_json::json!({"status":"success",
            "output":{"summary":"failed in tests","log":big,"state":"failed"}});
        let bounded = bound_status(reply);
        assert!(bounded.to_string().len() <= STATUS_LIMIT);
        assert_eq!(bounded["output"]["summary"], "failed in tests");
        assert!(bounded["output"]["omitted_fields"]["log"].as_u64().unwrap() > 270 * 1024);
        let text = serde_json::json!({"status":"success","output":big});
        assert!(bound_status(text).to_string().len() <= STATUS_LIMIT);
        let small = serde_json::json!({"status":"success","output":{"a":1}});
        assert_eq!(bound_status(small.clone()), small);
    }

    #[test]
    fn steward_tools_are_owned_and_get_no_special_authority() {
        for name in STEWARD_TOOLS {
            assert!(supported(name) && owns(name) && plugin(name).is_none());
            // No deploy authority and no lease renewal: the broker checks the caller's role.
            assert_eq!(authority_name(name, Some("finish")), name);
            assert!(!renews(name, Some("finish")) && !renews(name, None));
        }
    }
}
