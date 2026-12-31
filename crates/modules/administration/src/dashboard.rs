//! Administrator build dashboard requests and the broker replies they accept.
use serde::Deserialize;
use serde_json::{json, Value};

/// The fixed session the dashboard's broker requests run under.
pub const DASHBOARD_SESSION: &str = "00000000-0000-0000-0000-000000000000";

/// The latest time a range may name (the year 5138), so it stays an ordinary number for the broker.
const MAX_EPOCH: u64 = 99_999_999_999;

fn canonical_uuid(value: &str) -> bool {
    uuid::Uuid::parse_str(value).is_ok()
}

/// A build job ID in a dashboard path: a UUID.
#[must_use]
pub fn valid_job_id(value: &str) -> bool {
    canonical_uuid(value)
}

/// Cancel one build job, naming every job the caller saw it in.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CancelRequest {
    request_id: String,
    #[serde(default)]
    expected_job_ids: Vec<String>,
}

impl CancelRequest {
    /// Broker arguments to cancel `job_id`, or `None` when an identifier is invalid.
    #[must_use]
    pub fn arguments(&self, job_id: &str) -> Option<Value> {
        let valid = canonical_uuid(job_id)
            && (1..=8).contains(&self.expected_job_ids.len())
            && self.expected_job_ids.iter().all(|id| canonical_uuid(id))
            && !self.request_id.is_empty()
            && self.request_id.len() <= 80
            && self
                .request_id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-');
        valid.then(|| {
            json!({"job_id": job_id, "request_id": self.request_id,
                "expected_job_ids": self.expected_job_ids})
        })
    }
}

/// The Builds page's reconcile of an uncertain release holding the queue.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReconcileRequest {
    reconcile: String,
    reason: String,
    request_id: String,
}

impl ReconcileRequest {
    /// Broker arguments to reconcile `job_id`, or `None` when a field is invalid.
    #[must_use]
    pub fn arguments(&self, job_id: &str) -> Option<Value> {
        let reason = self.reason.trim();
        let valid = canonical_uuid(job_id)
            && matches!(self.reconcile.as_str(), "adopt" | "mark_not_installed")
            && (3..=500).contains(&reason.chars().count())
            && (8..=64).contains(&self.request_id.len())
            && self
                .request_id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-');
        valid.then(|| {
            json!({"job_id": job_id, "reconcile": self.reconcile, "reason": reason,
                "request_id": self.request_id})
        })
    }
}

/// A change of the build queue from the Builds page: move a waiting job, or send a running release
/// back to the queue. The broker decides whether the job may move.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QueueMoveRequest {
    action: String,
    place: String,
    target_job_id: Option<String>,
    reason: String,
}

impl QueueMoveRequest {
    /// Broker arguments to move `job_id`, or `None` when a field is invalid. `before` and `after`
    /// name another job; `front` and `back` name none.
    #[must_use]
    pub fn arguments(&self, job_id: &str) -> Option<Value> {
        let reason = self.reason.trim();
        let placed = match self.place.as_str() {
            "front" | "back" => self.target_job_id.is_none(),
            "before" | "after" => self
                .target_job_id
                .as_deref()
                .is_some_and(|target| canonical_uuid(target) && target != job_id),
            _ => false,
        };
        let valid = canonical_uuid(job_id)
            && matches!(self.action.as_str(), "queue_move" | "queue_bump")
            && placed
            && (3..=500).contains(&reason.chars().count());
        valid.then(|| {
            let mut args = json!({"action": self.action, "job_id": job_id, "place": self.place,
                "reason": reason});
            if let Some(target) = &self.target_job_id {
                args["target_job_id"] = json!(target);
            }
            args
        })
    }
}

/// An administrator's suspend (free the claims, keep the edits) or abandon of a task, or the
/// "release alone" answer for a stacked task's waiting release (`stack_alone`).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskControlRequest {
    action: String,
    task_key: String,
    reason: String,
    request_id: String,
}

impl TaskControlRequest {
    /// Broker work arguments for `task_id`, or `None` when a field is invalid.
    #[must_use]
    pub fn arguments(&self, task_id: &str) -> Option<Value> {
        let reason = self.reason.trim();
        let token = |value: &str, len: std::ops::RangeInclusive<usize>| {
            len.contains(&value.len())
                && value
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
        };
        let valid = matches!(self.action.as_str(), "suspend" | "abandon" | "stack_alone")
            && token(task_id, 1..=80)
            && self.task_key.len() == 64
            && self
                .task_key
                .bytes()
                .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
            && (3..=500).contains(&reason.chars().count())
            && token(&self.request_id, 8..=64);
        valid.then(|| {
            json!({"action": self.action, "task_id": task_id, "task_key": self.task_key,
                "reason": reason, "request_id": self.request_id})
        })
    }
}

/// One scheduler control: reservations, ownership, handoff, priority and the like.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SchedulerRequest {
    action: String,
    task_id: Option<String>,
    task_key: Option<String>,
    summary: Option<String>,
    job_id: Option<String>,
    request_id: Option<String>,
    expected_revision: Option<u64>,
    expected_epoch: Option<u64>,
    phase_id: Option<String>,
    priority: Option<i8>,
    offset: Option<u64>,
    limit: Option<u64>,
    paths: Option<Vec<String>>,
    target_task_id: Option<String>,
    reason: Option<String>,
    commit: Option<String>,
    acceptance: Option<Vec<Value>>,
    from: Option<u64>,
    to: Option<u64>,
}

impl SchedulerRequest {
    /// Broker arguments with absent fields left out, or `None` when the request is out of
    /// bounds.
    #[must_use]
    pub fn arguments(&self) -> Option<Value> {
        let known = matches!(
            self.action.as_str(),
            "reservations"
                | "create"
                | "reserve"
                | "heartbeat"
                | "continue"
                | "acceptance"
                | "complete"
                | "handoff"
                | "takeover_preview"
                | "takeover"
                | "recover"
                | "resources"
                | "pause"
                | "resume"
                | "priority"
                | "reconcile"
                | "resource_history"
        );
        // The saved host readings of a time range, in epoch seconds; no other action takes one.
        let ranged = match (self.from, self.to) {
            (Some(from), Some(to)) => {
                self.action == "resource_history" && 0 < from && from < to && to <= MAX_EPOCH
            }
            (None, None) => self.action != "resource_history",
            _ => false,
        };
        let bounded = self.paths.as_ref().is_none_or(|paths| {
            !paths.is_empty() && paths.len() <= 128 && paths.iter().all(|path| path.len() <= 240)
        }) && self
            .reason
            .as_ref()
            .is_none_or(|reason| !reason.is_empty() && reason.len() <= 500)
            && self
                .summary
                .as_ref()
                .is_none_or(|summary| summary.len() <= 200)
            && self
                .acceptance
                .as_ref()
                .is_none_or(|items| !items.is_empty() && items.len() <= 32)
            && self
                .priority
                .is_none_or(|priority| (-2..=2).contains(&priority))
            && self.offset.is_none_or(|offset| offset <= 1000)
            && self.limit.is_none_or(|limit| limit > 0 && limit <= 50);
        if !known || !bounded || !ranged {
            return None;
        }
        let mut args = json!({"action": self.action});
        for (key, value) in [
            ("task_id", json!(self.task_id)),
            ("task_key", json!(self.task_key)),
            ("summary", json!(self.summary)),
            ("job_id", json!(self.job_id)),
            ("request_id", json!(self.request_id)),
            ("expected_revision", json!(self.expected_revision)),
            ("expected_epoch", json!(self.expected_epoch)),
            ("phase_id", json!(self.phase_id)),
            ("offset", json!(self.offset)),
            ("limit", json!(self.limit)),
            ("priority", json!(self.priority)),
            ("paths", json!(self.paths)),
            ("target_task_id", json!(self.target_task_id)),
            ("reason", json!(self.reason)),
            ("commit", json!(self.commit)),
            ("acceptance", json!(self.acceptance)),
            ("from", json!(self.from)),
            ("to", json!(self.to)),
        ] {
            if !value.is_null() {
                args[key] = value;
            }
        }
        Some(args)
    }
}

/// The Builds page's Clear buttons: the open steward incidents to take off the Steward lane.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StewardDismissRequest {
    incident_ids: Vec<u64>,
}

impl StewardDismissRequest {
    /// Broker arguments, or `None` without 1 to 100 incident numbers.
    #[must_use]
    pub fn arguments(&self) -> Option<Value> {
        let bounded =
            (1..=100).contains(&self.incident_ids.len()) && !self.incident_ids.contains(&0);
        bounded.then(|| json!({"incident_ids": self.incident_ids}))
    }
}

/// Whether a successful broker reply to `name` has the shape the dashboard shows.
#[must_use]
pub fn reply_complete(name: &str, response: &Value) -> bool {
    response["status"] == "success"
        && (name != "v3_build_dashboard" || response["output"]["jobs"].is_array())
        && (!matches!(name, "v3_supply_chain" | "v3_opt_in_tests")
            || response["output"]["available"].is_boolean())
        && (!matches!(name, "v3_build_result" | "v3_build_cancel")
            || response["output"].get("job").is_some())
        && (name != "steward_dismiss" || response["output"]["cleared"].is_array())
}

/// One build's own audit switch (docs/build-audit/per-build.md).
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuditSwitchRequest {
    /// `pre`, before the release goes live, or `post`, after it.
    pub stage: String,
    pub on: bool,
}

impl AuditSwitchRequest {
    /// The broker call for the build `job_id`; `None` when the request is not valid.
    pub fn arguments(&self, job_id: &str) -> Option<Value> {
        (valid_job_id(job_id) && matches!(self.stage.as_str(), "pre" | "post"))
            .then(|| json!({"job_id": job_id, "stage": self.stage, "on": self.on}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #402: every Builds page control's body, as the page sends it, becomes exactly the broker call the
    /// contract file lists; tests/test_builds_page_contract.py sends those calls to the broker's real
    /// argument checks, so the page, the app and the broker cannot drift apart unnoticed.
    #[test]
    fn page_controls_build_the_contract_calls() {
        let contract: Value =
            serde_json::from_str(include_str!("builds_page_calls.json")).expect("contract JSON");
        let mut checked = 0;
        for call in contract["calls"].as_array().expect("calls") {
            let path = call["path"].as_str().unwrap_or_default();
            let body = call["body"].clone();
            let built = match call["kind"].as_str().expect("kind") {
                "task_control" => serde_json::from_value::<TaskControlRequest>(body)
                    .unwrap()
                    .arguments(path),
                "cancel" => serde_json::from_value::<CancelRequest>(body)
                    .unwrap()
                    .arguments(path),
                "reconcile" => serde_json::from_value::<ReconcileRequest>(body)
                    .unwrap()
                    .arguments(path),
                "queue" => serde_json::from_value::<QueueMoveRequest>(body)
                    .unwrap()
                    .arguments(path),
                "audit_switch" => serde_json::from_value::<AuditSwitchRequest>(body)
                    .unwrap()
                    .arguments(path),
                "scheduler" => serde_json::from_value::<SchedulerRequest>(body)
                    .unwrap()
                    .arguments(),
                "steward_dismiss" => serde_json::from_value::<StewardDismissRequest>(body)
                    .unwrap()
                    .arguments(),
                // Routes without a body: the host builds `{field: path}` itself (host dashboard.rs).
                _ => continue,
            };
            assert_eq!(
                built.as_ref(),
                Some(&call["arguments"]),
                "{}",
                call["control"]
            );
            checked += 1;
        }
        assert!(checked >= 25, "contract too small: {checked}");
    }

    fn cancel(value: Value) -> CancelRequest {
        serde_json::from_value(value).expect("cancel request")
    }

    #[test]
    fn cancellation_needs_canonical_identifiers() {
        let job = "11111111-1111-4111-8111-111111111111";
        let valid = cancel(json!({"request_id":"test-cancel","expected_job_ids":[job]}));
        assert_eq!(
            valid.arguments(job),
            Some(json!({"job_id":job,"request_id":"test-cancel","expected_job_ids":[job]}))
        );
        assert!(valid.arguments("invalid").is_none());
        assert!(cancel(json!({"request_id":"test-cancel"}))
            .arguments(job)
            .is_none());
        assert!(cancel(json!({"request_id":"a b","expected_job_ids":[job]}))
            .arguments(job)
            .is_none());
        let extra = json!({"request_id":"x","expected_job_ids":[job],"owner":"admin"});
        assert!(serde_json::from_value::<CancelRequest>(extra).is_err());
    }

    #[test]
    fn reconcile_requests_are_closed_and_bounded() {
        let job = "11111111-1111-4111-8111-111111111111";
        let request = |value: Value| -> ReconcileRequest {
            serde_json::from_value(value).expect("reconcile request")
        };
        let valid = request(
            json!({"reconcile":"adopt","reason":" serving now ","request_id":"reconcile-1"}),
        );
        assert_eq!(
            valid.arguments(job),
            Some(
                json!({"job_id":job,"reconcile":"adopt","reason":"serving now","request_id":"reconcile-1"})
            )
        );
        assert!(valid.arguments("invalid").is_none());
        let rollback = json!({"reconcile":"rollback","reason":"undo","request_id":"reconcile-1"});
        assert!(request(rollback).arguments(job).is_none());
        let short = json!({"reconcile":"adopt","reason":"ok","request_id":"reconcile-1"});
        assert!(request(short).arguments(job).is_none());
        let extra =
            json!({"reconcile":"adopt","reason":"serving","request_id":"reconcile-1","force":true});
        assert!(serde_json::from_value::<ReconcileRequest>(extra).is_err());
    }

    #[test]
    fn queue_moves_are_closed_and_name_a_target_only_beside_one() {
        let job = "11111111-1111-4111-8111-111111111111";
        let other = "22222222-2222-4222-8222-222222222222";
        let request = |value: Value| -> QueueMoveRequest {
            serde_json::from_value(value).expect("queue move request")
        };
        let front = request(json!({"action":"queue_move","place":"front","reason":" by hand "}));
        assert_eq!(
            front.arguments(job),
            Some(json!({"action":"queue_move","job_id":job,"place":"front","reason":"by hand"}))
        );
        assert!(front.arguments("invalid").is_none());
        let after =
            json!({"action":"queue_bump","place":"after","target_job_id":other,"reason":"by hand"});
        assert_eq!(
            request(after).arguments(job),
            Some(
                json!({"action":"queue_bump","job_id":job,"place":"after","target_job_id":other,
                "reason":"by hand"})
            )
        );
        for bad in [
            json!({"action":"cancel","place":"front","reason":"by hand"}),
            json!({"action":"queue_move","place":"middle","reason":"by hand"}),
            json!({"action":"queue_move","place":"before","reason":"by hand"}),
            json!({"action":"queue_move","place":"before","target_job_id":"x","reason":"by hand"}),
            json!({"action":"queue_move","place":"before","target_job_id":job,"reason":"by hand"}),
            json!({"action":"queue_move","place":"back","target_job_id":other,"reason":"by hand"}),
            json!({"action":"queue_move","place":"back","reason":" "}),
        ] {
            assert!(request(bad.clone()).arguments(job).is_none(), "{bad}");
        }
        let extra = json!({"action":"queue_move","place":"front","reason":"by hand","agent":false});
        assert!(serde_json::from_value::<QueueMoveRequest>(extra).is_err());
    }

    #[test]
    fn task_control_requests_are_closed_and_bounded() {
        const KEY: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let request = |value: Value| -> TaskControlRequest {
            serde_json::from_value(value).expect("task control request")
        };
        let valid = request(
            json!({"action":"suspend","task_key":KEY,"reason":" owner gone ","request_id":"control-1"}),
        );
        assert_eq!(
            valid.arguments("some-task"),
            Some(
                json!({"action":"suspend","task_id":"some-task","task_key":KEY,
                "reason":"owner gone","request_id":"control-1"})
            )
        );
        assert!(valid.arguments("bad task").is_none());
        let alone = request(
            json!({"action":"stack_alone","task_key":KEY,"reason":"release it alone","request_id":"control-2"}),
        );
        assert_eq!(
            alone.arguments("some-task").expect("stack_alone")["action"],
            "stack_alone"
        );
        let short_key = json!({"action":"suspend","task_key":"t-1","reason":"owner gone","request_id":"control-1"});
        assert!(request(short_key).arguments("some-task").is_none());
        let delete = json!({"action":"delete","task_key":KEY,"reason":"owner gone","request_id":"control-1"});
        assert!(request(delete).arguments("some-task").is_none());
        let short =
            json!({"action":"abandon","task_key":KEY,"reason":"no","request_id":"control-1"});
        assert!(request(short).arguments("some-task").is_none());
        let extra = json!({"action":"abandon","task_key":KEY,"reason":"owner gone",
            "request_id":"control-1","force":true});
        assert!(serde_json::from_value::<TaskControlRequest>(extra).is_err());
    }

    #[test]
    fn steward_dismissals_are_closed_and_bounded() {
        let arguments = |value: Value| {
            serde_json::from_value::<StewardDismissRequest>(value)
                .ok()
                .and_then(|request| request.arguments())
        };
        let valid = json!({"incident_ids":[2, 7]});
        assert_eq!(arguments(valid.clone()), Some(valid));
        for bad in [
            json!({}),
            json!({"incident_ids":[]}),
            json!({"incident_ids":[0]}),
            json!({"incident_ids":["2"]}),
            json!({"incident_ids":vec![1; 101]}),
            json!({"incident_ids":[2],"all":true}),
        ] {
            assert!(arguments(bad.clone()).is_none(), "{bad}");
        }
    }

    #[test]
    fn scheduler_requests_are_closed_and_bounded() {
        let request = |value: Value| -> SchedulerRequest {
            serde_json::from_value(value).expect("scheduler request")
        };
        assert_eq!(
            request(json!({"action":"reservations","offset":10})).arguments(),
            Some(json!({"action":"reservations","offset":10}))
        );
        assert_eq!(
            request(json!({"action":"resource_history","from":10,"to":20})).arguments(),
            Some(json!({"action":"resource_history","from":10,"to":20}))
        );
        for bad in [
            json!({"action":"delete"}),
            json!({"action":"priority","priority":3}),
            json!({"action":"reserve","paths":[]}),
            json!({"action":"reservations","limit":0}),
            json!({"action":"handoff","reason":""}),
            json!({"action":"resource_history"}),
            json!({"action":"resource_history","from":10}),
            json!({"action":"resource_history","from":20,"to":10}),
            json!({"action":"resource_history","from":0,"to":10}),
            json!({"action":"resource_history","from":10,"to":u64::MAX}),
            json!({"action":"reservations","from":10,"to":20}),
        ] {
            assert!(request(bad.clone()).arguments().is_none(), "{bad}");
        }
        let smuggled = json!({"action":"reservations","untrusted_owner":"admin"});
        assert!(serde_json::from_value::<SchedulerRequest>(smuggled).is_err());
    }

    #[test]
    fn replies_carry_the_fields_the_dashboard_reads() {
        let ok = |output: Value| json!({"status":"success","output":output});
        assert!(reply_complete(
            "v3_build_dashboard",
            &ok(json!({"jobs":[]}))
        ));
        assert!(!reply_complete("v3_build_dashboard", &ok(json!({}))));
        assert!(reply_complete("v3_build_result", &ok(json!({"job":null}))));
        assert!(!reply_complete("v3_build_cancel", &ok(json!({}))));
        assert!(!reply_complete(
            "v3_build_leftover_review",
            &json!({"status":"error"})
        ));
        assert!(valid_job_id("11111111-1111-4111-8111-111111111111") && !valid_job_id("x"));
    }
}
