//! Which tool results count toward a move up (docs/auto-plus.md, "What counts").

use crate::keys;
use serde_json::Value;

/// How one result counts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Counted {
    /// A counted failure, with its kind (`error_kind`, else `error_code`; empty when none).
    Failure(String),
    /// A counted success of the step.
    Success,
    /// The repeat guard held an identical repeat: it counts as a failure of its step when that
    /// step's earlier call failed (the step has a count).
    Held,
}

/// Tools whose results never count: chat bookkeeping, the move tools themselves, and build
/// calls, which count only when a job ends ([`classify_job`]), so reading a failed job's
/// status or log never adds a count.
const NEVER: &[&str] = &[
    "publish_main_message",
    "set_execution_mode",
    "load_skill",
    "list_skills",
    "task_list_write",
    "task_list_read",
    "manage_tool_context",
    "auto_plus_move_up",
    "auto_plus_move_down",
    "build_work",
    "v3_build_work",
];

/// Outer statuses of a failed call. Everything else (`denied`, `held`, `not_run`,
/// `running`, `waiting_approval`, `cancelled`, `uncertain`, `interrupted`, `reconciled`)
/// never counts, except arguments that were not JSON and a held identical repeat.
const FAILED: &[&str] = &["failed", "error", "rejected", "timeout"];

/// Arguments the engine could not read as a JSON object: refused before any policy, as the
/// model's own mistake.
pub const UNPARSEABLE: &str = "arguments_unparseable";

/// The model's own argument mistakes: counted even when the result says it had no effect.
const ARGUMENT_KINDS: &[&str] = &[
    "invalid_arguments",
    "missing_argument",
    "unsupported",
    "too_large",
    UNPARSEABLE,
];

/// Failures caused by a person, a policy, waiting or the environment, never by the model's
/// approach: a stronger model would not help, so they never count.
const EXCLUDED_KINDS: &[&str] = &[
    // A person or a guard.
    "user_denied",
    "repeat_declined",
    "approval_expired",
    "possible_duplicate",
    "repeat_reason_required",
    "auto_plus_stopped",
    // Policy.
    "plan_required",
    "not_authorized",
    "branch_protected",
    "then_release_refused",
    "guidance_withheld",
    "denied",
    "account_required",
    "credential_missing",
    "credential_invalid",
    "credential_rejected",
    "git_credential_guard",
    "secrets_detected",
    "browser_page_blocked",
    "browser_site_not_allowed",
    // Waiting, limits and quotas.
    "browser_queued",
    "browser_busy",
    "browser_capacity",
    "claim_queued",
    "quota_exhausted",
    "rate_limited",
    // The environment.
    "outcome_unknown",
    "interrupted",
    "not_started",
    "refused_before_dispatch",
    "unknown_job",
    "git_effect_uncertain",
    "test_login_unavailable",
    "test_sign_in_ended",
    "diagnostics_unavailable",
    "browser_timeout",
    "browser_uncertain",
    "browser_crashed",
    "browser_backend_failed",
    "browser_transport_failed",
    "browser_startup_failed",
    "browser_authentication_failed",
    "browser_page_unreachable",
    "preview_unavailable",
    "read_failed",
    "broker_timeout",
    "preview_tunnel_rejected",
    "stale_base",
    "io_error",
    "execution_disabled",
    "workspace_missing",
    "unavailable",
    // The broker (claim, ownership and maintenance refusals default to `broker_rejected`).
    "busy",
    "stale",
    "timeout",
    "orphaned",
    "broker_rejected",
];

/// Build failures the agent's own change causes: the broker's `failure_kind` for a test or a
/// compile (clippy included). Drift, authority, contract and dependency failures never count.
const JOB_KINDS: &[&str] = &["test", "compile"];

/// How the result of a call of `tool` with `args` counts: `None` when it never counts. `tool`
/// is the tool the call is judged as.
pub fn classify(tool: &str, args: &Value, result: &Value) -> Option<Counted> {
    if NEVER.contains(&tool) {
        return None;
    }
    let status = result["status"].as_str().unwrap_or_default();
    let kind = result["error_kind"]
        .as_str()
        .or_else(|| result["error_code"].as_str())
        .unwrap_or_default();
    if EXCLUDED_KINDS.contains(&kind) && kind != "possible_duplicate" {
        return None;
    }
    // A pipeline's status is its last command's: only a failure summary shows a failure, and
    // without one the result is neither a failure nor a success.
    if keys::piped(tool, args) {
        let output = result["output"].as_str().unwrap_or_default();
        return keys::failure_summary(output).then(|| Counted::Failure(kind.to_owned()));
    }
    if status == "held" && kind == "possible_duplicate" {
        return Some(Counted::Held);
    }
    if status == "success" {
        // An MCP package reports a tool-level error inside a call that itself succeeded.
        if tool == "mcp_call_tool" && result["output"]["isError"] == true {
            return Some(Counted::Failure(String::new()));
        }
        return Some(Counted::Success);
    }
    let failed = FAILED.contains(&status) || (status == "denied" && kind == UNPARSEABLE);
    if !failed || kind == "possible_duplicate" {
        return None;
    }
    if result["no_effect"] == true && !ARGUMENT_KINDS.contains(&kind) {
        return None;
    }
    Some(Counted::Failure(kind.to_owned()))
}

/// How a build job's end counts, from its output: a failed test or compile is a failure,
/// `completed` or `success` a success; every other ending (another failure kind, or none, as
/// from a broker that does not say; stale, cancelled, uncertain, interrupted, needs a
/// decision, superseded, still waiting) never counts.
pub fn classify_job(output: &Value) -> Option<Counted> {
    match output["status"].as_str().unwrap_or_default() {
        "failed" => {
            let kind = output["failure_kind"].as_str().unwrap_or_default();
            JOB_KINDS
                .contains(&kind)
                .then(|| Counted::Failure("job_failed".to_owned()))
        }
        "completed" | "success" => Some(Counted::Success),
        _ => None,
    }
}
