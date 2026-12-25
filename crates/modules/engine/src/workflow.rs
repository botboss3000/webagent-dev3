//! A checkpoint is a named stop in a run, such as admission, a tool request, or
//! final publication. Each has typed facts and a recorded decision. Optional
//! modules may advise at supported stops, but cannot bypass Rust's controls.
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Checkpoint {
    Admission,
    AttachmentPreparation,
    ContextAssembly,
    ModelDispatch,
    ModelOutput,
    PreTool,
    ToolResult,
    Publication,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "decision", rename_all = "snake_case")]
pub enum Decision {
    Pass,
    Reject { reason: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelSnapshot {
    pub input_digest: String,
    pub instructions_digest: String,
    pub schemas_digest: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreToolInput {
    pub name: String,
    pub arguments_digest: String,
    pub policy_version: u64,
    pub mode_revision: u64,
    pub visibility_revision: u64,
    pub ability_state_revision: u64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToolResultInput {
    pub status: String,
    pub result_digest: String,
}
/// Gate-specific facts, without raw model, client, or tool payloads.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "checkpoint", content = "facts", rename_all = "snake_case")]
pub enum Input {
    Admission { request_digest: String },
    AttachmentPreparation { attachment_count: usize },
    ContextAssembly(ModelSnapshot),
    ModelDispatch(ModelSnapshot),
    ModelOutput { output_digest: String },
    PreTool(PreToolInput),
    ToolResult(ToolResultInput),
    Publication { text_digest: String },
}
impl Input {
    pub fn checkpoint(&self) -> Checkpoint {
        match self {
            Self::Admission { .. } => Checkpoint::Admission,
            Self::AttachmentPreparation { .. } => Checkpoint::AttachmentPreparation,
            Self::ContextAssembly(_) => Checkpoint::ContextAssembly,
            Self::ModelDispatch(_) => Checkpoint::ModelDispatch,
            Self::ModelOutput { .. } => Checkpoint::ModelOutput,
            Self::PreTool(_) => Checkpoint::PreTool,
            Self::ToolResult(_) => Checkpoint::ToolResult,
            Self::Publication { .. } => Checkpoint::Publication,
        }
    }
}
pub fn digest_input(input: &Input) -> Result<String> {
    Ok(hex::encode(Sha256::digest(serde_json::to_vec(input)?)))
}

/// Whether a run has used its wall-clock budget: the run's clock starts the first time it is
/// checked; when `limit` seconds have passed the clock is cleared (so a continued run starts a
/// new budget) and the limit is returned. No limit: `None`.
pub fn clock_exceeded(run: &mut Value, limit: Option<u32>, now: u64) -> Option<u32> {
    let limit = limit?;
    let Some(started) = run["clock_started"].as_u64() else {
        run["clock_started"] = json!(now);
        return None;
    };
    if now.saturating_sub(started) < u64::from(limit) {
        return None;
    }
    if let Some(map) = run.as_object_mut() {
        map.remove("clock_started");
        // For a run that goes on from this one without the person continuing it.
        map.insert("clock_spent".into(), json!(limit));
    }
    Some(limit)
}

/// The name a pause message gives the agent owner's plan (an access tier id).
fn plan_name(tier: &str) -> &str {
    match tier {
        "free" => "Free",
        "plus" => "Plus",
        "anonymous" => "guest",
        other => other,
    }
}

/// RUN LIMITS: the reason a run must pause before its next step, if any: its steps since the
/// last continue (`turns`), then its clock. `agent` is the agent's level limits and `plan` the
/// owner's plan limits (empty: none; an administrator's); the stricter of each applies
/// ([`RuntimeLimits::meet`], where absent means no limit on either side). The message names the
/// owner's plan when the plan's limit is the one reached, and says how to go on.
pub fn run_limit_pause(
    run: &mut Value,
    agent: &webagent_access::runtime::RuntimeLimits,
    plan: &webagent_access::runtime::RuntimeLimits,
    tier: &str,
    now: u64,
) -> Option<String> {
    let limits = agent.meet(plan);
    let planned = |limit: u32, own: Option<u32>, of_plan: Option<u32>| {
        of_plan == Some(limit) && own != Some(limit)
    };
    if let Some(steps) = limits.max_steps {
        if run["turns"].as_u64().unwrap_or(0) >= u64::from(steps) {
            return Some(if planned(steps, agent.max_steps, plan.max_steps) {
                format!(
                    "This run reached the {steps}-step limit of the agent owner's {} plan; \
                     continue it to run up to {steps} more steps",
                    plan_name(tier)
                )
            } else {
                format!("This run reached its limit of {steps} steps")
            });
        }
    }
    let seconds = clock_exceeded(run, limits.max_run_seconds, now)?;
    Some(
        if planned(seconds, agent.max_run_seconds, plan.max_run_seconds) {
            format!(
                "This run reached the {}-minute time limit of the agent owner's {} plan; \
                 continue it to start a new time budget",
                seconds / 60,
                plan_name(tier)
            )
        } else {
            format!(
                "This run reached its time limit of {seconds} seconds; continue it to start a \
                 new time budget"
            )
        },
    )
}

/// RUN LIMITS: a run leaving a wait for a person (an approval) does not count the time waited
/// on its clock: `stored` is the run as saved before this write. The clock's start moves on by
/// the time waited, never past now.
pub fn skip_person_wait(run: &mut Value, stored: &Value, now: u64) {
    if stored["status"] != "waiting_approval" || run["status"] == "waiting_approval" {
        return;
    }
    let (Some(started), Some(since)) = (
        run["clock_started"].as_u64(),
        stored["pending"]["waiting_since"].as_u64(),
    ) else {
        return;
    };
    let waited = now.saturating_sub(since.max(started));
    run["clock_started"] = json!(started.saturating_add(waited).min(now));
}

#[cfg(test)]
mod clock_tests {
    use serde_json::json;

    #[test]
    fn wall_clock_budget_starts_pauses_and_restarts() {
        let mut run = json!({});
        assert_eq!(super::clock_exceeded(&mut run, None, 100), None);
        assert!(run.get("clock_started").is_none());
        assert_eq!(super::clock_exceeded(&mut run, Some(60), 100), None);
        assert_eq!(super::clock_exceeded(&mut run, Some(60), 159), None);
        assert_eq!(super::clock_exceeded(&mut run, Some(60), 160), Some(60));
        assert!(run.get("clock_started").is_none());
        assert_eq!(super::clock_exceeded(&mut run, Some(60), 500), None);
    }

    use webagent_access::runtime::RuntimeLimits;
    fn limits(steps: Option<u32>, seconds: Option<u32>) -> RuntimeLimits {
        RuntimeLimits {
            max_steps: steps,
            max_run_seconds: seconds,
            ..Default::default()
        }
    }

    #[test]
    fn the_stricter_of_plan_and_agent_pauses_and_the_message_names_the_plan() {
        let none = limits(None, None);
        // The owner's Free plan: 100 steps; no agent limit.
        let mut run = json!({"turns": 99});
        let free = limits(Some(100), Some(1800));
        assert_eq!(
            super::run_limit_pause(&mut run, &none, &free, "free", 1),
            None
        );
        run["turns"] = json!(100);
        let message = super::run_limit_pause(&mut run, &none, &free, "free", 1).unwrap();
        assert!(
            message.contains("100-step limit of the agent owner's Free plan"),
            "{message}"
        );
        assert!(message.contains("continue it"), "{message}");
        // An agent level of 20 still wins, with the agent's own message.
        run["turns"] = json!(20);
        let message =
            super::run_limit_pause(&mut run, &limits(Some(20), None), &free, "free", 1).unwrap();
        assert_eq!(message, "This run reached its limit of 20 steps");
        // An administrator's plan is empty: nothing but the agent's own limits applies.
        let mut run = json!({"turns": 10_000});
        assert_eq!(
            super::run_limit_pause(&mut run, &none, &none, "administrator", 1),
            None
        );
        assert!(run.get("clock_started").is_none());
        // The plan's time limit: the clock starts at the first check.
        let mut run = json!({"turns": 0});
        let guest = limits(Some(40), Some(600));
        assert_eq!(
            super::run_limit_pause(&mut run, &none, &guest, "anonymous", 100),
            None
        );
        let message = super::run_limit_pause(&mut run, &none, &guest, "anonymous", 700).unwrap();
        assert!(
            message.contains("10-minute time limit of the agent owner's guest plan"),
            "{message}"
        );
    }

    #[test]
    fn time_waiting_for_an_approval_does_not_use_the_clock() {
        let stored = json!({"status":"waiting_approval","pending":{"waiting_since":1_000}});
        // Started at 400, waited 1,000 to 4,600 for the person: the clock moves on by 3,600.
        let mut run = json!({"status":"queued","clock_started":400});
        super::skip_person_wait(&mut run, &stored, 4_600);
        assert_eq!(run["clock_started"], 4_000);
        // Still waiting, or not leaving a wait: unchanged.
        let mut waiting = json!({"status":"waiting_approval","clock_started":400});
        super::skip_person_wait(&mut waiting, &stored, 4_600);
        assert_eq!(waiting["clock_started"], 400);
        let mut running = json!({"status":"queued","clock_started":400});
        super::skip_person_wait(&mut running, &json!({"status":"running"}), 4_600);
        assert_eq!(running["clock_started"], 400);
        // No clock yet: nothing to move.
        let mut fresh = json!({"status":"queued"});
        super::skip_person_wait(&mut fresh, &stored, 4_600);
        assert!(fresh.get("clock_started").is_none());
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    pub schema_version: u32,
    pub max_context_bytes: usize,
    pub max_publication_bytes: usize,
    pub modules: BTreeMap<String, Vec<String>>,
}
impl Policy {
    pub fn resolve(overrides: Option<&Value>) -> Result<Self> {
        let defaults =
            crate::runtime::config::Config::<crate::runtime::config::UnboundSchemas>::default();
        let mut value = json!({"schema_version":1,"max_context_bytes":defaults.context.max_context_bytes,
            "max_publication_bytes":defaults.workflow.max_publication_bytes,"modules":defaults.workflow.modules});
        if let Some(overrides) = overrides {
            let fields = overrides
                .as_object()
                .ok_or_else(|| anyhow::anyhow!("Policy must be an object"))?;
            for (key, field) in fields {
                value[key] = field.clone();
            }
        }
        let policy: Self = serde_json::from_value(value)?;
        if policy.schema_version != 1
            || !(1024..=4_194_304).contains(&policy.max_context_bytes)
            || !(1..=262144).contains(&policy.max_publication_bytes)
        {
            bail!("Invalid workflow policy or operator ceiling exceeded");
        }
        for checkpoint in policy.modules.keys() {
            let checkpoint: Checkpoint = serde_json::from_value(json!(checkpoint))?;
            // Gate manifests constrain each configured module to its fixed Rust checkpoint.
            // Selection order is operator-defined; it never changes checkpoint order.
            crate::gate_registry::selected(&policy, checkpoint)?;
        }
        Ok(policy)
    }
    pub fn revision(&self) -> Result<String> {
        let mut digest = Sha256::new();
        digest.update(serde_json::to_vec(self)?);
        // A live JSON gate edit changes the receipt identity even when activation
        // and order stay the same. A run can then re-evaluate at the next boundary.
        for checkpoint in self.modules.keys() {
            let checkpoint: Checkpoint = serde_json::from_value(json!(checkpoint))?;
            for selected in crate::gate_registry::selected(self, checkpoint)? {
                digest.update(serde_json::to_vec(&selected.manifest.config)?);
            }
        }
        Ok(hex::encode(digest.finalize()))
    }
}

/// Receipts are private run state, committed with the surrounding transition.
/// Include generation, policy revision and exact typed input identity.
pub fn record(run: &mut Value, policy: &Policy, input: &Input, decision: Decision) -> Result<()> {
    let checkpoint = input.checkpoint();
    let input_digest = digest_input(input)?;
    let name = serde_json::to_value(checkpoint)?
        .as_str()
        .unwrap()
        .to_owned();
    if run.get("workflow").is_none() {
        run["workflow"] = json!({"schema_version":1,"receipts":{}});
    }
    run["workflow"]["receipts"][&name] = json!({
        "checkpoint": checkpoint, "generation":run["generation"],
        "policy_revision":policy.revision()?, "input_digest":input_digest,
        "turn":run["turns"], "call_index":run["call_index"], "result":decision
    });
    Ok(())
}

/// The tool result inherits the authorized dispatch identity, even after a
/// restart changes the run generation or effective policy.
pub fn record_tool_result(run: &mut Value, result: &Value) -> Result<()> {
    if let Some(previous) = run.pointer("/workflow/receipts/pre_tool").cloned() {
        let input = Input::ToolResult(ToolResultInput {
            status: result["status"].as_str().unwrap_or("unknown").to_owned(),
            result_digest: hex::encode(Sha256::digest(serde_json::to_vec(result)?)),
        });
        let mut receipt = previous;
        receipt["checkpoint"] = json!(Checkpoint::ToolResult);
        receipt["input_digest"] = json!(digest_input(&input)?);
        receipt["result"] = if result["status"] == "denied" {
            json!(Decision::Reject {
                reason: "Tool invocation denied".into()
            })
        } else {
            json!(Decision::Pass)
        };
        run["workflow"]["receipts"]["tool_result"] = receipt;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn pre_tool(name: &str) -> Input {
        Input::PreTool(PreToolInput {
            name: name.into(),
            arguments_digest: "digest".into(),
            policy_version: 1,
            mode_revision: 0,
            visibility_revision: 0,
            ability_state_revision: 0,
        })
    }
    #[test]
    fn rejects_unsafe_or_unknown_configuration() {
        for value in [
            // Step and attempt limits moved to each agent's capability levels.
            json!({"max_attempts":3}),
            json!({"max_turns":80}),
            json!({"schema_version":2}),
            json!({"disable_authorization":true}),
            json!({"modules":{"pre_tool":["unknown"]}}),
            json!({"modules":{"pre_tool":["publication_size_guard_v1"]}}),
            json!({"modules":{"publication":["unknown"]}}),
            json!({"modules":{"publication":["publication_size_guard_v1","publication_size_guard_v1"]}}),
            json!({"modules":{"arbitrary_gate":[]}}),
        ] {
            assert!(Policy::resolve(Some(&value)).is_err());
        }
    }
    #[test]
    fn publication_module_modes_are_explicit_and_bounded() {
        for name in [
            "publication_size_guard_v1",
            "optional:publication_size_guard_v1",
        ] {
            let policy = Policy::resolve(Some(&json!({"modules":{"publication":[name]}}))).unwrap();
            assert_eq!(policy.modules["publication"], vec![name]);
        }
    }
    #[test]
    fn receipts_bind_policy_generation_and_input() {
        let p = Policy::resolve(None).unwrap();
        let mut run = json!({"generation":"g1","turns":1,"call_index":0});
        record(&mut run, &p, &pre_tool("read"), Decision::Pass).unwrap();
        let first = run["workflow"]["receipts"]["pre_tool"].clone();
        run["generation"] = json!("g2");
        record(&mut run, &p, &pre_tool("write"), Decision::Pass).unwrap();
        assert_ne!(
            first["input_digest"],
            run["workflow"]["receipts"]["pre_tool"]["input_digest"]
        );
        assert_eq!(run["workflow"]["receipts"]["pre_tool"]["generation"], "g2");
    }
    #[test]
    fn gate_inputs_are_typed_and_cannot_be_mislabeled() {
        let input = Input::Publication {
            text_digest: "accepted".into(),
        };
        assert_eq!(input.checkpoint(), Checkpoint::Publication);
        assert!(serde_json::from_value::<Input>(json!({
            "checkpoint":"publication","facts":{"text":"raw untyped content"}}))
        .is_err());
    }
}
