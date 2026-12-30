//! Repeat guard: within one run, a write that repeats an earlier identical call (same tool,
//! same arguments) is held as a possible duplicate until the agent marks it as an intended
//! repeat; a high-risk repeat also needs the user's approval. Rejections and denials had no
//! effect and are never recorded. Decisions are kept as content-free run evidence.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// Reserved argument naming the earlier call an intended repeat repeats.
pub const REPEAT_ARG: &str = "_repeat_of";
/// Reserved argument giving the short reason a high-risk repeat needs approval.
pub const REPEAT_REASON_ARG: &str = "_repeat_reason";
/// Max characters kept from an agent-supplied repeat reason.
const MAX_REPEAT_REASON_CHARS: usize = 200;
/// Agent hint used when a tool's `repeat_guard` gives none.
pub const DEFAULT_HINT: &str = "check the current state with a read tool before repeating";
/// Approval warning used when a tool's `repeat_guard` gives none.
pub const DEFAULT_WARNING: &str =
    "The agent wants to repeat an action it already ran in this run. Approving may cause \
     the action to happen again.";
/// Most decisions kept per run; older ones are dropped first.
const MAX_DECISIONS: usize = 64;

/// The chat's own control tools. They keep the conversation working, so they are never
/// repeat-guarded and no `<tool>.tool.json` or admin setting can change that.
pub const EXEMPT: &[&str] = &[
    "publish_main_message",
    "set_execution_mode",
    "load_skill",
    "list_skills",
];

/// Read-only actions of write tools. They have no effect to duplicate and their answer can
/// change between calls (a build's status), so an identical repeat runs instead of being held.
const READ_ACTIONS: &[(&str, &[&str])] = &[
    (
        "build_work",
        &[
            "status",
            "review",
            "receipt",
            "preflight",
            "reservations",
            "takeover_preview",
            "wait",
            "notes",
            "lessons",
        ],
    ),
    ("host_admin", &["check", "status"]),
];

/// Write actions whose repeat duplicates only a harmless record (another occurrence note on
/// an issue), so a named repeat runs like a low-risk one without the user's approval.
const LOW_RISK_ACTIONS: &[(&str, &[&str])] = &[("issue_write", &["occurrence"])];

fn low_risk_action(name: &str, args: &Value) -> bool {
    let action = args["action"].as_str().unwrap_or("");
    LOW_RISK_ACTIONS
        .iter()
        .any(|(tool, actions)| *tool == name && actions.contains(&action))
}

fn read_action(name: &str, args: &Value) -> bool {
    let action = args["action"].as_str().unwrap_or("");
    // `maintenance` drains and resumes the broker; with mode `status` it only reads.
    if name == "build_work" && action == "maintenance" && args["mode"] == "status" {
        return true;
    }
    READ_ACTIONS
        .iter()
        .any(|(tool, actions)| *tool == name && actions.contains(&action))
}

/// Whether `args` of tool `name` may simply run again: nothing of it is guarded or recorded.
#[must_use]
pub fn repeatable(name: &str, args: &Value, retry: &Retry) -> bool {
    matches!(retry.risk, Risk::None | Risk::Exempt) || read_action(name, args)
}

/// How a repeat of a matching call is treated.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Risk {
    /// A conversation control (see [`EXEMPT`]); fixed by the runtime, never configurable.
    Exempt,
    /// Repeats run freely and are not tracked.
    None,
    /// A repeat runs once the agent names the earlier call with `_repeat_of`.
    Low,
    /// A named repeat also needs the user's approval, in every execution mode.
    #[default]
    High,
}

/// A tool's repeat policy and the texts shown to the agent and the user.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Retry {
    pub risk: Risk,
    /// What the agent should verify before repeating.
    pub hint: Option<String>,
    /// What the user is told when asked to approve a repeat.
    pub warning: Option<String>,
}

/// What the guard decided for one call.
#[derive(Debug, PartialEq)]
pub enum Admission {
    /// Dispatch normally.
    Run,
    /// Do not dispatch; this is the call's tool result.
    Held(Value),
    /// An intended high-risk repeat: wait for the user's approval.
    Approve,
}

/// The repeat guard turned off for the caller's level (Runtime): a held repeat runs anyway and
/// the hold's text becomes a warning for its result; other decisions stand.
#[must_use]
pub fn warn_only(admission: Admission, guard_on: bool) -> (Admission, Option<Value>) {
    match admission {
        Admission::Held(held) if !guard_on => (Admission::Run, Some(held)),
        other => (other, None),
    }
}

/// Adds the repeat warning to a call's result so the agent learns it repeated the call.
pub fn add_repeat_warning(result: &mut Value, warning: &Value) {
    if warning.is_null() {
        return;
    }
    let text = warning["output"]
        .as_str()
        .or_else(|| warning["error"].as_str())
        .or_else(|| warning.as_str())
        .unwrap_or("This call repeats an earlier identical call.");
    let note = format!("Repeat guard (warn only): this call repeated an earlier identical call and ran anyway. {text}");
    match result {
        Value::Object(map) => {
            map.insert("repeat_warning".into(), Value::String(note));
        }
        other => *other = json!({"result": other.take(), "repeat_warning": note}),
    }
}

/// Arguments without the runtime's reserved fields, canonicalized for identity.
#[must_use]
pub fn strip(args: &Value) -> Value {
    canonicalize(&without_reserved(args))
}

/// Arguments without the runtime's execution mode and repeat fields, values unchanged.
#[must_use]
pub fn without_reserved(args: &Value) -> Value {
    let mut clean = args.clone();
    if let Some(object) = clean.as_object_mut() {
        object.remove(REPEAT_ARG);
        object.remove(REPEAT_REASON_ARG);
        object.remove("_execution_mode");
    }
    clean
}

fn canonicalize(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut out = serde_json::Map::new();
            for (k, v) in map {
                if v.is_null() {
                    continue;
                }
                out.insert(k.clone(), canonicalize(v));
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(canonicalize).collect()),
        Value::Number(n) => canonical_number(n),
        _ => value.clone(),
    }
}

fn canonical_number(n: &serde_json::Number) -> Value {
    if let Some(i) = n.as_i64() {
        return Value::Number(serde_json::Number::from(i));
    }
    if let Some(u) = n.as_u64() {
        return Value::Number(serde_json::Number::from(u));
    }
    if let Some(f) = n.as_f64() {
        // Integer-valued floats match their integer form; negative zero keeps its own identity.
        if f.is_finite()
            && f.fract() == 0.0
            && !(f == 0.0 && f.is_sign_negative())
            && f >= (i64::MIN as f64)
            && f <= (i64::MAX as f64)
        {
            return json!(f as i64);
        }
    }
    Value::Number(n.clone())
}

fn repeat_reason(args: &Value) -> Option<String> {
    let text = args.get(REPEAT_REASON_ARG)?.as_str()?.trim();
    if text.is_empty() {
        return None;
    }
    let mut out: String = text.chars().take(MAX_REPEAT_REASON_CHARS).collect();
    if text.chars().count() > MAX_REPEAT_REASON_CHARS {
        out.push_str("...");
    }
    Some(out)
}

/// Identity of "the same call": tool name and canonicalized arguments without reserved fields.
#[must_use]
pub fn key(name: &str, args: &Value) -> String {
    crate::digest(&json!([name, strip(args)]))
}

/// Decide whether `call_id` may run. `batch_seen` holds keys of earlier calls in the same
/// model turn that were admitted but have no recorded result yet.
pub fn admit(
    run: &mut Value,
    name: &str,
    args: &Value,
    call_id: &str,
    retry: &Retry,
    batch_seen: Option<&std::collections::HashMap<String, String>>,
) -> Admission {
    if repeatable(name, args, retry) {
        return Admission::Run;
    }
    let lowered;
    let retry = if retry.risk == Risk::High && low_risk_action(name, args) {
        lowered = Retry {
            risk: Risk::Low,
            ..retry.clone()
        };
        &lowered
    } else {
        retry
    };
    let key = key(name, args);
    let (prior, state) = match run["retry_guard"]["actions"].get(&key) {
        Some(entry) => (
            entry["call_id"].as_str().unwrap_or("").to_owned(),
            entry["state"].as_str().unwrap_or("uncertain").to_owned(),
        ),
        None => match batch_seen.and_then(|seen| seen.get(&key)) {
            Some(prior) => (prior.clone(), "running".to_owned()),
            None => return Admission::Run,
        },
    };
    let hint = retry.hint.as_deref().unwrap_or(DEFAULT_HINT);
    if args[REPEAT_ARG].as_str() != Some(prior.as_str()) || state == "running" {
        let what = match state.as_str() {
            "completed" => format!("already completed in this run as call {prior}"),
            "running" => format!("is still running as call {prior}"),
            _ => format!(
                "ended in this run as call {prior} with an unknown outcome; it may already \
                 have taken effect"
            ),
        };
        let approval = if retry.risk == Risk::High {
            " The user will be asked to approve the repeat. A high-risk repeat must also include \
             a short \"_repeat_reason\" explaining why the repeat is intended."
        } else {
            ""
        };
        let repeat = if state == "running" {
            "Wait for its result instead of repeating it.".to_owned()
        } else {
            format!(
                "If a repeat is really intended, call again with the same arguments plus \
                 \"{REPEAT_ARG}\":\"{prior}\".{approval}"
            )
        };
        decide(run, name, call_id, &prior, retry.risk, "held");
        return Admission::Held(json!({"status":"held","error_kind":"possible_duplicate",
            "repeat_of":prior,"output":format!(
                "Possible duplicate, not run: this exact {name} call {what}. Repeating it may \
                 duplicate its effect. Verify first: {hint}. {repeat}")}));
    }
    // Only Low and High risk reach this point: None and Exempt ran above.
    if retry.risk == Risk::Low {
        decide(run, name, call_id, &prior, retry.risk, "repeat");
        return Admission::Run;
    }
    // A high-risk repeat needs a short reason from the agent, then the user's approval.
    let Some(_reason) = repeat_reason(args) else {
        decide(run, name, call_id, &prior, retry.risk, "held");
        return Admission::Held(
            json!({"status":"held","error_kind":"repeat_reason_required",
            "repeat_of":prior,"output":format!(
                "Possible duplicate, not run: this exact {name} call already completed in this run as call {prior}. \
                 Repeating it may duplicate its effect. Verify first: {hint}. \
                 If a repeat is really intended, call again with the same arguments plus \
                 \"{REPEAT_ARG}\":\"{prior}\" and a short \"{REPEAT_REASON_ARG}\" explaining why the repeat is intended. \
                 The user will be asked to approve the repeat.")}),
        );
    };
    if run["pending"]["decision"] == "approve" {
        decide(run, name, call_id, &prior, retry.risk, "approved");
        return Admission::Run;
    }
    decide(run, name, call_id, &prior, retry.risk, "approval_required");
    Admission::Approve
}

#[cfg(test)]
mod low_risk_action_tests {
    use super::{admit, key, Admission, Retry};
    use serde_json::json;

    #[test]
    fn a_named_repeat_of_an_issue_occurrence_runs_without_approval_but_a_comment_does_not() {
        let occurrence = json!({"action":"occurrence","entry":287,"note":"again"});
        let comment = json!({"action":"comment","entry":287,"body":"again"});
        let mut run = json!({"retry_guard":{"actions":{
            key("issue_write", &occurrence): {"call_id":"c1","state":"uncertain"},
            key("issue_write", &comment): {"call_id":"c2","state":"uncertain"}}}});
        let mut repeat = occurrence.clone();
        repeat["_repeat_of"] = json!("c1");
        let retry = Retry::default();
        assert_eq!(
            admit(&mut run, "issue_write", &repeat, "c3", &retry, None),
            Admission::Run
        );
        let mut again = comment.clone();
        again["_repeat_of"] = json!("c2");
        again["_repeat_reason"] = json!("read-back shows no comment");
        assert_eq!(
            admit(&mut run, "issue_write", &again, "c4", &retry, None),
            Admission::Approve
        );
        // Without _repeat_of the occurrence is still held as a possible duplicate.
        assert!(matches!(
            admit(&mut run, "issue_write", &occurrence, "c5", &retry, None),
            Admission::Held(_)
        ));
    }
}

/// Whether a pending call needs the user's own approval whatever the execution mode: a
/// repeat or additional-action confirmation, a critical call the critical tool guard held, or
/// critical tools to approve for an automation (`tools::automation_approval`).
#[must_use]
pub fn needs_specific_approval(pending: &Value) -> bool {
    pending["new_intent_confirmation"] == true
        || pending["guard_hold"] == true
        || pending["automation_tools"].is_array()
}

/// Mark `pending` as waiting for the user's approval of an intended repeat.
pub fn require_approval(pending: &mut Value, args: &Value, retry: &Retry) {
    // Reuses the Actions rule: never converted by Auto mode and checked again at dispatch.
    pending["new_intent_confirmation"] = json!(true);
    pending["repeat_of"] = args[REPEAT_ARG].clone();
    pending["repeat_warning"] = json!(retry.warning.as_deref().unwrap_or(DEFAULT_WARNING));
    if let Some(reason) = repeat_reason(args) {
        pending["repeat_reason"] = json!(reason);
    }
}

/// Count a repeat approval the user declined or let expire into the tool's durable repeat
/// counts; any other denial counts nothing.
pub fn count_declined(run: &mut Value) {
    let pending = &run["pending"];
    if pending["repeat_of"].is_null() {
        return;
    }
    let counter = if pending["expired"] == true {
        "repeat_expired"
    } else {
        "repeat_declined"
    };
    let tool = pending["name"].as_str().unwrap_or_default().to_owned();
    crate::runtime::policy::count_tool_use(run, &tool, counter);
}

/// The tool result for a repeat the user declined or let expire.
#[must_use]
pub fn declined(pending: &Value) -> Option<Value> {
    if pending["repeat_of"].is_null() && pending["expired"] != true {
        return None;
    }
    let expired = pending["expired"] == true;
    let output = if expired {
        "The approval request expired without a decision; treat it as declined. This action needs \
         the user's own approval, and Auto mode does not convert it. Do not retry it; continue \
         without it or ask the user."
    } else {
        "The user declined repeating this action. Do not retry it; continue without it or \
         ask the user."
    };
    Some(json!({"status":"denied",
        "error_kind":if expired {"approval_expired"} else {"repeat_declined"},
        "output":output}))
}

/// Record a dispatched call's outcome so a later identical call is recognised.
pub fn record(
    run: &mut Value,
    name: &str,
    args: &Value,
    call_id: &str,
    result: Option<&Value>,
    retry: &Retry,
) {
    if matches!(retry.risk, Risk::None | Risk::Exempt) {
        return;
    }
    let state = match result {
        // Nothing happened: a correction or retry is never a duplicate. A tool proves this
        // for a failed call with `no_effect` (a broker refusal before any change).
        Some(value)
            if value["no_effect"] == true
                || matches!(
                    value["status"].as_str(),
                    Some("rejected" | "denied" | "held")
                ) =>
        {
            return;
        }
        Some(value)
            if value["uncertain"] != true
                && !matches!(
                    value["status"].as_str(),
                    Some(
                        "error" | "failed" | "timeout" | "cancelled" | "uncertain" | "interrupted"
                    )
                ) =>
        {
            "completed"
        }
        _ => "uncertain",
    };
    if !run["retry_guard"].is_object() {
        run["retry_guard"] = json!({"actions":{},"decisions":[]});
    }
    let task = broker_task(name, args);
    // A completed reopen starts a new attempt: that task's earlier build_work calls are no longer repeats.
    if state == "completed" && args["action"] == "reopen" {
        if let (Some(task), Some(actions)) = (&task, run["retry_guard"]["actions"].as_object_mut())
        {
            actions.retain(|_, entry| entry["broker_task"].as_str() != Some(task.as_str()));
        }
        return;
    }
    run["retry_guard"]["actions"][key(name, args)] =
        json!({"call_id":call_id,"state":state,"tool":name,"broker_task":task});
}

/// The broker task a build_work call names, if any.
fn broker_task(name: &str, args: &Value) -> Option<String> {
    (name == "build_work")
        .then(|| {
            args["broker_id"]
                .as_str()
                .or_else(|| args["task_id"].as_str())
        })
        .flatten()
        .map(str::to_owned)
}

/// Record a call that is still running as background task `task_id`, so an identical call
/// is held with "wait for its result" until [`settle_running`] records its outcome.
pub fn mark_running(
    run: &mut Value,
    name: &str,
    args: &Value,
    call_id: &str,
    task_id: &str,
    retry: &Retry,
) {
    if matches!(retry.risk, Risk::None | Risk::Exempt) {
        return;
    }
    if !run["retry_guard"].is_object() {
        run["retry_guard"] = json!({"actions":{},"decisions":[]});
    }
    run["retry_guard"]["actions"][key(name, args)] =
        json!({"call_id":call_id,"state":"running","tool":name,"task_id":task_id});
}

/// The background task a running entry for this call waits on, if any.
#[must_use]
pub fn running_task(run: &Value, name: &str, args: &Value) -> Option<String> {
    let entry = &run["retry_guard"]["actions"][key(name, args)];
    (entry["state"] == "running")
        .then(|| entry["task_id"].as_str().map(str::to_owned))
        .flatten()
}

/// The agent-facing result for a write whose outcome is unknown.
#[must_use]
pub fn outcome_unknown(retry: &Retry) -> Value {
    let hint = retry.hint.as_deref().unwrap_or(DEFAULT_HINT);
    json!({"status":"error","error_kind":"outcome_unknown","uncertain":true,"output":format!(
        "The tool failed before confirming its result; it may or may not have taken effect. \
         Check before retrying: {hint}.")})
}

fn decide(run: &mut Value, tool: &str, call_id: &str, prior: &str, risk: Risk, decision: &str) {
    // The tool's durable repeat counts (`tool_use`, added as the run ends) get the same decision.
    let counter = match decision {
        "held" => Some("repeat_held"),
        "repeat" => Some("repeat_low"),
        "approval_required" => Some("repeat_asked"),
        "approved" => Some("repeat_approved"),
        _ => None,
    };
    if let Some(counter) = counter {
        crate::runtime::policy::count_tool_use(run, tool, counter);
    }
    if !run["retry_guard"].is_object() {
        run["retry_guard"] = json!({"actions":{},"decisions":[]});
    }
    if let Some(list) = run["retry_guard"]["decisions"].as_array_mut() {
        if list.len() >= MAX_DECISIONS {
            list.remove(0);
        }
        list.push(
            json!({"tool":tool,"call_id":call_id,"repeat_of":prior,"risk":risk,
            "decision":decision,"recorded_at":crate::now()}),
        );
    }
}

/// Content-free projection of the guard's decisions for run diagnostics.
#[must_use]
pub fn diagnostics(run: &Value) -> Value {
    let ids = |value: &Value| {
        value
            .as_str()
            .filter(|s| {
                s.len() <= 128
                    && s.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"_-:.".contains(&b))
            })
            .map_or(Value::Null, |s| json!(s))
    };
    let decisions: Vec<Value> = run["retry_guard"]["decisions"]
        .as_array()
        .map(|list| {
            list.iter()
                .filter(|d| {
                    matches!(
                        d["decision"].as_str(),
                        Some("held" | "repeat" | "approval_required" | "approved")
                    ) && matches!(d["risk"].as_str(), Some("low" | "high"))
                })
                .map(|d| {
                    json!({"tool":ids(&d["tool"]),"call_id":ids(&d["call_id"]),
                        "repeat_of":ids(&d["repeat_of"]),"risk":d["risk"],"decision":d["decision"],
                        "recorded_at":d["recorded_at"].as_u64()})
                })
                .collect()
        })
        .unwrap_or_default();
    json!(decisions)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn high() -> Retry {
        Retry::default()
    }

    #[test]
    fn detached_call_holds_repeats_until_its_result_is_recorded() {
        let mut run = json!({});
        let args = json!({"command":"cargo test"});
        mark_running(&mut run, "shell", &args, "c1", "bg_c1", &high());
        let Admission::Held(result) = admit(&mut run, "shell", &args, "c2", &high(), None) else {
            panic!("expected a held repeat while the detached call runs");
        };
        assert!(result["output"]
            .as_str()
            .unwrap()
            .contains("still running as call c1"));
        // Naming the running call does not release it either.
        let named = json!({"command":"cargo test","_repeat_of":"c1"});
        assert!(matches!(
            admit(&mut run, "shell", &named, "c3", &high(), None),
            Admission::Held(_)
        ));
        record(
            &mut run,
            "shell",
            &args,
            "c1",
            Some(&json!({"status":"success"})),
            &high(),
        );
        assert_eq!(
            run["retry_guard"]["actions"][key("shell", &args)]["state"],
            "completed"
        );
    }
    #[test]
    fn maintenance_status_repeats_freely_but_a_drain_does_not() {
        let mut run = json!({});
        let ok = json!({"status":"success"});
        let status = json!({"action":"maintenance","mode":"status"});
        for id in ["m1", "m2"] {
            assert_eq!(
                admit(&mut run, "build_work", &status, id, &high(), None),
                Admission::Run
            );
            record(&mut run, "build_work", &status, id, Some(&ok), &high());
        }
        let drain = json!({"action":"maintenance","mode":"drain"});
        record(&mut run, "build_work", &drain, "m3", Some(&ok), &high());
        assert!(matches!(
            admit(&mut run, "build_work", &drain, "m4", &high(), None),
            Admission::Held(_)
        ));
    }

    #[test]
    fn read_only_build_work_actions_repeat_freely() {
        let mut run = json!({});
        let status = json!({"action":"status","job_id":"j1"});
        for id in ["c1", "c2"] {
            assert_eq!(
                admit(&mut run, "build_work", &status, id, &high(), None),
                Admission::Run
            );
            let ok = json!({"status":"success"});
            record(&mut run, "build_work", &status, id, Some(&ok), &high());
        }
        let lessons = json!({"action":"lessons","paths":["src/lib.rs"]});
        for id in ["l1", "l2"] {
            assert_eq!(
                admit(&mut run, "build_work", &lessons, id, &high(), None),
                Admission::Run
            );
            let ok = json!({"status":"success"});
            record(&mut run, "build_work", &lessons, id, Some(&ok), &high());
        }
        let finish = json!({"action":"finish","task_id":"t"});
        assert_eq!(
            admit(&mut run, "build_work", &finish, "c3", &high(), None),
            Admission::Run
        );
        let ok = json!({"status":"success"});
        record(&mut run, "build_work", &finish, "c3", Some(&ok), &high());
        assert!(matches!(
            admit(&mut run, "build_work", &finish, "c4", &high(), None),
            Admission::Held(_)
        ));
    }

    #[test]
    fn a_completed_reopen_lets_the_same_finish_run_again() {
        let mut run = json!({});
        let ok = json!({"status":"success"});
        let finish = json!({"action":"finish","broker_id":"t","expected_inputs_sha256":"a"});
        let other = json!({"action":"finish","broker_id":"u"});
        record(
            &mut run,
            "build_work",
            &finish,
            "c1",
            Some(&json!({"status":"failed"})),
            &high(),
        );
        record(&mut run, "build_work", &other, "c2", Some(&ok), &high());
        assert!(matches!(
            admit(&mut run, "build_work", &finish, "c3", &high(), None),
            Admission::Held(_)
        ));
        let reopen = json!({"action":"reopen","broker_id":"t","request_id":"r1"});
        record(&mut run, "build_work", &reopen, "c4", Some(&ok), &high());
        assert_eq!(
            admit(&mut run, "build_work", &finish, "c5", &high(), None),
            Admission::Run
        );
        // Another task's finish stays guarded.
        assert!(matches!(
            admit(&mut run, "build_work", &other, "c6", &high(), None),
            Admission::Held(_)
        ));
    }

    #[test]
    fn first_call_runs_and_identical_completed_call_is_held() {
        let mut run = json!({});
        let args = json!({"branch":"main"});
        assert_eq!(
            admit(&mut run, "push", &args, "c1", &high(), None),
            Admission::Run
        );
        record(
            &mut run,
            "push",
            &args,
            "c1",
            Some(&json!({"status":"success"})),
            &high(),
        );
        let Admission::Held(result) = admit(&mut run, "push", &args, "c2", &high(), None) else {
            panic!("expected a held duplicate");
        };
        assert_eq!(result["status"], "held");
        assert_eq!(result["repeat_of"], "c1");
        let text = result["output"].as_str().unwrap();
        assert!(text.contains("already completed") && text.contains("_repeat_of"));
        assert!(text.contains("approve"));
        // Different arguments are a different action.
        assert_eq!(
            admit(
                &mut run,
                "push",
                &json!({"branch":"dev"}),
                "c3",
                &high(),
                None
            ),
            Admission::Run
        );
    }

    #[test]
    fn intended_repeat_needs_approval_for_high_and_runs_for_low() {
        let mut run = json!({});
        let args = json!({"to":"a"});
        record(
            &mut run,
            "send",
            &args,
            "c1",
            Some(&json!({"status":"success"})),
            &high(),
        );
        let unconfirmed = json!({"to":"a","_repeat_of":"c1"});
        let Admission::Held(result) = admit(&mut run, "send", &unconfirmed, "c2", &high(), None)
        else {
            panic!("a high-risk repeat without a reason must be held");
        };
        assert_eq!(result["error_kind"], "repeat_reason_required");
        assert!(result["output"]
            .as_str()
            .unwrap()
            .contains(REPEAT_REASON_ARG));
        let repeat =
            json!({"to":"a","_repeat_of":"c1","_repeat_reason":"the first attempt was rejected"});
        assert_eq!(
            admit(&mut run, "send", &repeat, "c2", &high(), None),
            Admission::Approve
        );
        let mut pending = json!({});
        require_approval(&mut pending, &repeat, &high());
        assert_eq!(pending["new_intent_confirmation"], true);
        assert_eq!(pending["repeat_of"], "c1");
        assert_eq!(pending["repeat_reason"], "the first attempt was rejected");
        run["pending"]["decision"] = json!("approve");
        assert_eq!(
            admit(&mut run, "send", &repeat, "c2", &high(), None),
            Admission::Run
        );
        let low = Retry {
            risk: Risk::Low,
            ..Retry::default()
        };
        let mut run = json!({});
        record(
            &mut run,
            "send",
            &args,
            "c1",
            Some(&json!({"status":"success"})),
            &low,
        );
        assert_eq!(
            admit(&mut run, "send", &repeat, "c2", &low, None),
            Admission::Run
        );
        // A wrong call ID is not an intended repeat of this action.
        let wrong = json!({"to":"a","_repeat_of":"other"});
        assert!(matches!(
            admit(&mut run, "send", &wrong, "c3", &low, None),
            Admission::Held(_)
        ));
    }

    #[test]
    fn rejections_and_none_risk_are_never_recorded() {
        let mut run = json!({});
        let args = json!({"path":"/"});
        record(
            &mut run,
            "t",
            &args,
            "c1",
            Some(&json!({"status":"rejected"})),
            &high(),
        );
        record(
            &mut run,
            "t",
            &args,
            "c2",
            Some(&json!({"status":"denied"})),
            &high(),
        );
        assert_eq!(
            admit(&mut run, "t", &args, "c3", &high(), None),
            Admission::Run
        );
        let exempt = Retry {
            risk: Risk::Exempt,
            ..Retry::default()
        };
        let done = json!({"status":"ok"});
        record(
            &mut run,
            "publish_main_message",
            &args,
            "c1",
            Some(&done),
            &exempt,
        );
        assert_eq!(
            admit(&mut run, "publish_main_message", &args, "c2", &exempt, None),
            Admission::Run
        );
        let none = Retry {
            risk: Risk::None,
            ..Retry::default()
        };
        record(
            &mut run,
            "r",
            &args,
            "c1",
            Some(&json!({"status":"success"})),
            &none,
        );
        assert_eq!(
            admit(&mut run, "r", &args, "c2", &none, None),
            Admission::Run
        );
    }

    #[test]
    fn no_effect_refusal_is_never_recorded() {
        let mut run = json!({});
        let args = json!({"action":"finish"});
        let refused = json!({"status":"failed","error_kind":"orphaned","no_effect":true});
        record(&mut run, "build_work", &args, "c1", Some(&refused), &high());
        assert_eq!(
            admit(&mut run, "build_work", &args, "c2", &high(), None),
            Admission::Run
        );
        // Without the proof a failure stays uncertain and its repeat is held.
        let failed = json!({"status":"failed","error_kind":"orphaned"});
        record(&mut run, "build_work", &args, "c2", Some(&failed), &high());
        assert!(matches!(
            admit(&mut run, "build_work", &args, "c3", &high(), None),
            Admission::Held(_)
        ));
    }

    #[test]
    fn unknown_outcome_and_batch_duplicates_are_held() {
        let mut run = json!({});
        let args = json!({"x":1});
        record(&mut run, "w", &args, "c1", None, &high());
        let Admission::Held(result) = admit(&mut run, "w", &args, "c2", &high(), None) else {
            panic!("expected a held duplicate");
        };
        assert!(result["output"]
            .as_str()
            .unwrap()
            .contains("unknown outcome"));
        let mut seen = std::collections::HashMap::new();
        seen.insert(key("b", &args), "first".to_owned());
        let mut run = json!({});
        let repeat = json!({"x":1,"_repeat_of":"first"});
        // An in-flight call cannot be repeated, even when named.
        assert!(matches!(
            admit(&mut run, "b", &repeat, "second", &high(), Some(&seen)),
            Admission::Held(_)
        ));
        assert_eq!(diagnostics(&run)[0]["decision"], "held");
    }

    #[test]
    fn read_only_host_admin_check_status_repeat_freely() {
        let mut run = json!({});
        for action in ["check", "status"] {
            let args = json!({"action": action, "request_id":"r1"});
            for id in ["c1", "c2"] {
                assert_eq!(
                    admit(&mut run, "host_admin", &args, id, &high(), None),
                    Admission::Run
                );
                let ok = json!({"status":"success"});
                record(&mut run, "host_admin", &args, id, Some(&ok), &high());
            }
        }
        let apply = json!({"action":"request","host_action":"noop"});
        assert_eq!(
            admit(&mut run, "host_admin", &apply, "c3", &high(), None),
            Admission::Run
        );
        let ok = json!({"status":"success"});
        record(&mut run, "host_admin", &apply, "c3", Some(&ok), &high());
        assert!(matches!(
            admit(&mut run, "host_admin", &apply, "c4", &high(), None),
            Admission::Held(_)
        ));
    }

    #[test]
    fn equivalent_arguments_share_one_identity() {
        let mut run = json!({});
        let ok = json!({"status":"success"});
        record(&mut run, "w", &json!({"limit":3}), "c1", Some(&ok), &high());
        assert!(matches!(
            admit(&mut run, "w", &json!({"limit":3.0}), "c2", &high(), None),
            Admission::Held(_)
        ));
        let mut run = json!({});
        record(
            &mut run,
            "w2",
            &json!({"path":"x","mode":null}),
            "c1",
            Some(&ok),
            &high(),
        );
        assert!(matches!(
            admit(&mut run, "w2", &json!({"path":"x"}), "c2", &high(), None),
            Admission::Held(_)
        ));
        // A null inside an array is a value, not an omitted member.
        let mut run = json!({});
        record(
            &mut run,
            "w3",
            &json!({"tags":["a",null]}),
            "c1",
            Some(&ok),
            &high(),
        );
        assert_eq!(
            admit(&mut run, "w3", &json!({"tags":["a"]}), "c2", &high(), None),
            Admission::Run
        );
        // Negative zero stays distinct from zero.
        let mut run = json!({});
        record(
            &mut run,
            "w4",
            &json!({"ratio":0.0}),
            "c1",
            Some(&ok),
            &high(),
        );
        assert_eq!(
            admit(&mut run, "w4", &json!({"ratio":-0.0}), "c2", &high(), None),
            Admission::Run
        );
    }

    #[test]
    fn a_turned_off_repeat_guard_runs_the_repeat_and_warns() {
        let held = Admission::Held(json!({"output":"Held: same call"}));
        let (admission, warning) = warn_only(held, false);
        assert_eq!(admission, Admission::Run);
        let mut result = json!({"status":"success"});
        add_repeat_warning(&mut result, warning.as_ref().unwrap());
        assert!(result["repeat_warning"]
            .as_str()
            .unwrap()
            .contains("Held: same call"));
        let mut text = json!("plain");
        add_repeat_warning(&mut text, &json!("x"));
        assert_eq!(text["result"], "plain");
        let held = Admission::Held(json!({"output":"Held"}));
        assert!(matches!(warn_only(held, true), (Admission::Held(_), None)));
        assert!(matches!(
            warn_only(Admission::Approve, false),
            (Admission::Approve, None)
        ));
    }

    #[test]
    fn repeat_decisions_add_to_the_tools_durable_counts() {
        let args = json!({"path":"a.txt"});
        let mut run = json!({"retry_guard":{"actions":{
            key("file_write", &args): {"call_id":"c1","state":"completed"}}}});
        let counts = |run: &Value| run["_tool_use"]["file_write"].clone();
        // A repeat without `_repeat_of` is held.
        assert!(matches!(
            admit(&mut run, "file_write", &args, "c2", &high(), None),
            Admission::Held(_)
        ));
        // A named, reasoned high-risk repeat asks for approval; approved, it runs.
        let mut named = args.clone();
        named["_repeat_of"] = json!("c1");
        named["_repeat_reason"] = json!("the read-back shows no file");
        assert_eq!(
            admit(&mut run, "file_write", &named, "c3", &high(), None),
            Admission::Approve
        );
        run["pending"] = json!({"decision":"approve"});
        assert_eq!(
            admit(&mut run, "file_write", &named, "c3", &high(), None),
            Admission::Run
        );
        assert_eq!(
            counts(&run),
            json!({"repeat_held":1,"repeat_asked":1,"repeat_approved":1})
        );
        // A declined repeat and an expired one count apart; another denial counts nothing.
        run["pending"] = json!({"name":"file_write","repeat_of":"c1","decision":"deny"});
        count_declined(&mut run);
        run["pending"]["expired"] = json!(true);
        count_declined(&mut run);
        run["pending"] = json!({"name":"file_write","decision":"deny"});
        count_declined(&mut run);
        assert_eq!(counts(&run)["repeat_declined"], 1);
        assert_eq!(counts(&run)["repeat_expired"], 1);
        // A low-risk repeat counts as one run without approval.
        let occurrence = json!({"action":"occurrence","entry":1,"note":"again"});
        run["retry_guard"]["actions"][key("issue_write", &occurrence)] =
            json!({"call_id":"c9","state":"uncertain"});
        let mut repeat = occurrence.clone();
        repeat["_repeat_of"] = json!("c9");
        assert_eq!(
            admit(&mut run, "issue_write", &repeat, "c10", &high(), None),
            Admission::Run
        );
        assert_eq!(run["_tool_use"]["issue_write"], json!({"repeat_low":1}));
    }

    #[test]
    fn declined_and_expired_repeats_steer_the_agent_off() {
        assert!(declined(&json!({})).is_none());
        let declined_repeat = declined(&json!({"repeat_of":"c1"})).unwrap();
        assert_eq!(declined_repeat["error_kind"], "repeat_declined");
        assert!(declined_repeat["output"]
            .as_str()
            .unwrap()
            .contains("declined"));
        let expired = declined(&json!({"expired":true})).unwrap();
        assert_eq!(expired["error_kind"], "approval_expired");
        assert!(expired["output"].as_str().unwrap().contains("expired"));
        assert!(expired["output"].as_str().unwrap().contains("Auto mode"));
    }
}
