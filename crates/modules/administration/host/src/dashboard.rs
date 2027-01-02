//! The administrator build dashboard: a projection of the protected build broker and its
//! targeted controls. Administrator authentication and CSRF are enforced by the root's
//! router before these run.
use crate::{trusted, AdministrationHost};
use axum::http::StatusCode;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;
use webagent_administration::dashboard::{
    reply_complete, valid_job_id, AuditSwitchRequest, CancelRequest, QueueMoveRequest,
    ReconcileRequest, SchedulerRequest, StewardDismissRequest, TaskControlRequest,
    DASHBOARD_SESSION,
};
use webagent_administration::notices::{reviewed, valid_notice_id};
use webagent_host_core::{bad, digest, ApiError};

/// A read that only shows broker state. When the broker gives no answer (it restarts for an
/// install), such a read answers 503 "Build status is unavailable" and the page keeps its last
/// data (#403); a call that changes something keeps its error, because its outcome is unknown.
fn read_only(name: &str, arguments: &Value) -> bool {
    matches!(
        name,
        "v3_build_dashboard"
            | "v3_build_progress"
            | "v3_build_result"
            | "v3_supply_chain"
            | "v3_opt_in_tests"
            | "v3_build_audit_card"
    ) || (name == "v3_build_audit" && arguments["action"] == "pending")
        || (name == "v3_build_work"
            && arguments["action"] == "lesson_admin"
            && arguments["op"] == "list")
        || (name == "v3_production" && arguments["action"] == "list")
        || (name == "v3_build_scheduler"
            && matches!(
                arguments["action"].as_str(),
                Some("reservations" | "resources" | "resource_history" | "takeover_preview")
            ))
}

fn unavailable_read(name: &str, arguments: &Value, error: anyhow::Error) -> ApiError {
    // Context added with `.context()` is found by `downcast_ref`, not by walking `chain()`.
    let unreachable = error
        .downcast_ref::<webagent_host_core::BrokerUnreachable>()
        .is_some();
    if unreachable && read_only(name, arguments) {
        tracing::warn!(cause = %error, "Build status read got no answer from the broker");
        return ApiError(
            StatusCode::SERVICE_UNAVAILABLE,
            "Build status is unavailable".into(),
        );
    }
    ApiError::from(error)
}

async fn broker(
    host: &dyn AdministrationHost,
    name: &str,
    arguments: Value,
) -> Result<Value, ApiError> {
    let user = host.store().current_user_id();
    let fingerprint = json!(digest(&json!(["v3_build_dashboard", user])));
    // The router admits only administrators to the Builds page; the public Broker card
    // reads the same feed and returns only names, states and timings.
    let identity = trusted(user, DASHBOARD_SESSION, &fingerprint, true);
    let response = host
        .broker(
            name,
            &arguments,
            DASHBOARD_SESSION,
            Some(identity),
            CancellationToken::new(),
        )
        .await
        .map_err(|error| unavailable_read(name, &arguments, error))?;
    // Scheduler controls, queue moves and reconciles answer a refusal with the broker's own next step.
    if matches!(
        name,
        "v3_build_scheduler"
            | "v3_build_reconcile"
            | "v3_build_work"
            | "v3_build_queue_move"
            | "v3_build_task_restore"
            | "steward_dismiss"
            | "steward_action"
            | "v3_build_audit_now"
            | "v3_build_audit_switch"
            | "v3_build_audit_handover"
    ) && response["status"] != "success"
    {
        let message = response["output"]
            .as_str()
            .unwrap_or("Scheduler conflict; refresh ownership and job status");
        return Err(ApiError(StatusCode::CONFLICT, message.to_owned()));
    }
    if !reply_complete(name, &response) {
        return Err(ApiError(
            StatusCode::SERVICE_UNAVAILABLE,
            "Build status is unavailable".into(),
        ));
    }
    Ok(response["output"].clone())
}

fn job_not_found(value: &Value) -> Option<ApiError> {
    value["job"]
        .is_null()
        .then(|| ApiError(StatusCode::NOT_FOUND, "Build job not found".into()))
}

/// Jobs, tasks and source status, with the open blocker-board notes (null when the board is
/// unreachable, so the page still shows the builds).
pub async fn list(host: &dyn AdministrationHost) -> Result<Value, ApiError> {
    let mut value = broker(host, "v3_build_dashboard", json!({})).await?;
    let request = json!({"action":"list","user":host.actor(),"limit":50});
    let notes = crate::tools::board_call(&request)
        .await
        .ok()
        .filter(|reply| reply["status"] == "success")
        .map(|reply| reply["output"].clone());
    if let Some(object) = value.as_object_mut() {
        object.insert("board".into(), notes.unwrap_or(Value::Null));
    }
    Ok(value)
}

/// The broker's bounded projection of the newest supply-chain scan summary (administrator
/// only; parse it with `webagent_administration::supply_chain::parse`).
pub async fn supply_chain(host: &dyn AdministrationHost) -> Result<Value, ApiError> {
    broker(host, "v3_supply_chain", json!({})).await
}

/// The broker's bounded projection of the newest nightly opt-in test summary (administrator
/// only; parse it with `webagent_administration::opt_in_tests::parse`).
pub async fn opt_in_tests(host: &dyn AdministrationHost) -> Result<Value, ApiError> {
    broker(host, "v3_opt_in_tests", json!({})).await
}

/// The dashboard feed's `queue_hold` block for the alert watch: null when no uncertain release
/// holds the build queue.
pub async fn queue_hold(host: &dyn AdministrationHost) -> Result<Value, ApiError> {
    Ok(broker(host, "v3_build_dashboard", json!({})).await?["queue_hold"].take())
}

/// The dashboard feed's `broker_failures` block for the issue intake: null from a broker without it.
pub async fn broker_failures(host: &dyn AdministrationHost) -> Result<Value, ApiError> {
    Ok(broker(host, "v3_build_dashboard", json!({})).await?["broker_failures"].take())
}

/// Whether `id` can name an archived stale task (the broker's archive folder name).
fn valid_archive_id(id: &str) -> bool {
    (1..=100).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        && !id.starts_with('.')
}

/// Restore one archived stale task as a new open task of the administrator (Builds page Restore). The
/// broker answers a repeated press with the task the archive was already restored as.
pub async fn restore_archived(host: &dyn AdministrationHost, id: &str) -> Result<Value, ApiError> {
    if !valid_archive_id(id) {
        return Err(bad("Invalid archive identifier"));
    }
    broker(host, "v3_build_task_restore", json!({"archive_id": id})).await
}

/// Take open steward incidents off the Builds page's Steward lane; the jobs and tasks stay as they are.
pub async fn steward_dismiss(
    host: &dyn AdministrationHost,
    request: &StewardDismissRequest,
) -> Result<Value, ApiError> {
    let Some(arguments) = request.arguments() else {
        return Err(bad("Name 1 to 100 steward problems"));
    };
    broker(host, "steward_dismiss", arguments).await
}

/// Write on a steward incident what the app decided about it, which also ends a run queued for it.
pub async fn steward_record(
    host: &dyn AdministrationHost,
    incident_id: &Value,
    reason: &str,
) -> Result<Value, ApiError> {
    let arguments = json!({"incident_id": incident_id, "action": "record", "reason": reason});
    broker(host, "steward_action", arguments).await
}

/// Mark one retained-work notice reviewed.
pub async fn review_leftover(host: &dyn AdministrationHost, id: &str) -> Result<Value, ApiError> {
    if !valid_notice_id(id) {
        return Err(bad("Invalid build notice identifier"));
    }
    let value = broker(host, "v3_build_leftover_review", json!({"notice_id":id})).await?;
    if !reviewed(&value, id) {
        return Err(ApiError(
            StatusCode::CONFLICT,
            "Build notice changed; refresh before reviewing".into(),
        ));
    }
    Ok(value)
}

/// Most jobs of one task the Builds page shows, newest first.
const TASK_JOBS: usize = 10;
/// Task reads are served from memory for this long, so repeated Builds page polls cost at
/// most one broker feed read (and one task's progress reads) per interval.
const PUBLIC_CACHE: Duration = Duration::from_secs(10);
/// Cached entries kept before the cache is emptied.
const PUBLIC_CACHE_ENTRIES: usize = 256;
const FEED_KEY: &str = "";

static CACHE: LazyLock<Mutex<HashMap<String, (Instant, Value)>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn cached(key: &str) -> Option<Value> {
    let cache = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
    cache
        .get(key)
        .filter(|(at, _)| at.elapsed() < PUBLIC_CACHE)
        .map(|(_, value)| value.clone())
}

fn remember(key: &str, value: &Value) {
    let mut cache = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
    if cache.len() >= PUBLIC_CACHE_ENTRIES {
        cache.clear();
    }
    cache.insert(key.to_owned(), (Instant::now(), value.clone()));
}

fn valid_task_id(value: &str) -> bool {
    (8..=80).contains(&value.len())
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Whether a feed row is a job of `id`: a broker task, or the job itself when it belongs to no
/// task, as a merged build does.
fn belongs_to(job: &Value, id: &str) -> bool {
    job["task_id"]
        .as_str()
        .map_or_else(|| job["job_id"] == id, |task| task == id)
}

/// A job summary without its `[origin=...; session=...]` provenance, which names chats.
fn public_name(summary: &str) -> &str {
    summary.split(" [origin=").next().unwrap_or(summary).trim()
}

/// One broker task for the Builds page: its recent jobs (newest first) from the
/// dashboard feed, each with its stage snapshot, in the shape the chat's Broker card reads.
/// It needs an administrator sign-in and still carries only names, states and timings: no
/// session names, failure reasons, logs or paths. A merged build has no task: its job ID stands in
/// for one. `queued_behind` names the tasks ahead in the queue.
pub async fn task(host: &dyn AdministrationHost, task_id: &str) -> Result<Value, ApiError> {
    if !valid_task_id(task_id) {
        return Err(bad("Invalid broker task identifier"));
    }
    if let Some(value) = cached(task_id) {
        return Ok(value);
    }
    let feed = match cached(FEED_KEY) {
        Some(feed) => feed,
        None => {
            let feed = broker(host, "v3_build_dashboard", json!({})).await?;
            remember(FEED_KEY, &feed);
            feed
        }
    };
    let feed_jobs = feed["jobs"].as_array().map_or(&[][..], Vec::as_slice);
    let rows: Vec<&Value> = feed_jobs
        .iter()
        .filter(|job| belongs_to(job, task_id))
        .take(TASK_JOBS)
        .collect();
    let Some(newest) = rows.first() else {
        return Err(ApiError(
            StatusCode::NOT_FOUND,
            "No recent jobs for this broker task".into(),
        ));
    };
    let name_of = |id: &Value| {
        feed_jobs
            .iter()
            .find(|job| job["task_id"] == *id)
            .and_then(|job| job["summary"].as_str())
            .map(public_name)
    };
    let read_at = webagent_host_core::now();
    let mut jobs = Vec::new();
    for row in &rows {
        let job_id = row["job_id"].as_str().unwrap_or_default();
        // A job without a readable snapshot still lists with its status.
        let mut snapshot = broker(host, "v3_build_progress", json!({"job_id":job_id}))
            .await
            .unwrap_or(Value::Null);
        if let Some(ahead) = snapshot["queued_behind"].as_array_mut() {
            for other in ahead.iter_mut() {
                let name = name_of(&other["task_id"]);
                other["name"] = json!(name);
                if let Some(other) = other.as_object_mut() {
                    other.remove("session");
                }
            }
        }
        let kind = if row["operation"] == "check" {
            "check"
        } else {
            "build"
        };
        jobs.push(json!({"job_id":job_id,"kind":kind,"status":row["status"],
            "snapshot":snapshot,"snapshot_at":read_at}));
    }
    let name = public_name(newest["summary"].as_str().unwrap_or(task_id));
    let active = matches!(newest["status"].as_str(), Some("queued" | "running"));
    let stalled = active && jobs[0]["snapshot"]["idle_seconds"].as_u64().unwrap_or(0) > 900;
    let value = json!({"task":{"task_id":task_id,"name":name,"status":newest["status"],
        "warning":stalled.then_some("stalled"),"jobs":jobs},"now":read_at});
    remember(task_id, &value);
    Ok(value)
}

/// One job's result.
pub async fn result(host: &dyn AdministrationHost, job_id: &str) -> Result<Value, ApiError> {
    if !valid_job_id(job_id) {
        return Err(bad("Invalid build job identifier"));
    }
    let value = broker(host, "v3_build_result", json!({"job_id":job_id})).await?;
    job_not_found(&value).map_or(Ok(value), Err)
}

/// Cancel one job.
pub async fn cancel(
    host: &dyn AdministrationHost,
    job_id: &str,
    request: &CancelRequest,
) -> Result<Value, ApiError> {
    let arguments = request
        .arguments(job_id)
        .ok_or_else(|| bad("Invalid cancellation identifier"))?;
    let value = broker(host, "v3_build_cancel", arguments).await?;
    job_not_found(&value).map_or(Ok(value), Err)
}

/// Reconcile the uncertain release holding the queue (adopt or mark it not installed).
pub async fn reconcile(
    host: &dyn AdministrationHost,
    job_id: &str,
    request: &ReconcileRequest,
) -> Result<Value, ApiError> {
    let arguments = request
        .arguments(job_id)
        .ok_or_else(|| bad("Invalid reconcile request"))?;
    broker(host, "v3_build_reconcile", arguments).await
}

/// Give a parked release five more minutes before it expires (the Builds page's +5 min).
pub async fn extend_park(host: &dyn AdministrationHost, job_id: &str) -> Result<Value, ApiError> {
    if !valid_job_id(job_id) {
        return Err(bad("Invalid build job identifier"));
    }
    broker(host, "v3_build_extend_park", json!({"job_id":job_id})).await
}

/// Start a late audit of a finished release (the "Audit now" button), also while the auditors are off.
pub async fn audit_now(host: &dyn AdministrationHost, job_id: &str) -> Result<Value, ApiError> {
    if !valid_job_id(job_id) {
        return Err(bad("Invalid build job identifier"));
    }
    broker(host, "v3_build_audit_now", json!({"job_id":job_id})).await
}

/// One build's own audit switches and every audit of its release, for its card.
pub async fn audit_card(host: &dyn AdministrationHost, job_id: &str) -> Result<Value, ApiError> {
    if !valid_job_id(job_id) {
        return Err(bad("Invalid build job identifier"));
    }
    broker(host, "v3_build_audit_card", json!({"job_id":job_id})).await
}

/// Turn the audit before or after one build's release on or off, for that build only.
pub async fn audit_switch(
    host: &dyn AdministrationHost,
    job_id: &str,
    request: &AuditSwitchRequest,
) -> Result<Value, ApiError> {
    let arguments = request
        .arguments(job_id)
        .ok_or_else(|| bad("Invalid audit switch request"))?;
    broker(host, "v3_build_audit_switch", arguments).await
}

/// The brief of an audit after release for an agent outside the app.
pub async fn audit_handover(
    host: &dyn AdministrationHost,
    job_id: &str,
) -> Result<Value, ApiError> {
    if !valid_job_id(job_id) {
        return Err(bad("Invalid build job identifier"));
    }
    broker(host, "v3_build_audit_handover", json!({"job_id":job_id})).await
}

/// Move a waiting job in the build queue, or send a running release back to it (the Builds
/// page's queue buttons). The broker's refusal says why a job may not move.
pub async fn queue_move(
    host: &dyn AdministrationHost,
    job_id: &str,
    request: &QueueMoveRequest,
) -> Result<Value, ApiError> {
    let arguments = request
        .arguments(job_id)
        .ok_or_else(|| bad("Invalid queue request"))?;
    broker(host, "v3_build_queue_move", arguments).await
}

/// Suspend or abandon another owner's task; the broker requires the administrator's reason
/// and refuses while the task has a queued or running job.
pub async fn task_control(
    host: &dyn AdministrationHost,
    task_id: &str,
    request: &TaskControlRequest,
) -> Result<Value, ApiError> {
    let arguments = request
        .arguments(task_id)
        .ok_or_else(|| bad("Invalid task control request"))?;
    broker(host, "v3_build_work", arguments).await
}

/// One scheduler control.
pub async fn scheduler(
    host: &dyn AdministrationHost,
    request: &SchedulerRequest,
) -> Result<Value, ApiError> {
    let arguments = request
        .arguments()
        .ok_or_else(|| bad("Invalid scheduler request"))?;
    broker(host, "v3_build_scheduler", arguments).await
}

/// One build-audit broker call: pending launches, acknowledgements, verdicts and snapshots.
pub async fn audit(host: &dyn AdministrationHost, arguments: Value) -> Result<Value, ApiError> {
    broker(host, "v3_build_audit", arguments).await
}

/// One build-lessons broker call: the administrator lists, flag decisions and candidate state.
pub async fn lessons(host: &dyn AdministrationHost, arguments: Value) -> Result<Value, ApiError> {
    broker(host, "v3_build_work", arguments).await
}

/// A production-release broker call; the broker's refusal reaches the page as a conflict.
async fn production_call(
    host: &dyn AdministrationHost,
    name: &str,
    arguments: Value,
) -> Result<Value, ApiError> {
    let user = host.store().current_user_id();
    let fingerprint = json!(digest(&json!(["v3_production", user])));
    let identity = trusted(user, DASHBOARD_SESSION, &fingerprint, true);
    let response = host
        .broker(
            name,
            &arguments,
            DASHBOARD_SESSION,
            Some(identity),
            CancellationToken::new(),
        )
        .await
        .map_err(|error| unavailable_read(name, &arguments, error))?;
    if response["status"] != "success" {
        let message = response["output"]
            .as_str()
            .unwrap_or("Production release request refused");
        return Err(ApiError(StatusCode::CONFLICT, message.to_owned()));
    }
    Ok(response["output"].clone())
}

/// Recent production releases and the newest published version.
pub async fn production(host: &dyn AdministrationHost) -> Result<Value, ApiError> {
    production_call(host, "v3_production", json!({"action":"list"})).await
}

/// Approve or deny a waiting production release. Only this administrator route reaches the
/// broker's `v3_production_decide`; agents and the local operator can only request.
pub async fn production_decide(
    host: &dyn AdministrationHost,
    release_id: &str,
    decision: &str,
) -> Result<Value, ApiError> {
    if !valid_job_id(release_id) || !matches!(decision, "approve" | "deny") {
        return Err(bad("Invalid production release decision"));
    }
    production_call(
        host,
        "v3_production_decide",
        json!({"release_id":release_id,"decision":decision}),
    )
    .await
}

#[cfg(test)]
mod archive_id_tests {
    use super::valid_archive_id;

    #[test]
    fn archive_ids_are_folder_names_only() {
        assert!(valid_archive_id("viewport-aware-popovers-63870b478d1f"));
        for bad in ["", ".partial-x", "../x", "a/b", "a b", &"x".repeat(101)] {
            assert!(!valid_archive_id(bad), "{bad}");
        }
    }
}

#[cfg(test)]
mod unreachable_tests {
    use super::*;

    fn unreachable() -> anyhow::Error {
        anyhow::anyhow!("Tool failure: ResponseRead/DisconnectedResponse").context(
            webagent_host_core::BrokerUnreachable {
                stage: "ResponseRead".into(),
                code: "DisconnectedResponse".into(),
            },
        )
    }

    #[test]
    fn a_read_with_no_broker_answer_is_503_and_a_change_keeps_its_error() {
        // #403: the broker restarted for an install while the Builds page read was open.
        let read = unavailable_read("v3_build_dashboard", &json!({}), unreachable());
        assert_eq!(read.0, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(read.1, "Build status is unavailable");
        let list = unavailable_read("v3_production", &json!({"action":"list"}), unreachable());
        assert_eq!(list.0, StatusCode::SERVICE_UNAVAILABLE);
        let pending = unavailable_read(
            "v3_build_audit",
            &json!({"action":"pending"}),
            unreachable(),
        );
        assert_eq!(pending.0, StatusCode::SERVICE_UNAVAILABLE);
        for action in [
            "reservations",
            "resources",
            "resource_history",
            "takeover_preview",
        ] {
            let claims = unavailable_read(
                "v3_build_scheduler",
                &json!({"action":action}),
                unreachable(),
            );
            assert_eq!(claims.0, StatusCode::SERVICE_UNAVAILABLE, "{action}");
        }
        // A change's outcome is unknown: it keeps the error it had.
        for (name, args) in [
            ("v3_build_cancel", json!({})),
            ("v3_build_audit", json!({"action":"acknowledge"})),
            ("v3_build_scheduler", json!({"action":"takeover"})),
        ] {
            assert_eq!(
                unavailable_read(name, &args, unreachable()).0,
                StatusCode::INTERNAL_SERVER_ERROR
            );
        }
        // Another failure of a read (not a transport one) also keeps its error.
        let other = unavailable_read("v3_build_dashboard", &json!({}), anyhow::anyhow!("other"));
        assert_eq!(other.0, StatusCode::INTERNAL_SERVER_ERROR);
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{belongs_to, valid_task_id};

    #[test]
    fn a_merged_build_is_read_by_its_job_id() {
        let id = "187b8ce2-3a03-49ea-bdcb-1e562bfd5ecb";
        assert!(valid_task_id(id));
        assert!(belongs_to(&json!({"job_id": id, "task_id": null}), id));
        assert!(belongs_to(&json!({"job_id": id}), id));
        // A job of a task is found by that task only.
        let own = json!({"job_id": id, "task_id": "fix-cards"});
        assert!(!belongs_to(&own, id));
        assert!(belongs_to(&own, "fix-cards"));
    }
}
