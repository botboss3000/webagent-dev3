//! Runs the critical tool guard (rules in `tools::critical_guard`) for one call: gathers the
//! user's messages, then asks the agent's guard models in order, each within its own time
//! and all within the total, until one answers. A decision model is asked through the System
//! One request; a text model through a bounded lane answer. Nothing it returns enters chat.
use super::lane::LaneError;
use super::models::ModelRecords;
use super::ports::{
    AgentPolicy, ChatAuthority, MainGuidance, ModuleBindings, RunObservation, RunPresentation,
    ScopedStorage,
};
use super::{config, Runtime};
use crate::ports::{AdmissionEffects, ChatEffects, NotificationEffects, UsageEffects};
use crate::tools::critical_guard::{self as rules, Message, Mode, Policy, Verdict};
use crate::tools::money_guard as money;
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;
use webagent_models::catalog_switch::refusal_text;
use webagent_models::model_selection::{Candidate, FailoverState, ModelRole, SelectionPlan};
use webagent_models::provider::ProviderId;

/// Whether the guard runs for an agent that saved no mode. Runtime test fixtures switch it
/// off, since most of them count model calls exactly; a test that covers the guard saves a mode.
pub static GUARD_DEFAULT: AtomicBool = AtomicBool::new(true);
const INSTRUCTIONS: &str =
    "You check whether a user asked for an action. Answer in the exact one-line form requested.";
const MONEY_INSTRUCTIONS: &str =
    "You check whose money an action moves. Answer with exactly one of the words requested.";

/// What the money question shows a model for call `name(args)`: the action only, never the
/// chat, and whether an argument was too long to show (then no answer counts).
fn money_input(
    description: &str,
    guard: Option<&webagent_abilities::tool_definitions::Guard>,
    name: &str,
    args: &Value,
    policy: &Policy,
) -> (Value, bool) {
    let (shown, too_long) = rules::shown_arguments(args, guard, policy.argument_max_chars);
    (money::state(name, description, shown), !too_long.is_empty())
}

/// Whether `definition`'s guard addition says the tool moves no money.
fn declares_no_money(definition: &webagent_abilities::tool_definitions::ToolDefinition) -> bool {
    definition.guard.as_ref().is_some_and(|g| g.moves_no_money)
}

fn lane_error(error: LaneError) -> anyhow::Error {
    match error {
        LaneError::Rejected(_, message) => anyhow!(message),
        LaneError::Dispatch(error) | LaneError::Internal(error) => error,
    }
}

/// Why nothing judged a call while the owner's catalog switch refuses every model: said on the
/// approval card, where the switch's own text would read as if approving were pointless.
const NO_GUARD_MODEL: &str = "no model is available for the safety check";

/// The models `run` answers with, each as a one-model plan: they judge its calls too while the
/// owner's catalog switch refuses the guard's own models.
fn answering_models(run: &Value) -> Vec<SelectionPlan> {
    let Ok(plan) = serde_json::from_value::<SelectionPlan>(run["selection_plan"].clone()) else {
        return Vec::new();
    };
    let one = |candidate: &Candidate| SelectionPlan {
        candidates: vec![candidate.clone()],
        ..plan.clone()
    };
    plan.candidates.iter().map(one).collect()
}

/// The public reason nothing judged a call.
fn guard_error(error: &anyhow::Error) -> String {
    let error = error.to_string();
    if refusal_text(&error).is_some() {
        return NO_GUARD_MODEL.to_owned();
    }
    error
}

/// What the guard shows a model for call `name(args)`: the state (rule, the newest messages,
/// the arguments), the messages it offers to link and the arguments too long to show.
fn guard_input(
    definition: &webagent_abilities::tool_definitions::ToolDefinition,
    name: &str,
    args: &Value,
    messages: &[Message],
    policy: &Policy,
) -> (Value, Vec<Message>, Vec<String>) {
    let messages = rules::recent(messages, policy);
    let guard = definition.guard.as_ref();
    let (shown, too_long) = rules::shown_arguments(args, guard, policy.argument_max_chars);
    let state = rules::state(name, shown, guard, &messages);
    (state, messages, too_long)
}

/// Writes one money answer to the server log: the tool, the answers and the time, never the
/// arguments or the chat.
fn log_money(tool: &str, record: &Value) {
    tracing::info!(
        tool,
        answer = record["answer"].as_str(),
        model_answer = record["model_answer"].as_str(),
        confidence = record["confidence"].as_f64(),
        model = record["model"].as_str(),
        words = record["words"].as_bool(),
        reading = record["reading"].as_bool(),
        elapsed_ms = record["elapsed_ms"].as_u64(),
        error = record["error"].as_str(),
        skipped = record["skipped"].as_str(),
        "money question (recorded only)"
    );
}

/// One critical call for the guard to judge, in the mode that applies to it.
pub(super) struct GuardCall {
    pub key: String,
    pub name: String,
    pub args: Value,
    pub mode: Mode,
}

impl GuardCall {
    /// What a stored answer is bound to: exactly this call with exactly these arguments.
    pub fn key(call_id: &Value, name: &str, args: &Value) -> String {
        crate::digest(&json!([call_id, name, args]))
    }
}

/// The record of a call no model judged: it did not pass, so the call waits for the user.
fn unasked(mode: Mode) -> Value {
    let mut record = rules::record(None, Some("the guard did not answer"), mode, false);
    record["line"] = json!(rules::approval_line(&record));
    record
}

/// Moves what the guard was shown (`record.input`) to the run, under the waiting call's id, and
/// marks the record `can_save`: the person may keep it with their answer as an example to train
/// a guard model (chat module `tool_approval.rs`). It never reaches a page or the ledger.
pub(super) fn keep_input(run: &mut Value, pending_id: &Value, record: &mut Value) {
    let input = record.as_object_mut().and_then(|r| r.remove("input"));
    let (Some(input), Some(id)) = (input, pending_id.as_str()) else {
        return;
    };
    if !run["guard_inputs"].is_object() {
        run["guard_inputs"] = json!({});
    }
    run["guard_inputs"][id] = input;
    record["can_save"] = json!(true);
}

/// Puts the guard's answer on `pending`, in the mode that applies now. In enforce mode
/// anything but a passed answer, a missing one included, holds the call for the user.
pub(super) fn apply_guard(pending: &mut Value, record: Option<Value>, mode: Mode) {
    let mut record = record
        .filter(Value::is_object)
        .unwrap_or_else(|| unasked(mode));
    record["mode"] = json!(mode.as_str());
    pending["guard_hold"] = json!(mode == Mode::Enforce && record["passed"] != true);
    pending["guard"] = record;
}

impl<
        S: ScopedStorage
            + ChatEffects
            + AdmissionEffects
            + NotificationEffects
            + UsageEffects
            + RunObservation
            + RunPresentation
            + ModelRecords,
        C: config::SchemaCatalog,
        B: Send + Sync,
        A: Send + Sync,
        H: ChatAuthority<S>,
        M: ModuleBindings<S>,
        X: AgentPolicy<S> + MainGuidance<S>,
    > Runtime<S, C, B, A, H, M, X>
{
    /// The mode in which the guard judges tool `name`, or `None` when the tool is not critical
    /// or the agent's guard mode (`settings`, the agent's ability settings) is off.
    pub(super) fn guard_mode(name: &str, settings: &Value, warn_only: bool) -> Option<Mode> {
        let definition = webagent_abilities::tool_definitions::get(name)?;
        let setting = &settings["task_progress"]["critical_guard"];
        let mode = if setting.is_null() && !GUARD_DEFAULT.load(Ordering::Relaxed) {
            Mode::Off
        } else {
            Mode::parse(setting)
        };
        // The caller's level turned the guard off (Runtime): judge and record, never hold.
        let mode = if warn_only && mode == Mode::Enforce {
            Mode::Record
        } else {
            mode
        };
        (definition.critical && mode != Mode::Off).then_some(mode)
    }

    /// Judges `calls` of run `id` with the loop's lock `hold` let go, since a model may take
    /// seconds to answer, all calls at once. Returns the run read again under the lock and one
    /// record per call; `None` when it was stopped or taken over meanwhile, so no answer
    /// counts. The caller saves the records and starts the step again: every check of the step
    /// is then made afresh, and only the saved answer is not asked for twice.
    pub(super) async fn guard_unlocked<'a>(
        &'a self,
        hold: webagent_gate::StepHold<'_>,
        run: &Value,
        id: &'a str,
        generation: &str,
        cancel: &CancellationToken,
        calls: &[GuardCall],
    ) -> Result<Option<(webagent_gate::StepHold<'a>, Value, Vec<Value>)>> {
        drop(hold);
        let asked = futures_util::future::join_all(calls.iter().map(|call| {
            let name = crate::tools::scout::judged_as(&call.name, &call.args);
            self.critical_guard(run, name, &call.args, call.mode)
        }));
        let records = tokio::select! {
            biased;
            () = cancel.cancelled() => return Ok(None),
            records = asked => records,
        };
        let hold = self.step_hold(id).await;
        let current = self.run(id).await?;
        if current["generation"] != generation
            || crate::status(&current) != "running"
            || cancel.is_cancelled()
        {
            return Ok(None);
        }
        Ok(Some((hold, current, records)))
    }

    /// The guard record for the critical call `name(args)` of `run`. A guard that cannot
    /// reach any model returns a record that did not pass, never an error. Asks a model: never
    /// call it with the loop's lock held ([`Self::guard_unlocked`]).
    async fn critical_guard(&self, run: &Value, name: &str, args: &Value, mode: Mode) -> Value {
        let Some(definition) = webagent_abilities::tool_definitions::get(name) else {
            return unasked(mode);
        };
        let policy = Policy::live();
        let sid = run["session_id"].as_str().unwrap_or("");
        let rid = run["id"].as_str().unwrap_or("");
        let messages: Vec<Message> = self
            .native
            .guard_messages(self.store.records(), sid, rid, policy.messages)
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|(label, text)| Message {
                label,
                text,
                cut: false,
                newer_hidden: false,
            })
            .collect();
        let (state, messages, too_long) = guard_input(&definition, name, args, &messages, &policy);
        // The money question is a separate request, asked at the same time; recorded only.
        let (money_state, money_too_long) = money_input(
            &definition.description,
            definition.guard.as_ref(),
            name,
            args,
            &policy,
        );
        // Nothing depends on it yet, but the call waits for both answers: its time is recorded.
        // A tool whose shipped definition moves no money is not asked about.
        let skip_money = money::skipped(name, declares_no_money(definition));
        let timed_money = async {
            if skip_money {
                return (Err(anyhow!("skipped")), 0);
            }
            let started = Instant::now();
            let answer = self.money_verdict(run, &money_state, &policy).await;
            (answer, started.elapsed().as_millis() as u64)
        };
        let (asked, (money_asked, money_ms)) = tokio::join!(
            self.guard_verdict(run, &state, &messages, &policy),
            timed_money
        );
        let (money_answer, money_error) = match money_asked {
            Ok(_) if money_too_long => (None, Some("an argument is too long to show".to_owned())),
            Ok(answer) => (Some(answer), None),
            Err(error) => (None, Some(error.to_string())),
        };
        let (verdict, error) = match asked {
            Ok(verdict) => {
                let unchecked = rules::unchecked(&too_long, &messages, verdict.message.as_deref());
                (Some(verdict), unchecked)
            }
            Err(error) => (None, Some(guard_error(&error))),
        };
        let passed = verdict
            .as_ref()
            .is_some_and(|v| v.passes(&policy, error.as_deref()));
        let mut record = rules::record(verdict.as_ref(), error.as_deref(), mode, passed);
        record["line"] = json!(rules::approval_line(&record));
        record["input"] = state;
        // Recorded only, and only in the server log: the pending call reaches the person chatting
        // whole (`public_run`), and the answer would show a visitor how to word a request.
        let money_record = if skip_money {
            money::skipped_record()
        } else {
            money::record(
                money_answer.as_ref(),
                money_error.as_deref(),
                money::names(name, args),
                policy.money_confidence,
                money_ms,
            )
        };
        log_money(name, &money_record);
        record
    }

    /// An administrator's probe of the money question for call `name(args)`, asked of one
    /// model (`entry_id`) exactly as a guarded call asks it. Returns the model's answer, the
    /// answer that counts after the fixed rules, or the error, and the milliseconds taken.
    pub async fn money_probe(
        &self,
        sid: &str,
        entry_id: &str,
        name: &str,
        args: &Value,
    ) -> Result<Value> {
        let definition = webagent_abilities::tool_definitions::get(name)
            .ok_or_else(|| anyhow!("Unknown tool"))?;
        if money::skipped(name, declares_no_money(definition)) {
            return Ok(money::skipped_record());
        }
        let agent = self.chat.agent_id(self.store.records(), sid).await?;
        let policy = Policy::live();
        let (state, too_long) = money_input(
            &definition.description,
            definition.guard.as_ref(),
            name,
            args,
            &policy,
        );
        let mut plan = self
            .models()
            .agent_model_catalog(&agent)
            .await?
            .resolve_guard_entry(&agent, entry_id)?;
        self.pin_model_plan_in(&mut plan, Some(sid)).await?;
        let run = json!({"agent_id":agent,"session_id":sid,
            "requester_user_id":self.store.records().current_user_id()});
        let started = Instant::now();
        let answer = self.money_ask(&run, plan, &state).await;
        let elapsed = started.elapsed().as_millis() as u64;
        let names = money::names(name, args);
        Ok(match answer {
            Ok(answer) => {
                let counted = if too_long { None } else { Some(&answer) };
                let mut out = money::record(
                    counted,
                    too_long.then_some("an argument is too long to show"),
                    names,
                    policy.money_confidence,
                    elapsed,
                );
                out["model_answer"] = json!(answer.payer.as_str());
                out["confidence"] = json!(answer.confidence);
                out["model"] = json!(answer.model);
                out["elapsed_ms"] = json!(elapsed);
                out
            }
            Err(error) => json!({"error":error.to_string(),"elapsed_ms":elapsed,
                "words":names.business,"reading":names.reading}),
        })
    }

    /// Ask the guard models the money question in order until one answers, within the
    /// policy's time limits (counted apart from the guard's own question).
    async fn money_verdict(
        &self,
        run: &Value,
        state: &Value,
        policy: &Policy,
    ) -> Result<money::Answer> {
        let agent = run["agent_id"].as_str().unwrap_or("");
        let plans = self
            .models()
            .agent_model_catalog(agent)
            .await?
            .resolve_guard(agent)?;
        let started = Instant::now();
        let total = Duration::from_secs(policy.total_seconds);
        let mut last = anyhow!("No money model answered");
        for mut plan in plans {
            let left = total.saturating_sub(started.elapsed());
            if left.is_zero() {
                return Err(anyhow!("Money question timed out"));
            }
            let limit = left.min(Duration::from_secs(policy.model_seconds));
            if let Err(error) = self
                .pin_model_plan_in(&mut plan, run["session_id"].as_str())
                .await
            {
                last = error;
                continue;
            }
            match tokio::time::timeout(limit, self.money_ask(run, plan, state)).await {
                Ok(Ok(answer)) => return Ok(answer),
                Ok(Err(error)) => last = error,
                Err(_) => last = anyhow!("Money model timed out"),
            }
        }
        Err(last)
    }

    /// One guard model's answer to the money question.
    async fn money_ask(
        &self,
        run: &Value,
        plan: SelectionPlan,
        state: &Value,
    ) -> Result<money::Answer> {
        let decision = plan.role == ModelRole::Decision;
        let lane = json!({
            "agent_id": run["agent_id"],
            "session_id": run["session_id"],
            "requester_user_id": run["requester_user_id"],
            "selection_plan": plan,
            "failover_state": FailoverState::default(),
            "call_kind": "safety_check",
        });
        if decision {
            use webagent_models::decision;
            let (selection, tokens) = self.lane_selection(&lane).await.map_err(lane_error)?;
            let limit = Duration::from_secs(120);
            let body = decision::request(&selection.model, state.clone(), &money::questions());
            let choices =
                decision::ask_selected(&self.provider, &selection, &tokens, &body, limit).await?;
            return money::from_choices(&choices, &selection.model);
        }
        let model = plan
            .candidates
            .first()
            .map(|c| c.upstream_model.clone())
            .unwrap_or_default();
        let input = vec![json!({"role":"user","content":money::text_prompt(state)})];
        let answer = self
            .lane_answer_gated(&lane, input, MONEY_INSTRUCTIONS, true)
            .await
            .map_err(lane_error)?;
        money::from_text(&answer, &model).ok_or_else(|| anyhow!("Money model gave no answer"))
    }

    /// An administrator's guard probe: guard check for call `name(args)` with user `messages`,
    /// asked of one model (`entry_id`, a roster entry of session `sid`'s agent) exactly as the
    /// guard would ask it, with no time limit beyond the model's own. Returns the verdict, or
    /// the error, and the milliseconds the model took. Nothing is recorded.
    pub async fn guard_probe(
        &self,
        sid: &str,
        entry_id: &str,
        name: &str,
        args: &Value,
        messages: Vec<Message>,
    ) -> Result<Value> {
        let definition = webagent_abilities::tool_definitions::get(name)
            .ok_or_else(|| anyhow!("Unknown tool"))?;
        let agent = self.chat.agent_id(self.store.records(), sid).await?;
        let policy = Policy::live();
        let (state, messages, too_long) = guard_input(&definition, name, args, &messages, &policy);
        let mut plan = self
            .models()
            .agent_model_catalog(&agent)
            .await?
            .resolve_guard_entry(&agent, entry_id)?;
        self.pin_model_plan_in(&mut plan, Some(sid)).await?;
        let run = json!({"agent_id":agent,"session_id":sid,
            "requester_user_id":self.store.records().current_user_id()});
        let started = Instant::now();
        let answer = self.guard_ask(&run, plan, &state, &messages).await;
        let elapsed = started.elapsed().as_millis() as u64;
        Ok(match answer {
            Ok(verdict) => {
                let unchecked = rules::unchecked(&too_long, &messages, verdict.message.as_deref());
                json!({"verdict":verdict.asked.as_str(),"confidence":verdict.confidence,
                    "message":verdict.message,"model":verdict.model,
                    "passes":verdict.passes(&policy, unchecked.as_deref()),
                    "unchecked":unchecked,"elapsed_ms":elapsed})
            }
            Err(error) => json!({"error":error.to_string(),"elapsed_ms":elapsed}),
        })
    }

    /// Ask the guard models in order until one answers, within the policy's time limits.
    async fn guard_verdict(
        &self,
        run: &Value,
        state: &Value,
        messages: &[Message],
        policy: &Policy,
    ) -> Result<Verdict> {
        let agent = run["agent_id"].as_str().unwrap_or("");
        let mut plans: VecDeque<SelectionPlan> = self
            .models()
            .agent_model_catalog(agent)
            .await?
            .resolve_guard(agent)?
            .into();
        let started = Instant::now();
        let total = Duration::from_secs(policy.total_seconds);
        let mut last = anyhow!("No guard model answered");
        let mut added = false;
        while let Some(mut plan) = plans.pop_front() {
            let left = total.saturating_sub(started.elapsed());
            if left.is_zero() {
                return Err(anyhow!("Guard timed out"));
            }
            let limit = left.min(Duration::from_secs(policy.model_seconds));
            let ask = async {
                self.pin_model_plan_in(&mut plan, run["session_id"].as_str())
                    .await?;
                self.guard_ask(run, plan, state, messages).await
            };
            last = match tokio::time::timeout(limit, ask).await {
                Ok(Ok(verdict)) => return Ok(verdict),
                Ok(Err(error)) => error,
                Err(_) => anyhow!("Guard model timed out"),
            };
            // The agent owner's catalog switch refused this model: after the guard's other
            // models the ones answering this chat judge the call, so the check still runs.
            if !added && refusal_text(&last.to_string()).is_some() {
                added = true;
                plans.extend(answering_models(run));
            }
        }
        Err(last)
    }

    /// One guard model's verdict.
    async fn guard_ask(
        &self,
        run: &Value,
        plan: SelectionPlan,
        state: &Value,
        messages: &[Message],
    ) -> Result<Verdict> {
        let decision = plan.role == ModelRole::Decision;
        let lane = json!({
            "agent_id": run["agent_id"],
            "session_id": run["session_id"],
            "requester_user_id": run["requester_user_id"],
            "selection_plan": plan,
            "failover_state": FailoverState::default(),
            "call_kind": "safety_check",
        });
        if decision {
            use webagent_models::decision;
            let (selection, tokens) = self.lane_selection(&lane).await.map_err(lane_error)?;
            // The caller's timeout bounds the request; this only caps a stuck connection.
            let limit = Duration::from_secs(120);
            let choices = if selection.provider == ProviderId::Local {
                // A self-hosted model reads little: show it only the newest messages that fit.
                let reads = decision::local_input_limit(&selection.model).await?;
                let (state, kept) = rules::fit(state, messages, reads);
                let body = decision::request(&selection.model, state, &rules::questions(&kept));
                let choices = decision::ask_local(&selection.model, &body, limit).await?;
                let verdict = rules::from_choices(&choices, &selection.model)?;
                if kept.len() < messages.len() && verdict.message.as_deref() == Some(rules::TASK) {
                    // A message it could not read may take the task back: ask the next model.
                    return Err(anyhow!("Guard model could not read every later message"));
                }
                return Ok(verdict);
            } else {
                let body =
                    decision::request(&selection.model, state.clone(), &rules::questions(messages));
                decision::ask_selected(&self.provider, &selection, &tokens, &body, limit).await?
            };
            return rules::from_choices(&choices, &selection.model);
        }
        let model = plan
            .candidates
            .first()
            .map(|c| c.upstream_model.clone())
            .unwrap_or_default();
        let input = vec![json!({"role":"user","content":rules::text_prompt(state)})];
        let answer = self
            // Without the loop's lock: waiting for it would use up the guard's few seconds and
            // hold calls nobody needs to approve. The model's access is still checked right
            // before the request leaves.
            .lane_answer_gated(&lane, input, INSTRUCTIONS, true)
            .await
            .map_err(lane_error)?;
        rules::from_text(&answer, messages, &model)
            .ok_or_else(|| anyhow!("Guard model gave no verdict"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_passed_answer_lets_an_enforced_call_through() {
        let passed = json!({"passed":true,"mode":"record"});
        let refused = json!({"passed":false,"mode":"record"});
        for (record, mode, hold) in [
            (Some(passed.clone()), Mode::Enforce, false),
            (Some(refused.clone()), Mode::Enforce, true),
            (None, Mode::Enforce, true),
            (Some(Value::Null), Mode::Enforce, true),
            (Some(refused), Mode::Record, false),
            (None, Mode::Record, false),
        ] {
            let mut pending = json!({});
            apply_guard(&mut pending, record, mode);
            assert_eq!(pending["guard_hold"], hold);
            assert_eq!(pending["guard"]["mode"], mode.as_str());
        }
    }

    #[test]
    fn the_money_question_is_shown_only_the_action() {
        let policy = Policy {
            argument_max_chars: 20,
            ..Policy::default()
        };
        let (state, too_long) = money_input(
            "Refund an order",
            None,
            "refund",
            &json!({"order":"1042","amount":5}),
            &policy,
        );
        assert!(!too_long);
        assert_eq!(state["action"]["tool"], "refund");
        assert_eq!(state["action"]["description"], "Refund an order");
        assert_eq!(state["action"]["arguments"]["order"], "1042");
        assert!(state["rule"].is_string());
        // Only the rule and the action: no chat messages.
        assert_eq!(state.as_object().unwrap().len(), 2);
        // An argument too long to show is flagged, so no answer counts.
        let (_, long) = money_input(
            "d",
            None,
            "refund",
            &json!({"note":"x".repeat(50)}),
            &policy,
        );
        assert!(long);
    }

    #[test]
    fn what_the_guard_was_shown_stays_on_the_run() {
        let mut run = json!({});
        let mut record = json!({"passed":false,"input":{"action":"a"}});
        keep_input(&mut run, &json!("p1"), &mut record);
        assert_eq!(record, json!({"passed":false,"can_save":true}));
        assert_eq!(run, json!({"guard_inputs":{"p1":{"action":"a"}}}));
        let mut unasked = json!({"passed":true});
        keep_input(&mut run, &json!("p2"), &mut unasked);
        assert_eq!(unasked, json!({"passed":true}));
        assert!(run["guard_inputs"]["p2"].is_null());
    }

    #[test]
    fn a_stored_answer_is_bound_to_its_call_and_arguments() {
        let key = GuardCall::key(&json!("c1"), "send", &json!({"to":"a"}));
        assert_eq!(
            key,
            GuardCall::key(&json!("c1"), "send", &json!({"to":"a"}))
        );
        assert_ne!(
            key,
            GuardCall::key(&json!("c1"), "send", &json!({"to":"b"}))
        );
        assert_ne!(
            key,
            GuardCall::key(&json!("c2"), "send", &json!({"to":"a"}))
        );
    }

    /// A member must not read on an approval card that the agent cannot reply: the approved tool
    /// would run.
    #[test]
    fn a_guard_without_an_allowed_model_says_so_on_the_card() {
        use webagent_models::catalog_switch::{CatalogBlocked, CatalogReason};
        for owner in [true, false] {
            let blocked = CatalogBlocked {
                owner,
                reason: CatalogReason::UsedUp,
                payer: "owner".into(),
                above_free: false,
            };
            let error = guard_error(&blocked.error());
            let record = rules::record(None, Some(&error), Mode::Enforce, false);
            assert_eq!(
                rules::approval_line(&record),
                format!("Guard: could not check this call ({NO_GUARD_MODEL})")
            );
        }
        assert_eq!(guard_error(&anyhow!("Guard timed out")), "Guard timed out");
    }

    #[test]
    fn a_blocked_guard_model_leaves_the_judging_to_the_answering_models() {
        let candidate = |entry: &str| {
            json!({"entry_id":entry,"entry_revision":1,"connection_id":"c",
                "connection_revision":1,"credential_ref":"cred","transport":"deepseek",
                "upstream_model":entry})
        };
        let run = json!({"selection_plan":{"version":2,"agent_id":"a","owner_id":"o",
            "candidates":[candidate("mine"),candidate("spare")]}});
        let plans = answering_models(&run);
        let models: Vec<_> = plans
            .iter()
            .map(|plan| (plan.candidates.len(), plan.candidates[0].entry_id.as_str()))
            .collect();
        assert_eq!(models, [(1, "mine"), (1, "spare")]);
        // A run without a plan adds nothing, and the guard keeps its own refusal.
        assert!(answering_models(&json!({})).is_empty());
    }
}
