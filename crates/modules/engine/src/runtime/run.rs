//! Engine-owned claimed-run execution, context reconstruction and first-poll/tool fences.
use super::cache_estimate::Warmth;
use super::failure::{response_start, role_dispatch_run, terminal, validate_system_summary_input};
use super::offered::always_on;
use super::ports::{
    AgentPolicy, ChatAuthority, ContextDiagnostics, CredentialBindings, FollowupQueue,
    InstallationAccess, MainGuidance, ModelDiagnostics, ModuleBindings, NativePolicy, PromptSlots,
    ProviderUsage, RunObservation, RunPresentation, ScopedStorage, SessionBinding, SkillSources,
    StartupPolicy,
};
use super::{background_compaction, config, models::ModelRecords, speakers, Runtime};
use crate::context::abilities::{self, Catalog};
use crate::gates::protocol as gate_protocol;
use crate::gates::{self as gate_registry, controls as gate_controls};
use crate::output as engine_output;
use crate::ports::{AdmissionEffects, ChatEffects, NotificationEffects, ToolJournal, UsageEffects};
use crate::tools::{self, execution as tool_execution};
use crate::{
    context_accounting, context_assembly, context_compaction, context_input, digest, now, provider,
    publication, status, uuid, workflow,
};
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use std::{sync::Arc, time::Duration};
use tokio_util::sync::CancellationToken;
use webagent_access as access;
use webagent_models::compaction::ModelSummarizer;
use webagent_models::model_selection::ModelRole;

/// Number of the run's latest model turn. Unlike `turns`, the turn budget that a resume
/// resets, it never repeats, so it keys the run's durable model steps.
/// Guidance IDs of skills whose `load_skill` result, text included, is still in `input`.
fn skills_in_history(input: &Value) -> std::collections::HashSet<String> {
    let items = input.as_array().map(Vec::as_slice).unwrap_or_default();
    // Parse only load_skill results: other tool outputs can be large and are never skills.
    let calls: std::collections::HashSet<&str> = items
        .iter()
        .filter(|item| item["type"] == "function_call" && item["name"] == "load_skill")
        .filter_map(|item| item["call_id"].as_str())
        .collect();
    if calls.is_empty() {
        return std::collections::HashSet::new();
    }
    items
        .iter()
        .filter(|item| {
            item["type"] == "function_call_output"
                && item["call_id"]
                    .as_str()
                    .is_some_and(|id| calls.contains(id))
        })
        .filter_map(|item| serde_json::from_str::<Value>(item["output"].as_str()?).ok())
        .filter_map(|result| {
            let skill = &result["output"];
            if skill["status"] != "loaded"
                || skill["context_source"] != "live_skill_catalog"
                || !skill["text"].is_string()
            {
                return None;
            }
            let (ability, name) = (skill["ability_id"].as_str()?, skill["skill_id"].as_str()?);
            Some(match skill["kind"].as_str()? {
                "ability" => format!("ability:{ability}"),
                "own" => format!("own:base:{name}"),
                kind => format!("{kind}:{ability}:{name}"),
            })
        })
        .collect()
}

/// Asking the agent to file an `agent_review` note for a new issue group is switched off:
/// it spends a call in the user's session. A forked reviewer that records the note without
/// touching the session's context is planned; until it is built and validated, issue groups
/// are still recorded but never prompted.
const REVIEW_PROMPTS_ENABLED: bool = false;
// doc: message-policy#after-stop
/// How long a model call stopped by the user may still hand back what it had written.
const AFTER_STOP_GRACE: Duration = Duration::from_secs(20);
/// The most text of a stopped call kept for the "Completed after the stop request" bubble.
const AFTER_STOP_MAX_BYTES: usize = 64 * 1024;

/// Add `request` to the newest result of `tool` in the run's history, as `review_request`.
/// False when there is no such result to carry it.
fn attach_review_request(run: &mut Value, tool: &str, request: &str) -> bool {
    let Some(input) = run["input"].as_array_mut() else {
        return false;
    };
    let call_id = input
        .iter()
        .rev()
        .find(|item| item["type"] == "function_call" && item["name"] == tool)
        .and_then(|item| item["call_id"].as_str())
        .map(str::to_owned);
    let Some(call_id) = call_id else {
        return false;
    };
    let Some(output) = input
        .iter_mut()
        .rev()
        .find(|item| item["type"] == "function_call_output" && item["call_id"] == call_id.as_str())
    else {
        return false;
    };
    let Some(mut result) = output["output"]
        .as_str()
        .and_then(|text| serde_json::from_str::<Value>(text).ok())
        .filter(Value::is_object)
    else {
        return false;
    };
    result["review_request"] = json!(request);
    output["output"] = json!(result.to_string());
    true
}

/// Remove the call-scoped note (system/developer messages with no item type) that ends a
/// projected request, before a fork or closing message is appended in its place.
fn drop_call_note(input: &mut Vec<Value>) {
    while input.last().is_some_and(|item| {
        item.get("type").is_none() && matches!(item["role"].as_str(), Some("system" | "developer"))
    }) {
        input.pop();
    }
}

pub fn model_turn(run: &Value) -> u64 {
    run["model_turn"]
        .as_u64()
        .or(run["turns"].as_u64())
        .unwrap_or(0)
}
/// Count one model response against both the turn budget and the step numbering.
pub fn advance_turn(run: &mut Value) {
    run["model_turn"] = json!(model_turn(run) + 1);
    run["turns"] = json!(run["turns"].as_u64().expect("run counters are numbers") + 1);
    super::health::record_step(run);
}
/// Drop each result that does not follow its own unanswered call. Providers and
/// context projection reject such a result; resumed runs used to lose their calls
/// from durable history while keeping the results.
pub fn drop_orphan_outputs(input: &mut Vec<Value>) {
    let mut open = std::collections::HashSet::new();
    input.retain(|item| match item["type"].as_str() {
        Some("function_call") => {
            if let Some(id) = item["call_id"].as_str() {
                open.insert(id.to_owned());
            }
            true
        }
        Some("function_call_output") => item["call_id"].as_str().is_some_and(|id| open.remove(id)),
        _ => true,
    });
}
/// History reaches a new run only after earlier runs ended. A call they left
/// unpaired, for example after abandoned recovery, gets a content-free
/// unknown-outcome result so providers accept the context and nothing is replayed.
pub fn pair_unresolved_calls(input: &mut Vec<Value>) {
    drop_orphan_outputs(input);
    let answered: std::collections::HashSet<String> = input
        .iter()
        .filter(|item| item["type"] == "function_call_output")
        .filter_map(|item| item["call_id"].as_str().map(str::to_owned))
        .collect();
    let mut index = 0;
    while index < input.len() {
        if input[index]["type"] != "function_call" {
            index += 1;
            continue;
        }
        // Keep one model turn's calls and results together; add missing results after them.
        let mut end = index;
        while end < input.len()
            && matches!(
                input[end]["type"].as_str(),
                Some("function_call" | "function_call_output" | "reasoning")
            )
        {
            end += 1;
        }
        let missing: Vec<Value> = input[index..end].iter()
            .filter(|item| item["type"] == "function_call")
            .filter_map(|item| item["call_id"].as_str())
            .filter(|id| !answered.contains(*id))
            .map(|id| json!({"type":"function_call_output","call_id":id,"output":json!({
                "status":"interrupted","execution_state":"outcome_unknown","no_retry":true,
                "output":"This call ended without a recorded result. Its outcome is unknown; do not replay it. Check existing effects before further writes."}).to_string()}))
            .collect();
        let added = missing.len();
        input.splice(end..end, missing);
        index = end + added;
    }
}
/// Serialized request bytes per provider token for this call. A previous call in the run
/// that reported usage for the same model gives the measured ratio; otherwise the model's
/// provider file may set one. `None` keeps the app-wide `characters_per_token`.
fn bytes_per_token(run: &Value, selection: &provider::ProviderSelection) -> Option<f64> {
    let last = &run["token_calibration"];
    let reported = run["usage"]["reported_calls"].as_u64();
    let measured = last["model"].as_str() == Some(selection.model.as_str())
        && reported.is_some()
        && reported == last["reported_calls"].as_u64().map(|calls| calls + 1);
    let bytes = last["envelope_bytes"].as_u64();
    let tokens = run["usage"]["latest"]["input_tokens"]
        .as_u64()
        .filter(|tokens| *tokens > 0);
    if let (true, Some(bytes), Some(tokens)) = (measured, bytes, tokens) {
        return Some((bytes as f64 / tokens as f64).clamp(1.0, 16.0));
    }
    webagent_models::providers::characters_per_token(selection.provider, &selection.model)
        .ok()
        .flatten()
}

/// One bounded emergency fold is allowed when a provider still rejects a request for
/// exceeding its window (tokenizer drift, replayed reasoning, a mid-run model swap).
fn context_limit_foldable(run: &Value, error: &anyhow::Error) -> bool {
    let failure = error.downcast_ref::<provider::ProviderFailure>();
    failure.is_some_and(|failure| {
        failure.kind == webagent_models::model_selection::FailureKind::ContextLimit
            && !failure.response_started
    }) && run["context_limit_folds"].as_u64().unwrap_or(0) < 1
}

/// Provider tokens for serialized bytes, using the call's measured ratio when known.
pub(super) fn tokens_for(bytes: usize, config: &context_compaction::Config) -> usize {
    match config.bytes_per_token {
        Some(ratio) => (bytes as f64 / ratio).ceil() as usize,
        None => bytes / config.characters_per_token.max(1),
    }
}

/// The output allowance a call may request: the configured budget (default 64k), capped by
/// the model's published maximum and by the room its context window leaves after the prompt.
pub(super) fn output_allowance(
    selection: &provider::ProviderSelection,
    prompt_tokens: usize,
    desired: usize,
) -> usize {
    let context = webagent_models::providers::context(selection.provider, &selection.model);
    output_allowance_within(selection, prompt_tokens, desired, context)
}

/// `output_allowance` inside `context` tokens: the model's ceiling, so request and reply
/// together never pass it.
pub(super) fn output_allowance_within(
    selection: &provider::ProviderSelection,
    prompt_tokens: usize,
    desired: usize,
    context: Option<usize>,
) -> usize {
    let model_max = webagent_models::providers::max_output(selection.provider, &selection.model)
        .unwrap_or(desired);
    let context = context.unwrap_or(prompt_tokens.saturating_add(desired));
    desired
        .min(model_max)
        .min(context.saturating_sub(prompt_tokens).saturating_sub(8_192))
        .max(1_024)
}

/// Content-free outline of a history for the operator log: each item's kind, and the
/// call id of tool calls and results so an unpaired one can be spotted.
fn history_shape(history: &[Value]) -> String {
    history
        .iter()
        .take(64)
        .map(|item| {
            let kind = item["type"]
                .as_str()
                .or(item["role"].as_str())
                .unwrap_or("?");
            match item["call_id"].as_str() {
                Some(call) => format!("{kind}({call})"),
                None => kind.to_owned(),
            }
        })
        .collect::<Vec<_>>()
        .join(",")
}

/// Group digits in threes so byte and token counts read at a glance.
fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Explain a context assembly failure. A trigger below the fixed overhead gets the measured
/// sizes from the content-free assembly report; other codes keep the short form.
fn assembly_failure_message(
    code: &str,
    stage: &str,
    report: &Value,
    compaction: &context_compaction::Config,
) -> String {
    let short = format!("Context error: {stage}/{code}; review this run");
    if code != "trigger_overhead_exceeds_budget" {
        return short;
    }
    // Same bytes-per-token ratio the planner used for this call.
    let ratio = compaction
        .bytes_per_token
        .unwrap_or(compaction.characters_per_token as f64)
        .max(1.0);
    let tokens = |bytes: u64| (bytes as f64 / ratio).ceil() as u64;
    let sized = |bytes: u64| {
        format!(
            "{} bytes (~{} tokens)",
            grouped(bytes),
            grouped(tokens(bytes))
        )
    };
    let trigger = compaction.trigger_tokens as u64;
    let mut text = format!(
        "Context error: {stage}/{code}. The compaction trigger ({} tokens, {} bytes) is below \
         the fixed overhead every model call resends (instructions, skill guidance and tool \
         schemas). Compaction only summarizes conversation history, so even an empty history \
         would stay over the trigger and no summary was attempted.",
        grouped(trigger),
        grouped(compaction.token_bytes(compaction.trigger_tokens) as u64)
    );
    let field = |name: &str| report[name].as_u64();
    let (Some(instructions), Some(schemas)) = (
        field("instructions_json_bytes"),
        field("schemas_json_bytes"),
    ) else {
        return text;
    };
    let framing = field("framing_bytes").unwrap_or(0);
    let overhead = instructions + schemas + framing;
    text.push_str(&format!(
        " Fixed overhead: {} = instructions and skill guidance {} + tool schemas {} + framing {} bytes.",
        sized(overhead),
        sized(instructions),
        sized(schemas),
        grouped(framing)
    ));
    if let Some(history) = field("history_json_bytes") {
        text.push_str(&format!(" History: {}.", sized(history)));
    }
    if let Some(max) = field("max_bytes") {
        text.push_str(&format!(" Model limit: {}.", sized(max)));
    }
    let needed = tokens(overhead) + (compaction.tail() + compaction.summary_tokens) as u64;
    text.push_str(&format!(
        " Raise this model's compaction trigger (its row on the agent's Model page) to at least \
         {} tokens (overhead + tail + summary) or load fewer skills and tools, then send a new \
         message.",
        grouped(needed)
    ));
    text
}

/// Agent operators (owner or administrator member) may change the agent's compaction settings.
fn agent_operator(access: &access::authority::LiveAccess) -> bool {
    access.relationship == access::Relationship::Owner
        || (access.agent_administrator && access.relationship == access::Relationship::Member)
}

/// The trigger an operator may approve after `trigger_overhead_exceeds_budget`: the measured
/// fixed overhead plus tail and summary, rounded up to the next 5,000 tokens for growth as
/// skills load. None when it would not fit the model limit or the setting's 1,000,000 cap.
fn trigger_remedy(report: &Value, compaction: &context_compaction::Config) -> Option<u64> {
    let field = |name: &str| report[name].as_u64();
    let overhead = field("instructions_json_bytes")?
        + field("schemas_json_bytes")?
        + field("framing_bytes").unwrap_or(0);
    let ratio = compaction
        .bytes_per_token
        .unwrap_or(compaction.characters_per_token as f64)
        .max(1.0);
    let needed = (overhead as f64 / ratio).ceil() as u64
        + (compaction.tail() + compaction.summary_tokens) as u64;
    let proposed = needed.div_ceil(5000) * 5000;
    let fits = (compaction.token_bytes(proposed as usize) as u64) < field("max_bytes")?;
    (fits && proposed <= 1_000_000).then_some(proposed)
}

/// Leave the agent's staff a message (the `staff_message_send` store) asking an operator to
/// approve a proposed trigger for `model`. One message per run; a repeat failure does not add
/// another.
async fn notify_trigger_operators<S: ScopedStorage>(
    store: &S,
    run: &Value,
    agent: &str,
    model: &str,
    (from, to): (usize, u64),
) -> Result<()> {
    let rid = run["id"].as_str().unwrap_or("");
    let sid = run["session_id"].as_str().unwrap_or("");
    let id = digest(&json!(["context_remedy", agent, rid]))[..24].to_owned();
    let key = format!("agent:{agent}:staff_message:{id}");
    if store.get(&key).await?.is_some() {
        return Ok(());
    }
    let message = format!(
        "A chat with this agent stopped with a context error: the compaction trigger of {model} \
         ({} tokens) is below the fixed instructions and tool overhead every model call resends. \
         An agent operator can approve raising it to {} tokens in the chat \
         (/app?session_id={sid}) or set it on the agent's Model page.",
        grouped(from as u64),
        grouped(to)
    );
    store
        .put(
            &key,
            &json!({"id":id,"revision":1,"status":"new","kind":"other","name":webagent_configuration::brand::name(),
                "email":"","phone":"","message":message,"session_id":sid,
                "visitor_id":run["requester_user_id"],"created_at":now(),"notes":[]}),
        )
        .await
}

/// Whether the current step (the items since the last user message) already called
/// `publish_tool`.
fn published_this_step(input: &Value, publish_tool: &str) -> bool {
    input.as_array().is_some_and(|input| {
        input
            .iter()
            .rev()
            .take_while(|item| {
                matches!(
                    item["type"].as_str(),
                    Some("function_call" | "function_call_output" | "reasoning")
                ) || item["role"] == "assistant"
            })
            .any(|item| item["type"] == "function_call" && item["name"] == publish_tool)
    })
}

#[cfg(test)]
mod assembly_failure_tests {
    use super::*;
    /// A publish in the current step suppresses the hint; one before the last user message
    /// (including an earlier hint) does not.
    #[test]
    fn only_a_publish_in_this_step_counts() {
        let call = |name: &str| json!({"type":"function_call","call_id":name,"name":name});
        let output = |id: &str| json!({"type":"function_call_output","call_id":id,"output":"{}"});
        let this_step = json!([{"role":"user","content":"go"}, call("publish"), output("publish"),
            call("host_admin")]);
        assert!(published_this_step(&this_step, "publish"));
        let earlier = json!([call("publish"), output("publish"),
            {"role":"user","content":"Milestone: x"}, call("host_admin")]);
        assert!(!published_this_step(&earlier, "publish"));
    }
    /// A summary that outlives its time limit is a temporary failure that sent no effect: a
    /// hard-limit fold queues a retry naming the limit instead of compacting for ever.
    #[test]
    fn a_timed_out_summary_queues_a_retry_naming_the_limit() {
        let error = summary_timed_out(600);
        let reason = "Context summary timed out after 600 s (summary_timeout_seconds)";
        assert_eq!(error.to_string(), reason);
        let mut run = json!({"failover_state": null});
        super::super::failure::model_failure(&mut run, &error).expect("retry state");
        assert_eq!(run["status"], "queued");
        assert!(run["error"].as_str().unwrap_or_default().ends_with(reason));
    }
    fn config() -> context_compaction::Config {
        serde_json::from_value(json!({"schema_version":1,"trigger_tokens":60000,
            "tail_tokens":2000,"summary_tokens":4000,"characters_per_token":4,
            "summary_reserve_bytes":16384,"max_source_bytes":262144,"max_summary_bytes":65536,
            "summary_prefix":"","active_summary_prefix":"","summary_prompt":""}))
        .expect("compaction config fixture")
    }
    #[test]
    fn trigger_below_overhead_lists_measured_sizes() {
        let report = json!({"instructions_json_bytes":139609,"schemas_json_bytes":101499,
            "framing_bytes":35,"history_json_bytes":193265,"max_bytes":991232});
        let text = assembly_failure_message(
            "trigger_overhead_exceeds_budget",
            "compaction_plan",
            &report,
            &config(),
        );
        for part in [
            "Context error: compaction_plan/trigger_overhead_exceeds_budget.",
            "compaction trigger (60,000 tokens, 240,000 bytes)",
            "Fixed overhead: 241,143 bytes (~60,286 tokens)",
            "instructions and skill guidance 139,609 bytes (~34,903 tokens)",
            "tool schemas 101,499 bytes (~25,375 tokens)",
            "History: 193,265 bytes (~48,317 tokens).",
            "Model limit: 991,232 bytes (~247,808 tokens).",
            "at least 66,286 tokens",
        ] {
            assert!(text.contains(part), "{part} missing from {text}");
        }
    }
    #[test]
    fn remedy_rounds_overhead_tail_and_summary_up_to_5000() {
        let report = json!({"instructions_json_bytes":139609,"schemas_json_bytes":101499,
            "framing_bytes":35,"max_bytes":991232});
        // 60,286 overhead + 2,000 tail + 4,000 summary = 66,286 -> 70,000.
        assert_eq!(trigger_remedy(&report, &config()), Some(70000));
        let mut small = report.clone();
        small["max_bytes"] = json!(280000);
        assert_eq!(trigger_remedy(&small, &config()), None);
        assert_eq!(trigger_remedy(&Value::Null, &config()), None);
    }
    #[test]
    fn missing_report_and_other_codes_stay_short() {
        let text = assembly_failure_message(
            "trigger_overhead_exceeds_budget",
            "compaction_plan",
            &Value::Null,
            &config(),
        );
        assert!(text.contains("(60,000 tokens, 240,000 bytes)"));
        assert!(!text.contains("Fixed overhead"));
        assert_eq!(
            assembly_failure_message(
                "no_safe_boundary",
                "compaction_plan",
                &Value::Null,
                &config()
            ),
            "Context error: compaction_plan/no_safe_boundary; review this run"
        );
    }
}

#[cfg(test)]
mod compaction_usage_tests {
    use super::*;

    /// Each compaction call's usage also counts under the model that ran it (D19).
    #[test]
    fn compaction_calls_count_under_the_model_that_ran_them() {
        let mut run = json!({"usage":{"latest":{"input_tokens":400,"output_tokens":40,
            "cached_input_tokens":100,"cost_usd":0.5}}});
        record_compaction_usage(&mut run, "flash", "deepseek-flash", "");
        record_compaction_usage(&mut run, "flash", "deepseek-flash", "");
        let row = &run["compaction_usage"]["flash"];
        assert_eq!(row["model"], "deepseek-flash");
        assert_eq!(row["calls"], 2);
        assert_eq!(row["input_tokens"], 800);
        assert_eq!(row["cached_input_tokens"], 200);
        assert_eq!(row["cache_write_tokens"], 0);
        assert_eq!(row["known_cost_usd"], 1.0);
        let public = crate::output::public_compaction_usage(&run);
        assert_eq!(public["flash"]["output_tokens"], 80);
        // A model with no roster entry (a legacy run) is kept under its name.
        record_compaction_usage(&mut run, "", "legacy-model", "");
        assert_eq!(run["compaction_usage"]["legacy-model"]["calls"], 1);
    }

    /// A summary written in several calls adds up their usage.
    #[test]
    fn chunked_usage_adds_up_successful_calls() {
        let responses = [
            json!({"usage":{"input_tokens":100,"output_tokens":10,"cost_usd":0.25}}),
            json!({"usage":{"input_tokens":50,"cost_usd":0.5,"model":"x",
                "input_tokens_details":{"cached_tokens":30}}}),
            json!({"usage":{"input_tokens_details":{"cached_tokens":12},"limits":{"updated":5}}}),
        ];
        let usage = summed_usage(responses.iter());
        assert_eq!(usage["input_tokens"], 150);
        assert_eq!(usage["output_tokens"], 10);
        assert_eq!(usage["cost_usd"], 0.75);
        assert_eq!(usage["input_tokens_details"]["cached_tokens"], 42);
        assert!(usage.get("model").is_none());
        assert!(usage.get("limits").is_none());
    }
}

#[cfg(test)]
mod task_gate_tests {
    use super::*;

    /// The gate counts only this step's list writes that have not run: in a serial step the
    /// calls before `call_index` ran; in a parallel batch, the items marked `done`.
    #[test]
    fn only_unrun_list_writes_count_as_made() {
        let calls = json!([
            {"name":"task_list_write","arguments":"{\"section\":{\"title\":\"First\"}}"},
            {"name":"file_read","arguments":"{}"},
            {"name":"task_list_write","arguments":"{\"section\":{\"title\":\"Second\"}}"}
        ]);
        let titles = |run: &Value| {
            unrun_list_writes(run)
                .iter()
                .map(|write| write["section"]["title"].as_str().unwrap_or("").to_owned())
                .collect::<Vec<_>>()
        };
        let serial = json!({"calls":calls,"call_index":1});
        assert_eq!(titles(&serial), ["Second"]);
        let batch = json!({"calls":calls,"call_index":0,
            "batch":[{"state":"done"},{"state":"requested"},{"state":"new"}]});
        assert_eq!(titles(&batch), ["Second"]);
        let fresh = json!({"calls":calls,"call_index":0});
        assert_eq!(titles(&fresh), ["First", "Second"]);
    }
}

#[cfg(test)]
mod history_journal_tests {
    use super::*;
    #[test]
    fn loaded_skill_text_in_history_is_found_until_compacted() {
        let result = |kind: &str, text: Option<&str>| {
            let mut output = json!({"status":"loaded","context_source":"live_skill_catalog",
                "ability_id":"files","kind":kind,"skill_id":"file_read"});
            if let Some(text) = text {
                output["text"] = json!(text);
            }
            json!({"type":"function_call_output","call_id":kind,
                "output":json!({"status":"success","output":output}).to_string()})
        };
        let call = |id: &str, name: &str| json!({"type":"function_call","call_id":id,"name":name});
        let input = json!([
            call("tool", "load_skill"),
            result("tool", Some("body")),
            call("selectable", "load_skill"),
            result("selectable", None)
        ]);
        let found = skills_in_history(&input);
        assert!(found.contains("tool:files:file_read"));
        // A summary keeps no text, so the skill is no longer in the history.
        assert!(!found.contains("selectable:files:file_read"));
        assert!(skills_in_history(&json!([])).is_empty());
        // Only load_skill results count, whatever another tool's output contains.
        let other = json!([call("tool", "file_read"), result("tool", Some("body"))]);
        assert!(skills_in_history(&other).is_empty());
    }
    #[test]
    fn call_note_is_dropped_before_a_fork_or_closing_message() {
        let mut input = vec![
            json!({"role":"user","content":"hi"}),
            json!({"type":"function_call_output","call_id":"a","output":"x"}),
            json!({"role":"system","content":"publish guidance"}),
        ];
        drop_call_note(&mut input);
        assert_eq!(input.len(), 2);
        // Nothing else is removed: a history ending in a result or user message stays.
        drop_call_note(&mut input);
        assert_eq!(input.len(), 2);
    }
    #[test]
    fn review_request_rides_on_the_newest_result_of_the_failed_tool() {
        let call = |id: &str, name: &str| json!({"type":"function_call","call_id":id,"name":name});
        let out = |id: &str| {
            json!({"type":"function_call_output","call_id":id,
                "output":json!({"status":"error","output":"boom"}).to_string()})
        };
        let mut run = json!({"input":[call("a","web_read"), out("a"), call("b","file_read"),
            out("b"), call("c","web_read"), out("c")]});
        assert!(attach_review_request(
            &mut run,
            "web_read",
            "call agent_review"
        ));
        let result = |index: usize| -> Value {
            serde_json::from_str(run["input"][index]["output"].as_str().unwrap()).unwrap()
        };
        assert_eq!(result(5)["review_request"], "call agent_review");
        assert_eq!(result(5)["output"], "boom");
        assert!(result(1).get("review_request").is_none());
        assert!(result(3).get("review_request").is_none());
        // No result of that tool: the caller falls back to a one-off note.
        assert!(!attach_review_request(
            &mut run,
            "shell",
            "call agent_review"
        ));
    }
    #[test]
    fn unresolved_history_calls_get_one_unknown_outcome_result_inside_their_turn() {
        let call = |id: &str| json!({"type":"function_call","call_id":id,"name":"file_write","arguments":"{}"});
        let output = |id: &str| json!({"type":"function_call_output","call_id":id,"output":"ok"});
        let mut input = vec![
            json!({"role":"user","content":"a"}),
            call("done"),
            output("done"),
            json!({"role":"user","content":"b"}),
            call("lost-1"),
            call("lost-2"),
            output("lost-2"),
            json!({"role":"user","content":"c"}),
        ];
        pair_unresolved_calls(&mut input);
        let types: Vec<_> = input
            .iter()
            .map(|i| {
                i["type"]
                    .as_str()
                    .or(i["role"].as_str())
                    .unwrap()
                    .to_owned()
            })
            .collect();
        assert_eq!(
            types,
            [
                "user",
                "function_call",
                "function_call_output",
                "user",
                "function_call",
                "function_call",
                "function_call_output",
                "function_call_output",
                "user"
            ]
        );
        assert_eq!(input[7]["call_id"], "lost-1");
        assert!(input[7]["output"]
            .as_str()
            .unwrap()
            .contains("outcome_unknown"));
        let once = input.clone();
        pair_unresolved_calls(&mut input);
        assert_eq!(input, once);
    }
    #[test]
    fn results_without_a_preceding_open_call_are_dropped() {
        let call = |id: &str| json!({"type":"function_call","call_id":id,"name":"file_read","arguments":"{}"});
        let output = |id: &str| json!({"type":"function_call_output","call_id":id,"output":"ok"});
        let mut input = vec![
            json!({"role":"user","content":"a"}),
            output("lost"),
            call("kept"),
            output("kept"),
            output("kept"),
            output("early"),
            call("early"),
        ];
        pair_unresolved_calls(&mut input);
        let ids: Vec<_> = input
            .iter()
            .filter_map(|item| Some((item["type"].as_str()?, item["call_id"].as_str()?)))
            .collect();
        assert_eq!(
            ids,
            [
                ("function_call", "kept"),
                ("function_call_output", "kept"),
                ("function_call", "early"),
                ("function_call_output", "early"),
            ]
        );
        assert!(input[4]["output"]
            .as_str()
            .unwrap()
            .contains("outcome_unknown"));
    }
}

/// The task gate for agents that never saved the Task Progress setting `task_gate`: on in
/// the app. Test fixtures switch it off because most runtime tests count model calls
/// exactly; a saved setting always wins.
pub static TASK_GATE_DEFAULT: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(true);

impl<
        S: ScopedStorage
            + ModelRecords
            + ToolJournal
            + ChatEffects
            + AdmissionEffects
            + NotificationEffects
            + UsageEffects
            + RunObservation
            + RunPresentation,
        C: config::SchemaCatalog,
        B: Catalog,
        A: super::actions::Actions<S> + Clone + PartialEq,
        H: ChatAuthority<S>,
        M: ModuleBindings<S>,
        X: AgentPolicy<S>
            + NativePolicy
            + CredentialBindings<S>
            + SkillSources<S>
            + PromptSlots<S>
            + MainGuidance<S>
            + ModelDiagnostics<S>
            + InstallationAccess<S>
            + ContextDiagnostics<S>
            + ProviderUsage
            + StartupPolicy<S>
            + FollowupQueue<S>
            + super::native::NativeDispatch<S, C, B, H::Binding>,
    > Runtime<S, C, B, A, H, M, X>
{
    pub fn append_tool(run: &mut Value, result: &Value) -> Result<()> {
        append_tool(run, result, X::apply_skill_selection)
    }
    // A read-only tool can be interrupted after the model call was journaled. Pair
    // that call with a content-free error result so any later context remains valid.
    // Writes retain the existing uncertainty/recovery behavior because their effects
    // cannot be inferred from a lost transport response.
    // Fixed reason codes only; raw worker errors stay private.
    pub fn record_tool_interruption(run: &mut Value, reason: &str) {
        let reason = match reason {
            "timeout" => "timeout",
            "cancelled" => "cancelled",
            "transport_error" => "transport_error",
            _ => "uncertain",
        };
        run["pending"]["interruption"] = json!({"reason":reason,"recorded_at":now()});
    }
    pub fn record_interrupted_tool(run: &mut Value, name: &str) -> Result<Option<Value>> {
        if A::is_read(name) {
            let result = json!({"status":"error",
            "output":"Read interrupted before a result was received; no data was returned."});
            Self::append_tool(run, &result)?;
            run["status"] = json!("failed");
            run["error"] = json!("Read tool interrupted");
            Ok(Some(result))
        } else {
            let reason = tools::failure::interruption_reason(&run["pending"]["failure"]);
            Self::record_tool_interruption(run, reason);
            run["uncertain"] = json!(true);
            run["status"] = json!("recovery");
            run["error"] = json!("Tool outcome unknown; review before continuing");
            Ok(None)
        }
    }
    /// Fold `summary` into the run's history and save the compacted run, or pause it when
    /// the summary is missing or invalid. True when the history was compacted, or when an
    /// oversize summary is to be retried (`retry`): the next pass plans the same fold and
    /// asks the summarizing model, with its own attempt in view, for a shorter one
    /// ([`summary_retry_input`]), at most [`SUMMARY_RETRIES`] times. An answer that is empty or
    /// still too long after that goes to block compaction, and a fold the history does not need is
    /// skipped; the run goes on in both cases.
    #[allow(clippy::too_many_arguments)]
    async fn apply_fold(
        app: &Self,
        run: &mut Value,
        plan: &context_compaction::Plan,
        retention_input: Option<&[Value]>,
        summary: Option<&str>,
        compaction_step: &str,
        selection: &provider::ProviderSelection,
        id: &str,
        fold_reason: &str,
        retry: bool,
    ) -> Result<bool> {
        let compacted = summary
            .ok_or_else(|| {
                context_assembly::Failure::new("summary_missing", "summary_validation").into()
            })
            .and_then(|summary| {
                context_compaction::apply_summary(
                    retention_input
                        .unwrap_or(run["input"].as_array().expect("run input is an array")),
                    plan,
                    summary,
                )
                .map_err(context_assembly::compaction_error)
            });
        let compacted = match compacted {
            Ok(compacted) => compacted,
            Err(error) => {
                if fold_reason == "context_limit" {
                    // The one emergency fold is still owed: its next attempt is that fold again.
                    run["context_limit_fold"] = json!(true);
                }
                if let Some(previous) = summary.filter(|_| retry) {
                    if note_summary_retry(run, plan, previous) {
                        compaction_result(
                            run,
                            compaction_step,
                            json!({"error": "Context summary too long; retrying it shorter"}),
                        );
                        app.save(run).await?;
                        return Ok(true);
                    }
                }
                run["summary_retry"] = Value::Null;
                let (code, stage) = context_assembly::failure_code(&error);
                if retry && matches!(code, "summary_missing" | "summary_length") {
                    compaction_result(
                        run,
                        compaction_step,
                        json!({"error": "Context summary empty or too long; asking in pieces"}),
                    );
                    run["compaction_takeover"] = json!(super::failure::TAKEOVER_PIECES);
                    app.save(run).await?;
                    return Ok(true);
                }
                run["status"] = json!("paused");
                run["error"] = json!(format!(
                    "{SUMMARY_REFUSED}: {stage}/{code}; review this run"
                ));
                let error = run["error"].as_str().unwrap_or_default().to_owned();
                compaction_result(run, compaction_step, json!({"error": error}));
                if let Some(report) = app.native.validation(app.store.records(), run, code, stage) {
                    run["latest_context_assembly"] = report;
                }
                let skipped = skip_optional_fold(run, fold_reason);
                app.save(run).await?;
                return Ok(skipped);
            }
        };
        // COMPACTION PERSISTENCE: Store::save_run below atomically saves run,
        // event and session checkpoint under its existing ownership fences.
        // Original interactions stay intact; continue reassembles before dispatch.
        compaction_result(run, compaction_step, json!({"summary": summary}));
        run["summary_retry"] = Value::Null;
        // Any fold done while the cache was lost is that loss's fold: no second one.
        if run["cache_lost"]["fold"] == true {
            run["cache_lost"]["fold"] = json!(false);
        }
        run["input"] = json!(compacted);
        Self::mark_fold_cache_loss(run, selection);
        run["tool_result_projection"]["rebase"] = json!(true);
        run["compactions"] = json!(run["compactions"].as_u64().unwrap_or(0) + 1);
        run["updated_at"] = json!(now());
        run["error"] = Value::Null;
        let segment_id = format!(
            "{}-{}",
            id,
            run["compactions"]
                .as_u64()
                .expect("run counters are numbers")
        );
        app.store
        .save_run_observed(
            run,
            "context_compacted",
            &json!({"run_id":id,"source_digest":plan.source_digest,
                "segment_id":segment_id,"source":plan.source,
                "dropped_items":plan.drop_until,"merge":plan.kind == context_compaction::PlanKind::Merge,
                "summary_bytes":summary.map_or(0,str::len)}),
        )
        .await?;
        Ok(true)
    }
    /// After a fold on a bridge that keeps no checkpoint session, the next call's harness
    /// session starts fresh: record the cache as lost (`fold`) so that call does the major
    /// reorder. The fold has just happened, so the loss asks for no second one.
    fn mark_fold_cache_loss(run: &mut Value, selection: &provider::ProviderSelection) {
        if run["cache_lost"].is_null()
            && super::cache_estimate::fold_loses_cache(
                selection.provider.is_bridge(),
                selection.provider.bridge_checkpoints(),
            )
        {
            run["cache_lost"] = json!({"reason":"fold","fold":false});
        }
    }
    /// Ask the System model for a published reply's status (flag and note) outside the run:
    /// never part of the run, its history or the reply. The status is recorded once, and
    /// never over a newer run's.
    fn start_closing_call(app: &Self, run: &Value, output: &[Value]) {
        let (app, run) = (app.clone(), run.clone());
        let reply = reply_messages(output);
        tokio::spawn(async move {
            let rid = run["id"].as_str().unwrap_or_default().to_owned();
            if let Err(error) = Self::closing_call(&app, &run, reply).await {
                eprintln!("Run status for run {rid} not recorded: {error:#}");
            }
        });
    }

    async fn closing_call(app: &Self, run: &Value, reply: Vec<Value>) -> Result<()> {
        // The whole status call has a deadline; a hung, failed or unusable call still records a
        // status, so the session list's pending note always clears.
        // Shorter in tests, which wait for it.
        const DEADLINE: std::time::Duration =
            std::time::Duration::from_secs(if cfg!(feature = "test-support") {
                5
            } else {
                60
            });
        // Kept outside the deadline: a call the model answered was used even when the step then
        // times out or fails.
        let mut served = Vec::new();
        let asked = tokio::time::timeout(
            DEADLINE,
            Self::ask_status(app, run, reply, StatusAsk::Full, &mut served),
        )
        .await;
        let failed = |error: String| vec![json!({"type":"closing_status","error":error})];
        let (status, rows) = match asked {
            Ok(Ok(Some(found))) => found,
            Ok(Ok(None)) => (
                Self::unavailable_status(app, run).await,
                failed("no status".into()),
            ),
            Ok(Err(error)) => (
                Self::unavailable_status(app, run).await,
                failed(format!("{error:#}")),
            ),
            Err(_) => (
                Self::unavailable_status(app, run).await,
                failed(format!("timed out after {}s", DEADLINE.as_secs())),
            ),
        };
        Self::record_closing(app, run, status, rows, &served).await
    }

    /// A status task cut off by a loop restart left `run` pending: record the status the run
    /// gets when the call cannot answer (the code-decided flag, or the fallback), through the
    /// same record-once save, so the chat's pending note clears. Nothing re-asks the model.
    pub(crate) async fn finish_cut_off_closing(app: &Self, run: &Value) -> Result<()> {
        let status = Self::unavailable_status(app, run).await;
        let rows = vec![
            json!({"type":"closing_status","error":"loop restarted before the status was recorded"}),
        ];
        Self::record_closing(app, run, status, rows, &[]).await
    }

    /// Record a status on the finished run, once: a run no longer `completed`, or with a status
    /// already, keeps what it has, so a late or repeated caller writes nothing.
    async fn record_closing(
        app: &Self,
        run: &Value,
        mut status: Value,
        rows: Vec<Value>,
        served: &[StatusCall],
    ) -> Result<()> {
        let rid = run["id"].as_str().unwrap_or_default().to_owned();
        let settings: gate_controls::AgentClosing =
            serde_json::from_value(run["closing_settings"].clone()).unwrap_or_default();
        if settings.require_notification
            && status["notification"]
                .as_str()
                .map_or(true, |note| note.trim().is_empty())
        {
            status["notification"] = json!(NOTE_UNAVAILABLE);
        }
        task_left_flag(run, &mut status);
        let mut current = app.run(&rid).await?;
        if current["status"] != "completed" || !current["closing"].is_null() {
            return Ok(());
        }
        Self::record_status_calls(&mut current, served);
        current["closing"] = status;
        current["closing_late"] = json!(true);
        if let Some(object) = current.as_object_mut() {
            object.remove("closing_pending");
        }
        let turn = model_turn(&current);
        for (index, row) in rows.into_iter().enumerate() {
            compaction_activity(
                &mut current,
                format!("closing:status:{turn}:late:{}", index + 1),
                row,
            );
        }
        app.store
            .save_run(&mut current, "closing_status", &json!({"run_id":rid}))
            .await
    }

    /// The status call of [`Self::closing_call`] without recording it: the status, its
    /// activity rows, or `None` when the run may no
    /// longer call a model. The System model answers from the user's request and the final
    /// reply in its own session. A failed call follows the run's backup policy on the System
    /// model's pinned plan (same-model retries, then its Models-page backups) without pausing
    /// the run; an invalid answer is asked again up to `closer.attempts` times. The turn-end
    /// flag check asks only for the flag ([`StatusAsk::FlagOnly`]). Every answered call is added
    /// to `served` as it arrives, so its usage survives a later failure or a dropped step.
    async fn ask_status(
        app: &Self,
        run: &Value,
        reply: Vec<Value>,
        ask: StatusAsk,
        served: &mut Vec<StatusCall>,
    ) -> Result<Option<(Value, Vec<Value>)>> {
        use webagent_models::model_selection::{FailoverState, FailureKind, NextAction};
        let mut config = gate_registry::closing_config()?;
        let mut settings: gate_controls::AgentClosing =
            serde_json::from_value(run["closing_settings"].clone()).unwrap_or_default();
        if ask == StatusAsk::FlagOnly {
            settings.require_flag = true;
            settings.require_notification = false;
            config.suggestions.max = 0;
        }
        let mut prompt = gate_controls::closer_prompt().unwrap_or_default();
        // Task work left after the last turn-end nudge is named, so the flag says so.
        if let Some(left) = run["task_left"].as_str() {
            prompt = format!("{prompt}\n\n{left}");
        }
        let sid = run["session_id"].as_str().unwrap_or_default();
        // The latest user turn's text; a user item holds plain text or input parts.
        let latest_request = |input: &[Value]| -> String {
            input
                .iter()
                .rev()
                .find(|item| item["role"] == "user")
                .map(|item| match &item["content"] {
                    Value::String(text) => text.clone(),
                    parts => parts
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|part| part["text"].as_str())
                        .collect::<Vec<_>>()
                        .join("\n"),
                })
                .unwrap_or_default()
        };
        // The message that started the run, saved at admission; hydrated input may hold other
        // user-role items (saved notes) after it, so it is only the fallback.
        let request = run["request_text"]
            .as_str()
            .filter(|text| !text.trim().is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| latest_request(run["input"].as_array().map_or(&[], Vec::as_slice)));
        let text = engine_output::text(&reply);
        let base = vec![json!({"role":"user","content":format!(
            "The user's request:\n{request}\n\nThe agent's final reply:\n{text}")})];
        let mut rows = Vec::new();
        // A run without a pinned Run status plan falls back at once.
        // Each half (flag, note) keeps its latest valid answer across retries.
        let (mut kept_flag, mut kept_note) = (None::<String>, None::<String>);
        // Suggestions are optional: the latest answer that gives any keeps them.
        let mut kept_suggestions: Vec<String> = Vec::new();
        let dispatch =
            match role_dispatch_run(run, webagent_models::model_selection::ModelRole::RunStatus) {
                Ok(found) if app.run_model_authorized(&found).await => Some(found),
                Ok(_) => {
                    rows.push(json!({"type":"closing_status","error":"model not authorized"}));
                    None
                }
                Err(error) => {
                    rows.push(json!({"type":"closing_status","error":error.to_string()}));
                    None
                }
            };
        if let Some(mut system_run) = dispatch {
            let plan: webagent_models::model_selection::SelectionPlan =
                serde_json::from_value(system_run["selection_plan"].clone())?;
            let policy = plan.policy();
            let mut state: FailoverState =
                serde_json::from_value(system_run["failover_state"].clone())?;
            let instructions = provider::Provider::instructions_for_snapshot(
                provider::DEFAULT_INSTRUCTIONS,
                crate::ports::AgentMetadata::root(app.store.records()),
                app.abilities.source_root(),
            )?;
            // Its own session: the chat's harness session is never touched. A folder name on a
            // bridge computer, so it has no `:`.
            let session = format!("{sid}-closing");
            let answers = u64::from(config.closer.attempts);
            let (mut invalid, mut call) = (0u64, 0u64);
            let mut error: Option<String> = None;
            loop {
                call += 1;
                let selection = provider::ProviderSelection::parse(
                    &system_run["provider_selection"],
                    X::default_model(),
                )?;
                let mut input = base.clone();
                input.push(
                    json!({"role":"user","content":gate_controls::closer_message(
                    &prompt, &config, &settings, error.as_deref())}),
                );
                let cancel = CancellationToken::new();
                let ratio = bytes_per_token(&system_run, &selection).unwrap_or(4.0);
                let prompt_tokens = (serde_json::to_vec(&input)
                    .map(|body| body.len())
                    .unwrap_or(0) as f64
                    / ratio)
                    .ceil() as usize;
                let cap = output_allowance(&selection, prompt_tokens, 64_000);
                let response = async {
                    let prepared = crate::provider::CallDraft::new(
                        &selection,
                        input,
                        Vec::new(),
                        &session,
                        &instructions,
                    )
                    .with_fresh_history()
                    .with_output_cap(Some(cap))
                    .prepare(
                        crate::ports::AgentMetadata::root(app.store.records()),
                        &cancel,
                    )
                    .await?;
                    let tokens = app.tokens_for(&selection, &system_run).await?;
                    let ready = prepared
                        .bind_credentials(&tokens, &cancel)?
                        .with_response_start(response_start(&system_run));
                    let (sender, mut receiver) = tokio::sync::mpsc::channel::<String>(32);
                    let drain =
                        tokio::spawn(async move { while receiver.recv().await.is_some() {} });
                    let response = app.provider.dispatch(ready, sender, cancel.clone()).await;
                    let _ = drain.await;
                    response
                }
                .await;
                let mut row = json!({"type":"closing_status","attempt":call,
                    "model":selection.model,"system":true});
                match response {
                    Ok(response) => {
                        let output = response["output"].as_array().cloned().unwrap_or_default();
                        let mut wrong = Vec::new();
                        if output.iter().any(|item| item["type"] == "function_call") {
                            wrong.push("a tool was called instead of answering".to_owned());
                        } else {
                            let answer = engine_output::text(&output);
                            let suggestions = gate_controls::read_suggestions(&answer, &config);
                            if !suggestions.is_empty() {
                                kept_suggestions = suggestions;
                            }
                            let (flag, note) = gate_controls::read_closer(&answer, &config);
                            match flag {
                                Ok(flag) => kept_flag = Some(flag),
                                Err(e) if settings.require_flag && kept_flag.is_none() => {
                                    wrong.push(e)
                                }
                                Err(_) => {}
                            }
                            match note {
                                Ok(note) => kept_note = Some(note),
                                Err(e) if settings.require_notification && kept_note.is_none() => {
                                    wrong.push(e)
                                }
                                Err(_) => {}
                            }
                        }
                        let candidate = &plan.candidates[state.candidate_index];
                        served.push(StatusCall {
                            response,
                            entry_id: candidate.entry_id.clone(),
                            model: candidate.upstream_model.clone(),
                            connection_owner_id: candidate.connection_owner_id.clone(),
                        });
                        row["flag"] = json!(kept_flag);
                        row["notification"] = json!(kept_note);
                        if wrong.is_empty() {
                            rows.push(row);
                            break;
                        }
                        let found = wrong.join("; ");
                        row["error"] = json!(found);
                        rows.push(row);
                        // Every retry still asks for both lines.
                        error = Some(found);
                        invalid += 1;
                        if invalid >= answers {
                            break;
                        }
                    }
                    Err(failure) => {
                        row["error"] = json!(failure.to_string());
                        let typed = failure.downcast_ref::<provider::ProviderFailure>();
                        let kind = typed.map_or(FailureKind::Protocol, |typed| typed.kind);
                        // The status call has no effects, so a cut-off answer may be asked
                        // again: `response_started` stays false.
                        let action = state.failed(&plan, kind, &policy);
                        row["next"] = json!(format!("{action:?}"));
                        rows.push(row);
                        match action {
                            NextAction::Retry => {
                                let wait = policy.delay(
                                    state.retries,
                                    typed.and_then(|typed| typed.retry_after),
                                    now(),
                                );
                                tokio::time::sleep(std::time::Duration::from_secs(wait)).await;
                            }
                            NextAction::Backup => {
                                let next = &plan.candidates[state.candidate_index];
                                system_run["provider_selection"] = provider::ProviderSelection {
                                    provider: next.transport.provider_id(),
                                    model: next.upstream_model.clone(),
                                }
                                .value();
                                system_run["failover_state"] = serde_json::to_value(&state)?;
                            }
                            NextAction::Terminal => break,
                        }
                    }
                }
            }
        }
        let mut status = gate_controls::fallback_status(&config, &settings);
        if settings.require_flag {
            if let Some(flag) = kept_flag {
                status["flag"] = json!(flag);
                status["fallback"] = json!(false);
            }
        } else if kept_note.is_some() {
            status["fallback"] = json!(false);
        }
        if settings.require_notification {
            // A note that never came stays empty.
            if let Some(note) = kept_note {
                status["notification"] = json!(note);
            }
        }
        if !kept_suggestions.is_empty() {
            status["suggestions"] = json!(kept_suggestions);
        }
        if status["fallback"] == true {
            rows.push(json!({"type":"closing_status","fallback":true}));
        }
        // The flag check wants the model's own flag; its caller settled the code signals first.
        if ask == StatusAsk::FlagOnly {
            return Ok(Some((status, rows)));
        }
        // The model's own flag, kept before code may replace it: push notifications tell a
        // question or a finished run apart by it (docs/push-notifications-implementation.md, check 10).
        if status["fallback"] != true {
            if let Some(flag) = status["flag"].as_str() {
                status["model_flag"] = json!(flag);
            }
        }
        // The code-decided flag always wins over the model's.
        if let Some(flag) = Self::code_flag(app, run).await {
            status["flag"] = json!(flag);
            status["fallback"] = json!(false);
            status["code_flag"] = json!(true);
        }
        task_left_flag(run, &mut status);
        offer_continue(run, &mut status);
        Ok(Some((status, rows)))
    }

    /// Count the answered Run status calls in the run's usage, and under the model that served
    /// each (`status_usage`).
    fn record_status_calls(run: &mut Value, served: &[StatusCall]) {
        for call in served {
            X::record_usage(run, &call.response);
            crate::usage_ledger::record_status_share(
                run,
                &call.entry_id,
                &call.model,
                &call.connection_owner_id,
            );
        }
    }

    /// The status saved when the Run status call times out, fails or gives nothing: the
    /// code-decided flag, else the configured fallback flag (`unflagged`).
    async fn unavailable_status(app: &Self, run: &Value) -> Value {
        let settings: gate_controls::AgentClosing =
            serde_json::from_value(run["closing_settings"].clone()).unwrap_or_default();
        let mut status = match gate_registry::closing_config() {
            Ok(config) => gate_controls::fallback_status(&config, &settings),
            Err(_) => json!({"flag":"unflagged","fallback":true}),
        };
        if let Some(flag) = Self::code_flag(app, run).await {
            status["flag"] = json!(flag);
            status["fallback"] = json!(false);
            status["code_flag"] = json!(true);
        }
        offer_continue(run, &mut status);
        status
    }

    /// The flag code can decide from the run alone: an unanswered choice or form panel, or a
    /// closed app the browser needs, is `needs_input`, unfinished background work is `waiting`, task steps left are
    /// `incomplete`; otherwise `None` and the Run status model's flag stands.
    async fn code_flag(app: &Self, run: &Value) -> Option<&'static str> {
        if open_panel(run) || app_left(run) || published(run)["flag"] == "needs_input" {
            return Some("needs_input");
        }
        let sid = run["session_id"].as_str().unwrap_or_default();
        if let Ok(tasks) = app.store.background_scan(Some(sid)).await {
            if tasks.iter().any(|task| !super::background::finished(task)) {
                return Some("waiting");
            }
        }
        run["task_left"].is_string().then_some("incomplete")
    }

    /// Issue Reporting (docs/issue-reporting.md): file the friction noted on `run` since the
    /// last flush, with stale builds noted since (`improvement_pending:<sid>`), in
    /// the issue tracker (`db/issues.db`) when the ability is on for the agent
    /// (`improvement_settings`, set each step) and the user is an administrator
    /// (`task_admin`). Bookkeeping: a failed read or write is dropped, never fatal.
    async fn improvement_flush(app: &Self, run: &mut Value, sid: &str) {
        use webagent_improvement_reports as reports;
        let events = std::mem::take(&mut run["improvement_events"]);
        // Stale builds noted by their background notices (background.rs).
        // Intentional: the keys are taken before the ability check below, so builds noted
        // while Issue Reporting is off (or for a non-administrator) are dropped, never filed
        // later (docs/issue-reporting.md).
        let pending = reports::pending_key(sid);
        let builds = match app.store.get(&pending).await {
            Ok(Some(keys)) if keys.as_array().is_some_and(|keys| !keys.is_empty()) => {
                let _ = app.store.put(&pending, &json!([])).await;
                keys
            }
            _ => json!([]),
        };
        let settings = reports::Settings::from_value(&run["improvement_settings"]);
        if run["task_admin"] != true || !settings.enabled {
            return;
        }
        let events = events.as_array().map(Vec::as_slice).unwrap_or(&[]);
        let hits = reports::hits(events, &builds, &settings);
        let Some(root) = app.store.state_root() else {
            return;
        };
        if hits.is_empty() {
            return;
        }
        let Ok(tracker) = webagent_issue_reporting::Issues::open(root).await else {
            return;
        };
        let user = run["requester_user_id"].as_str().unwrap_or("");
        let run_id = run["id"].as_str().unwrap_or("");
        for hit in &hits {
            // Pointers only: an investigator opens the run and call through the chat's own
            // permissions; nothing of the conversation is copied (docs/issue-reporting.md).
            let mut meta = match &hit.meta {
                Value::Object(map) => map.clone(),
                _ => serde_json::Map::new(),
            };
            if !run_id.is_empty() {
                meta.insert("run_id".into(), json!(run_id));
            }
            if let Some(call) = &hit.call {
                meta.insert("call_id".into(), json!(call));
            }
            let found = webagent_issue_reporting::Detected {
                source: "a tool result",
                feature: webagent_issue_reporting::DETECTED_FEATURE,
                kind: "friction",
                priority: hit.priority,
                place: &hit.key,
                cause: &hit.cause,
                evidence: &hit.evidence,
                meta: &Value::Object(meta),
                open: match hit.open {
                    webagent_improvement_reports::Open::AtOnce => {
                        webagent_issue_reporting::Open::AtOnce
                    }
                    webagent_improvement_reports::Open::Friction => {
                        webagent_issue_reporting::Open::FRICTION
                    }
                    webagent_improvement_reports::Open::AcrossChats => {
                        webagent_issue_reporting::Open::ACROSS_CHATS
                    }
                },
                sighting: "",
            };
            let _ = tracker.file_detected(&found, sid, user).await;
        }
    }

    /// The flag check the turn-end task check would need for this reply
    /// ([`Self::task_turn_end_tasks`]), made before the loop's lock is taken for the reply:
    /// other chats go on while the models answer. Made only where the locked part would use
    /// the answer; it repeats every condition and uses the answer only if they still hold. Ends
    /// with the run's cancel and after [`EARLY_FLAG_DEADLINE`]; no answer costs one reminder.
    async fn early_flag(
        app: &Self,
        id: &str,
        generation: &str,
        cancel: &CancellationToken,
        settings: &Value,
        response: &Value,
    ) -> EarlyFlag {
        let mut early = EarlyFlag::default();
        let asked = async {
            let mut run = app.run(id).await?;
            if run["generation"] != generation
                || status(&run) != "running"
                || run["task_off"] == true
                || open_panel(&run)
                || app_left(&run)
                || app.shutoff().await?
                || !app.run_model_authorized(&run).await
            {
                return Ok::<_, anyhow::Error>(());
            }
            let output = response["output"].as_array().cloned().unwrap_or_default();
            let output = reply_trailer(&run, &output)?.unwrap_or(output);
            if !engine_output::tool_calls(&output, crate::tool_output::CONTROL_NAME).is_empty()
                || engine_output::text(&output).trim().is_empty()
                || !closing_enabled(&run, &app.current_workflow_policy().await?)?
            {
                return Ok(());
            }
            let (sid, _, _) =
                webagent_context::assets::identity(&run, app.store.current_user_id())?;
            let tasks = app.store.background_scan(Some(&sid)).await?;
            if tasks.iter().any(|task| !super::background::finished(task)) {
                return Ok(());
            }
            run["task_left"] = Value::Null;
            let left = Self::tasks_left(app, &run, &sid, settings).await?;
            if left.is_some_and(|left| left.used < left.of) {
                Self::blocker_flag(app, &run, &output, &mut early).await;
            }
            Ok(())
        };
        let ended = tokio::select! {
            biased;
            () = cancel.cancelled() => Ok(Ok(())),
            asked = tokio::time::timeout(EARLY_FLAG_DEADLINE, asked) => asked,
        };
        match ended {
            Ok(Ok(())) => {}
            Ok(Err(error)) => tracing::warn!(run_id=%id, "Turn-end flag check failed: {error:#}"),
            Err(_) => tracing::warn!(run_id=%id, "Turn-end flag check timed out"),
        }
        early
    }

    /// The task work a reply would leave undone and the reminders used; `None` when nothing is
    /// left or the check is off.
    async fn tasks_left(
        app: &Self,
        run: &Value,
        sid: &str,
        settings: &Value,
    ) -> Result<Option<TasksLeft>> {
        let number = |value: &Value, default: u64| {
            value
                .as_u64()
                .or_else(|| value.as_str().and_then(|text| text.parse().ok()))
                .unwrap_or(default)
        };
        let of = number(&settings["turn_end_nudges"], 2);
        let after = number(&settings["steps_after_calls"], 3);
        let used = run["task_nudges"].as_u64().unwrap_or(0);
        let worked = after > 0 && run["task_work_calls"].as_u64().unwrap_or(0) >= after;
        if of == 0 {
            return Ok(None);
        }
        let left =
            Box::pin(
                app.native
                    .session_tasks_left(app.store.records(), sid, worked, used + 1, of),
            )
            .await?;
        Ok(left.map(|(nudge, left)| TasksLeft {
            nudge,
            left,
            used,
            of,
        }))
    }

    /// The turn-end check: detected friction is filed first, then the task list's check (see
    /// [`Self::task_turn_end_tasks`]) and the unreleased-broker-work reminder.
    async fn task_turn_end(
        app: &Self,
        run: &mut Value,
        sid: &str,
        settings: &Value,
        early: EarlyFlag,
        output: &[Value],
    ) -> Result<bool> {
        Box::pin(Self::improvement_flush(app, run, sid)).await;
        // Task Progress off on the Abilities page: no task list check.
        if run["task_off"] != true
            && Box::pin(Self::task_turn_end_tasks(app, run, sid, settings, early)).await?
        {
            return Ok(true);
        }
        // Broker work this run edited and did not release gets one reminder, even when the
        // reply asks the user: asking to release a requested change is the failure it targets.
        // An unanswered form is the exception: the draft waits on the user's answer.
        let asking = open_panel(run);
        if let Some(nudge) = (!asking)
            .then(|| super::build_tasks::draft_nudge(run))
            .flatten()
        {
            run["task_nudge"] = json!(nudge);
            return Ok(true);
        }
        // A tool error or retry this run gets one reminder to file its cause (docs/issue-reporting.md).
        if let Some(mut nudge) = super::build_tasks::issue_nudge(run) {
            // After a form the form stays the question: file, one short line, end.
            if asking {
                nudge.push_str(
                    " Your form is still waiting for the user: file the issue, add one short \
                     line, then end your turn without restating the form.",
                );
            }
            run["task_nudge"] = json!(nudge);
            return Ok(true);
        }
        // A reply that asks the user without a form gets one reminder per turn; never a block.
        if !asking && run["form_hint"] != true {
            let plan = app
                .session_mode_for(
                    sid,
                    run["requester_user_id"]
                        .as_str()
                        .unwrap_or(app.store.current_user_id()),
                )
                .await
                .is_ok_and(|mode| mode["execution_mode"] == "plan");
            if let Some(nudge) = form_hint(&reply_text(output), plan) {
                run["form_hint"] = json!(true);
                run["task_nudge"] = json!(nudge);
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// The turn-end task check (docs/task-progress.md): whether a final reply that would leave
    /// task work undone gets a nudge (`true`: the run continues) instead of ending the turn.
    /// Work is left when an open section has steps not finished, or, after the Task Progress
    /// setting `steps_after_calls` tool calls of work, an open section has no steps. Code
    /// settles the blockers it can see: an unanswered choice or form panel, or background work
    /// still running, ends the turn. Otherwise `early` holds the flag check's answer
    /// ([`Self::early_flag`]), asked before the loop's lock was taken, and a blocker the run
    /// bears out ([`blocker_holds`]) ends the turn; nothing is asked here. The full status
    /// (note and suggestions) is asked once, after publication, for the reply that really ends
    /// the run. After `turn_end_nudges` nudges the turn ends and `task_left` names the work for
    /// that status.
    async fn task_turn_end_tasks(
        app: &Self,
        run: &mut Value,
        sid: &str,
        settings: &Value,
        early: EarlyFlag,
    ) -> Result<bool> {
        run["task_left"] = Value::Null;
        let Some(TasksLeft {
            nudge,
            left,
            used,
            of,
        }) = Self::tasks_left(app, run, sid, settings).await?
        else {
            return Ok(false);
        };
        if used < of {
            let source = json!({"run_id":run["id"]});
            let needs_input = || {
                app.native.steward_event(
                    app.store.records(),
                    sid,
                    "turn_needs_input",
                    source.clone(),
                );
            };
            // A panel the user has not answered yet waits on them, and so does a closed app.
            if open_panel(run) || app_left(run) {
                needs_input();
                return Ok(false);
            }
            let tasks = app.store.background_scan(Some(sid)).await?;
            if tasks.iter().any(|task| !super::background::finished(task)) {
                return Ok(false);
            }
            let turn = model_turn(run);
            for (index, row) in early.rows.into_iter().enumerate() {
                let key = format!("closing:status:{turn}:early:{}", index + 1);
                compaction_activity(run, key, row);
            }
            let failures = run["task_failures"].as_u64().unwrap_or(0);
            if let Some(flag) = early.flag.filter(|flag| blocker_holds(flag, failures)) {
                if flag == "needs_input" {
                    needs_input();
                }
                return Ok(false);
            }
            run["task_nudges"] = json!(used + 1);
            run["task_nudge"] = json!(nudge);
            return Ok(true);
        }
        // The status call after publication applies `task_left_flag` from this.
        run["task_left"] = json!(left);
        Ok(false)
    }

    /// The flag check before a reminder: which status the reply in `output` claims, asked of the
    /// Decision default model (`turn_flag.rs`), else, when it is unset or gives no sure answer,
    /// of the Run status model as a flag-only status call. `None` when neither answers in time.
    /// The activity rows of the checks and the answered Run status calls join `early`.
    async fn blocker_flag(app: &Self, run: &Value, output: &[Value], early: &mut EarlyFlag) {
        const DEADLINE: std::time::Duration = std::time::Duration::from_secs(30);
        let reply = reply_messages(output);
        match app.decision_flag(run, &engine_output::text(&reply)).await {
            Ok(Some(answer)) => {
                early.rows.push(
                    json!({"type":"closing_status","system":true,"model":answer.model,
                    "flag":answer.flag,"confidence":answer.confidence}),
                );
                early.flag = Some(answer.flag);
                return;
            }
            Ok(None) => {}
            Err(error) => early
                .rows
                .push(json!({"type":"closing_status","error":format!("{error:#}")})),
        }
        let asked = tokio::time::timeout(
            DEADLINE,
            Self::ask_status(app, run, reply, StatusAsk::FlagOnly, &mut early.served),
        )
        .await;
        match asked {
            Ok(Ok(Some((status, found)))) => {
                early.rows.extend(found);
                if status["fallback"] != true {
                    early.flag = status["flag"].as_str().map(str::to_owned);
                }
            }
            Ok(Ok(None)) => {}
            Ok(Err(error)) => early
                .rows
                .push(json!({"type":"closing_status","error":format!("{error:#}")})),
            Err(_) => early.rows.push(json!({"type":"closing_status",
                "error":format!("timed out after {}s", DEADLINE.as_secs())})),
        }
    }

    /// Start a background summary for `fold` beside the main call. While its cache is warm
    /// and its row allows it (D14), the running model summarizes itself: the summary copies
    /// the running request and adds its message, so the provider reuses its cached prefix; a
    /// bridge answers it from a fork of the chat's harness session. Every other summary (a
    /// cold cache, a model that cannot fork, a request that would not fit, forks that keep
    /// failing, a failed self-summary) is the Compaction model's. A summary that cannot be
    /// prepared is skipped: the ceiling still folds.
    #[allow(clippy::too_many_arguments)]
    async fn start_background_compaction(
        app: &Self,
        run: &mut Value,
        fold: BackgroundFold,
        request: BackgroundRequest<'_>,
        config: &context_compaction::Config,
        workflow_policy: &workflow::Policy,
        cancel: &CancellationToken,
    ) -> Result<()> {
        let BackgroundFold {
            plan,
            message,
            reason,
            focus,
        } = fold;
        // On a bridge, after `fork_attempts` failed forks in a row the next summary goes to
        // Compaction instead of another fork.
        let forks_exhausted =
            request.selection.provider.is_bridge() && request.fork_failures >= config.fork_attempts;
        let same_model = request.self_summary
            && !forks_exhausted
            && request.envelope_bytes + message.len() + config.token_bytes(config.summary_tokens)
                <= request.ceiling;
        let (selection, input, tools, instructions, effort, token_run, entry_id) = if same_model {
            let mut input = request.input.to_vec();
            // The call's own note ends the request; the summary prompt replaces it, so a
            // bridge fork sees the same history its session recorded.
            drop_call_note(&mut input);
            // The history stays exactly as the chat sent it (a changed prefix loses the provider's
            // cache and a bridge refuses to fork it); the request says what to leave out instead.
            input.push(json!({"role":"user","content":format!(
                "{message}\n\nDo not copy loaded skill texts, Main Notes updates or execution mode \
                 guidance into the summary: they are restored after compaction."
            )}));
            // A self-summary keeps the chat's current effort so the cache matches (D13).
            (
                request.selection.clone(),
                input,
                request.schemas.to_vec(),
                request.instructions.to_owned(),
                request.effort.map(str::to_owned),
                summary_view(run.clone()),
                request.entry_id.to_owned(),
            )
        } else {
            // A whole-session summary one call cannot hold goes to chunks (see
            // `start_chunked_whole`); any other summary that does not fit is skipped and the
            // fold at the ceiling summarizes it in blocks.
            macro_rules! chunked {
                () => {
                    Self::start_chunked_whole(
                        app,
                        run,
                        plan.clone(),
                        reason,
                        focus.clone(),
                        request.sid,
                        config,
                        workflow_policy,
                        cancel,
                    )
                    .await
                };
            }
            // Without a usable Compaction model the running model writes the summary.
            let compaction = match CompactionCall::of(run, X::default_model()) {
                Ok(compaction) => compaction,
                Err(_) if plan.whole => return chunked!(),
                Err(_) => match CompactionCall::of_or_running(run, X::default_model()) {
                    Ok(running) => running,
                    Err(_) => return Ok(()),
                },
            };
            let selection = compaction.selection;
            let summary_source = app.dedup_summary_source(run, &plan.source).await?;
            let instructions = provider::Provider::instructions_for_snapshot(
                provider::DEFAULT_INSTRUCTIONS,
                crate::ports::AgentMetadata::root(app.store.records()),
                app.abilities.source_root(),
            )?;
            let context = config::Config::<C>::read(&app.runtime_path)?.context;
            // The Compaction prompt carries the source, so keep it inside that model's window.
            let ceiling = super::block_compaction::summary_ceiling(
                &context,
                &selection,
                config,
                workflow_policy.max_context_bytes,
            )?;
            let budget = super::block_compaction::prompt_budget(
                ceiling,
                instructions.len(),
                &selection,
                config,
            );
            let render = |config: &context_compaction::Config| {
                config
                    .prompt_for(&plan, &summary_source)
                    .or_else(|_| config.prompt_for(&plan, &plan.source))
                    .map(|prompt| speakers::keep_names(prompt, plan.summarized(&plan.source)))
            };
            let prompt = match render(config) {
                Ok(prompt) => {
                    if prompt.len() <= budget {
                        prompt
                    } else if plan.whole {
                        return chunked!();
                    } else {
                        // Tool outputs stay whole: history that outgrows the Compaction model's
                        // window is left to the fold at the ceiling, which summarizes it in
                        // blocks.
                        return Ok(());
                    }
                }
                Err(_) if plan.whole => return chunked!(),
                Err(_) => return Ok(()),
            };
            let prompt = background_compaction::with_focus(prompt, focus.as_deref());
            let input = vec![json!({"role":"user","content":prompt})];
            if validate_system_summary_input(&context, &selection, &input, &instructions, ceiling)
                .is_err()
            {
                if plan.whole {
                    return chunked!();
                }
                return Ok(());
            }
            (
                selection,
                input,
                Vec::new(),
                instructions,
                compaction.effort,
                compaction.run,
                compaction.entry_id,
            )
        };
        if !app.run_model_authorized(&token_run).await {
            return Ok(());
        }
        let summarizer = if same_model { "self" } else { "compaction" };
        let bridge_fork = same_model && selection.provider.is_bridge();
        let step = format!(
            "compaction:{}:{}",
            run["compactions"].as_u64().unwrap_or(0) + 1,
            uuid::Uuid::new_v4()
        );
        let input_bytes: usize = input
            .iter()
            .map(|item| item["content"].as_str().map_or(0, str::len))
            .sum();
        compaction_activity(
            run,
            format!("{step}:call"),
            json!({"type":"compaction_call","model":selection.model,"input_bytes":input_bytes,
                "reason":reason,"focus":focus,"mode":"background","summarizer":summarizer,
                "fork":bridge_fork}),
        );
        app.save(run).await?;
        let sid = request.sid.to_owned();
        let fold_id = background_compaction::of_run(run, &sid, app.store.current_user_id());
        let mut job = json!({"state":"running","session_id":sid,"plan":plan,"step":step,"summarizer":summarizer,
            "fork":bridge_fork,"fork_failures":request.fork_failures,
            "reason":reason,"model":selection.model,"entry_id":entry_id,
            "catalog":crate::usage_ledger::catalog_entry(&token_run, &entry_id),
            "connection_owner_id":crate::usage_ledger::connection_owner(&token_run, &entry_id)});
        app.store
            .put(&background_compaction::key(&fold_id), &job)
            .await?;
        let done = background_compaction::register(&fold_id);
        let app = app.clone();
        let cancel = cancel.child_token();
        // A fork leaves the chat's harness session as it is.
        let session = if bridge_fork {
            sid.clone()
        } else {
            super::block_compaction::summary_session(&sid, &selection, 0)
        };
        let config = config.clone();
        let max_context_bytes = workflow_policy.max_context_bytes;
        let summary_output = (config.max_summary_bytes / 4).clamp(1_024, 65_536);
        let summary_cap = output_allowance(
            &selection,
            tokens_for(request.envelope_bytes, &config),
            summary_output,
        );
        let time_limit = config.summary_timeout_seconds;
        let run_id = token_run["id"].as_str().unwrap_or("").to_owned();
        tokio::spawn(async move {
            let mut receipt = None;
            let response = tokio::time::timeout(Duration::from_secs(time_limit), async {
                let draft = crate::provider::CallDraft::new(
                    &selection,
                    input,
                    tools,
                    &session,
                    &instructions,
                );
                let draft = if bridge_fork {
                    draft
                } else {
                    draft.with_fresh_history()
                };
                let prepared = draft
                    .with_reasoning_effort(effort.as_deref())
                    .with_output_cap(Some(summary_cap))
                    .with_bridge_fork(bridge_fork)
                    .prepare(
                        crate::ports::AgentMetadata::root(app.store.records()),
                        &cancel,
                    )
                    .await?;
                let tokens = app.tokens_for(&selection, &token_run).await?;
                let ready = prepared
                    .bind_credentials(&tokens, &cancel)?
                    .with_response_start(response_start(&token_run));
                receipt = Some(ready.receipt());
                let (sender, mut receiver) = tokio::sync::mpsc::channel::<String>(32);
                let drain = tokio::spawn(async move { while receiver.recv().await.is_some() {} });
                let response = app.provider.dispatch(ready, sender, cancel.clone()).await;
                let _ = drain.await;
                response
            })
            .await
            .unwrap_or_else(|_| Err(summary_timed_out(time_limit)));
            Self::settle_summary_call(&app, &run_id, &cancel, receipt).await;
            match &response {
                Ok(value) => match background_compaction::summary_text(value) {
                    Some(summary) => {
                        job["cached_input_tokens"] =
                            json!(background_compaction::cached_tokens(value));
                        // Too long to apply: the model that wrote it shortens it.
                        let (attempts, summary) = if summary.trim().len() <= plan.summary_limit() {
                            (Vec::new(), Ok(Some(summary)))
                        } else {
                            match config::Config::<C>::read(&app.runtime_path) {
                                Ok(settings) => {
                                    let model = super::block_compaction::BlockModel {
                                        run: token_run,
                                        selection,
                                        entry_id,
                                        effort,
                                    };
                                    let fold = super::block_compaction::BlockFold {
                                        plan: &plan,
                                        items: &[],
                                        config: &config,
                                        context: &settings.context,
                                        max_context_bytes,
                                        instructions: &instructions,
                                        sid: &sid,
                                        retained: &[],
                                        focus: focus.as_deref(),
                                        max_block_bytes: None,
                                    };
                                    let (attempts, summary) = Self::merge_or_shorten(
                                        &app,
                                        &fold,
                                        &[&model],
                                        vec![summary],
                                        &cancel,
                                    )
                                    .await;
                                    (attempts, Ok(summary))
                                }
                                Err(error) => (Vec::new(), Err(error)),
                            }
                        };
                        // One call's usage keeps its details; several are added up.
                        job["usage"] = if attempts.is_empty() {
                            value["usage"].clone()
                        } else {
                            summed_usage(
                                std::iter::once(value).chain(
                                    attempts
                                        .iter()
                                        .filter_map(|attempt| attempt.response.as_ref().ok()),
                                ),
                            )
                        };
                        match summary {
                            Ok(summary) => finish_summary_job(&mut job, &plan, summary),
                            Err(error) => {
                                job["state"] = json!("failed");
                                job["error"] = json!(error.to_string());
                            }
                        }
                    }
                    None => {
                        job["state"] = json!("failed");
                        job["error"] = json!("The summary was empty or called a tool");
                    }
                },
                Err(error) => {
                    job["state"] = json!("failed");
                    job["error"] = json!(error.to_string());
                }
            }
            if let Err(error) = app
                .store
                .put(&background_compaction::key(&fold_id), &job)
                .await
            {
                eprintln!("Background summary result for session {sid} not saved: {error}");
            }
            background_compaction::finish(&fold_id, done);
        });
        Ok(())
    }

    /// Compact now with a note when one call cannot hold the session (a smaller model, a
    /// failed self-summary, no Compaction model that fits): the running model summarizes it
    /// in chunks sized to its window, earlier summary blocks first as they are, with the
    /// note on every chunk and merge prompt; chunks it fails go to the Compaction model,
    /// re-chunked to that window. The result applies like any background summary, and a
    /// failure is shown in the chat.
    #[allow(clippy::too_many_arguments)]
    async fn start_chunked_whole(
        app: &Self,
        run: &mut Value,
        plan: context_compaction::Plan,
        reason: &'static str,
        focus: Option<String>,
        sid: &str,
        config: &context_compaction::Config,
        workflow_policy: &workflow::Policy,
        cancel: &CancellationToken,
    ) -> Result<()> {
        let Ok(running) = CompactionCall::running(run, X::default_model()) else {
            return Ok(());
        };
        let fallback = CompactionCall::of(run, X::default_model())
            .map(CompactionCall::block_model)
            .unwrap_or_else(|_| running.clone());
        let summary_source = app.dedup_summary_source(run, &plan.source).await?;
        let instructions = provider::Provider::instructions_for_snapshot(
            provider::DEFAULT_INSTRUCTIONS,
            crate::ports::AgentMetadata::root(app.store.records()),
            app.abilities.source_root(),
        )?;
        let context = config::Config::<C>::read(&app.runtime_path)?.context;
        let step = format!(
            "compaction:{}:{}",
            run["compactions"].as_u64().unwrap_or(0) + 1,
            uuid::Uuid::new_v4()
        );
        compaction_activity(
            run,
            format!("{step}:call"),
            json!({"type":"compaction_call","model":running.selection.model,
                "input_bytes":summary_source.iter().map(|item| item.to_string().len()).sum::<usize>(),
                "reason":reason,"focus":focus,"mode":"background","summarizer":"compaction",
                "fork":false,"blocked":true}),
        );
        app.save(run).await?;
        let sid = sid.to_owned();
        let fold_id = background_compaction::of_run(run, &sid, app.store.current_user_id());
        let mut job = json!({"state":"running","session_id":sid,"plan":plan,"step":step,"summarizer":"compaction",
            "fork":false,"reason":reason,"model":running.selection.model,
            "entry_id":running.entry_id,
            "catalog":crate::usage_ledger::catalog_entry(&running.run, &running.entry_id),
            "connection_owner_id":
                crate::usage_ledger::connection_owner(&running.run, &running.entry_id)});
        app.store
            .put(&background_compaction::key(&fold_id), &job)
            .await?;
        let done = background_compaction::register(&fold_id);
        let app = app.clone();
        let cancel = cancel.child_token();
        let config = config.clone();
        let max_context_bytes = workflow_policy.max_context_bytes;
        let retained: Vec<String> = run["improvement_retained"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|id| id.as_str().map(str::to_owned))
            .collect();
        tokio::spawn(async move {
            let fold = super::block_compaction::BlockFold {
                plan: &plan,
                items: plan.summarized(&summary_source),
                config: &config,
                context: &context,
                max_context_bytes,
                instructions: &instructions,
                sid: &sid,
                retained: &retained,
                focus: focus.as_deref(),
                max_block_bytes: None,
            };
            let outcome = Self::block_fold(
                &app,
                &fold,
                std::slice::from_ref(&running),
                &fallback,
                &cancel,
            )
            .await;
            match outcome {
                Ok((attempts, Some(summary))) => {
                    job["usage"] = summed_usage(
                        attempts
                            .iter()
                            .filter_map(|attempt| attempt.response.as_ref().ok()),
                    );
                    finish_summary_job(&mut job, &plan, Some(summary));
                }
                Ok((attempts, None)) => {
                    if attempts.iter().any(|attempt| attempt.response.is_ok()) {
                        job["usage"] = summed_usage(
                            attempts
                                .iter()
                                .filter_map(|attempt| attempt.response.as_ref().ok()),
                        );
                    }
                    job["state"] = json!("failed");
                    job["error"] = json!("every chunk summary failed");
                }
                Err(error) => {
                    job["state"] = json!("failed");
                    job["error"] = json!(error.to_string());
                }
            }
            if let Err(error) = app
                .store
                .put(&background_compaction::key(&fold_id), &job)
                .await
            {
                eprintln!("Chunked summary result for session {sid} not saved: {error}");
            }
            background_compaction::finish(&fold_id, done);
        });
        Ok(())
    }

    // Recheck all context authority after credential retrieval, under the dispatch gate.
    async fn dispatch_asset_key(
        app: &Self,
        sid: &str,
        agent_id: &str,
        loaded: &Value,
        selected: &Value,
        skills: &Value,
        optimization: &Value,
        requester: &str,
        context: Option<&super::call_context::CallContext>,
    ) -> Result<String> {
        app.context_fingerprint(
            sid,
            agent_id,
            loaded,
            selected,
            skills,
            optimization,
            requester,
            context,
        )
        .await
    }
    /// `dispatch_asset_key` read fresh, with the access part the revision shadow compares.
    async fn dispatch_asset_key_parts(
        app: &Self,
        sid: &str,
        agent_id: &str,
        loaded: &Value,
        selected: &Value,
        skills: &Value,
        optimization: &Value,
        requester: &str,
    ) -> Result<(String, String)> {
        app.context_fingerprint_parts(
            sid,
            agent_id,
            loaded,
            selected,
            skills,
            optimization,
            requester,
            None,
        )
        .await
    }
    /// GATE-HOLD: let the gate go for a read-only window of a model step's preparation, after
    /// `part` closes its held time. Returns the run's counter, which [`Self::regain`] compares;
    /// `None` keeps the gate: a step held through after restarts, no gate held, or a counter
    /// that cannot be read. Nothing in a window may write; access inputs read in it are
    /// re-checked under the gate at dispatch, as they always were.
    async fn release_window<'g>(
        &self,
        id: &str,
        guard: &mut Option<webagent_gate::StepHold<'g>>,
        hold: &mut super::step_counters::Hold,
        part: super::step_counters::Part,
        held_through: bool,
    ) -> Option<i64> {
        if held_through || guard.is_none() {
            return None;
        }
        let counter = self.store.run_counter(id).await?;
        hold.release(part);
        *guard = None;
        #[cfg(any(test, feature = "test-support"))]
        super::window_probe::opened(id, part).await;
        Some(counter)
    }
    /// GATE-HOLD: take the gate back after a read-only window (`part` closes its free time).
    /// `true`: no window was open, or the run's counter is the one the window started from, so
    /// nobody wrote the run meanwhile and the step goes on under the gate. `false`: the run was
    /// written; the gate is let go again and the step must start over from the top, reading
    /// everything afresh (`StepRestart`).
    async fn regain<'g>(
        &self,
        gate: &'g webagent_gate::Gate,
        id: &str,
        window: &mut Option<i64>,
        guard: &mut Option<webagent_gate::StepHold<'g>>,
        hold: &mut super::step_counters::Hold,
        part: super::step_counters::Part,
    ) -> bool {
        let Some(counter) = window.take() else {
            return true;
        };
        hold.regaining(part);
        let taken = self.step_hold_on(gate, id).await;
        hold.regained();
        if self.store.run_counter(id).await == Some(counter) {
            *guard = Some(taken);
            return true;
        }
        drop(taken);
        hold.stop();
        super::step_counters::note(super::step_counters::Event::StepRestart);
        false
    }
    /// Invalid host input pauses for review; unavailable pure services retain accepted work.
    /// The stage and error are logged for operators and kept as the run's visible error.
    /// Context preparation precedes every model dispatch and tool effect, so the
    /// last saved checkpoint is a safe resume point. A failure caused by this
    /// generation's cancellation (runtime restart, stop or lost lease)
    /// is not a context fault: the in-flight preparation is discarded and the run
    /// stays resumable instead of surfacing a manual-continue pause.
    async fn pause_context_preparation(
        app: &Self,
        run: &mut Value,
        cancel: &CancellationToken,
        stage: &'static str,
        error: &anyhow::Error,
    ) -> Result<()> {
        super::step_counters::note(super::step_counters::Event::PreparationPaused);
        if let Some(object) = run.as_object_mut() {
            object.remove("_context_assets_write");
            object.remove("_context_assets_operation");
        }
        if cancel.is_cancelled() {
            // Restart: keep `running` so startup recovery requeues it silently.
            if Self::preserve_restart_interruption(app, run).await? {
                return Ok(());
            }
            // Lease loss or a concurrent stop: the new owner or lease recovery
            // decides. Leave the checkpoint untouched rather than pausing it.
            tracing::info!(run_id=%run["id"].as_str().unwrap_or("unknown"),
                "Context preparation at {stage} discarded after cancellation");
            return Ok(());
        }
        if app.end_too_large(run, error).await? {
            return Ok(());
        }
        if !crate::components::available(crate::ports::AgentMetadata::root(app.store.records())) {
            eprintln!(
                "Context preparation at {stage} paused run {} for an unavailable engine component: {error:#}",
                run["id"].as_str().unwrap_or("unknown")
            );
            return app.component_pause(run).await;
        }
        eprintln!(
            "Context preparation paused run {} at {stage}: {error:#}",
            run["id"].as_str().unwrap_or("unknown")
        );
        run["status"] = json!("paused");
        run["component_pause"] = Value::Null;
        run["error"] = json!(format!("Context preparation failed at {stage}: {error}"));
        app.save(run).await
    }
    /// The task gate for tool `name` of `run`: it files the session's unfiled user requests
    /// before the call runs, and never refuses. The agent's Task Progress setting
    /// `task_gate` picks what it covers: `all_tools` (every call but the core basics; the
    /// default), `changes` (tools whose `task` is required) or `off`. An agent that never
    /// saved it follows [`TASK_GATE_DEFAULT`].
    pub(crate) async fn task_gate(
        app: &Self,
        run: &Value,
        sid: &str,
        rid: &str,
        name: &str,
        visibility: &Value,
    ) -> Result<()> {
        // A direct call of an outside agent has no request of the user's to file.
        if super::outside::call(run) {
            return Ok(());
        }
        // Task Progress turned off on the Abilities page turns the gate off with it.
        let mode = match &visibility["settings"]["task_progress"]["task_gate"] {
            _ if !ability_on(visibility, "task_progress", true) => "off",
            Value::String(mode) => mode.as_str(),
            Value::Bool(false) => "off",
            Value::Bool(true) => "all_tools",
            _ if TASK_GATE_DEFAULT.load(std::sync::atomic::Ordering::Relaxed) => "all_tools",
            _ => "off",
        };
        let every_tool = !matches!(mode, "off" | "changes");
        let covered = match mode {
            "off" => false,
            "changes" => webagent_abilities::tool_definitions::task_required(name),
            // The core basics (task list, skills, time, mode) file the work, never are it.
            _ => !webagent_abilities::tool_definitions::is_core(name),
        };
        if !covered {
            return Ok(());
        }
        // The list writes of this model step count as made, whichever order the calls run
        // in, so a step can file its work and make its change in parallel.
        let batch_writes = unrun_list_writes(run);
        app.native
            .session_task_gate(
                app.store.records(),
                sid,
                rid,
                run["pending"]["id"].as_str().unwrap_or(""),
                run["generation"].as_str().unwrap_or(""),
                &batch_writes,
                every_tool,
            )
            .await
    }
    /// Bound freshness reconstruction independently of normal model/tool turn limits.
    async fn rebuild_context(app: &Self, run: &mut Value) -> Result<bool> {
        super::step_counters::note(super::step_counters::Event::FenceRebuild);
        let count = run["context_rebuilds"].as_u64().unwrap_or(0) + 1;
        run["context_rebuilds"] = json!(count);
        if count >= 3 {
            run["status"] = json!("paused");
            run["error"] = json!("Context changed repeatedly before dispatch; review and resume");
        }
        app.save(run).await?;
        Ok(count < 3)
    }
    // Process shutdown is not an intentional run stop. Keep the claimed checkpoint
    // recoverable; startup owns access checks, safe-read retry and uncertain writes.
    /// Whether the user's Stop cancelled run `id`. The Stop request cancels the run's token
    /// before it saves the run, so the saved mark may follow by a moment.
    async fn stopped_by_user(app: &Self, id: &str) -> bool {
        for _ in 0..10 {
            if let Ok(run) = app.run(id).await {
                if run["stopped_by"] == "user" {
                    return true;
                }
                if status(&run) != "running" {
                    return false;
                }
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        false
    }
    /// Let go of a summary call's `receipt` (`None` when nothing was sent), recorded as stopped
    /// when the user's Stop of run `id` cut it off. A shutdown does not ask: the answer can take
    /// a second for each call.
    pub(super) async fn settle_summary_call(
        app: &Self,
        id: &str,
        cancel: &CancellationToken,
        receipt: Option<webagent_models::transport::CallMeter>,
    ) {
        let Some(receipt) = receipt.filter(webagent_models::transport::CallMeter::cut_off) else {
            return;
        };
        if cancel.is_cancelled() && !app.stop.is_cancelled() && Self::stopped_by_user(app, id).await
        {
            receipt.stopped();
        }
    }
    pub async fn preserve_restart_interruption(app: &Self, run: &mut Value) -> Result<bool> {
        let draining = !app.ready.load(std::sync::atomic::Ordering::Acquire);
        if !(app.stop.is_cancelled() || draining)
            || status(run) != "running"
            || app.shutoff().await?
        {
            return Ok(false);
        }
        run["restart_interruption"] = json!({"kind":"runtime_restart","recorded_at":now()});
        run["error"] = json!("Paused for app update; resumes automatically");
        app.save(run).await?;
        Ok(true)
    }

    // Reads fail here only when cancelled.
    pub async fn commit_tool_transport_failure(
        app: &Self,
        run: &mut Value,
        name: &str,
    ) -> Result<()> {
        let id = run["id"]
            .as_str()
            .ok_or_else(|| anyhow!("Missing run id"))?
            .to_owned();
        if let Some(receipt) = Self::record_interrupted_tool(run, name)? {
            app.store
                .save_run_observed(
                    run,
                    "tool_result",
                    &json!({"run_id":id,"name":name,"result":receipt}),
                )
                .await?;
        } else {
            app.store
                .save_run_observed(run, "run_status", &json!({"run_id":id}))
                .await?;
        }
        Ok(())
    }

    /// Release disposable component accounting whenever an execution yields or terminates.
    pub async fn execute_run(
        app: Self,
        id: String,
        generation: String,
        cancel: CancellationToken,
    ) -> Result<()> {
        let run_key = format!("{id}:{generation}");
        let result = Box::pin(Self::execute_run_inner(app, id, generation, cancel)).await;
        crate::components::release_run(&run_key).await;
        result
    }
    /// Test-only access to the real unboxed inner execution future; no surrogate algorithm or size wrapper.
    #[cfg(any(test, feature = "test-support"))]
    pub fn fixture_execute_run_inner(
        app: Self,
        id: String,
        generation: String,
        cancel: CancellationToken,
    ) -> impl std::future::Future<Output = Result<()>> {
        Self::execute_run_inner(app, id, generation, cancel)
    }
    /// Give a detached call its stand-in result; the repeat guard holds an identical call
    /// until the real result arrives.
    async fn detached_result(
        app: &Self,
        mut run: Value,
        name: &str,
        args: &Value,
        id: &str,
        task_id: &str,
    ) -> Result<std::ops::ControlFlow<()>> {
        let call_id = run["pending"]["call_id"].as_str().unwrap_or("").to_owned();
        tools::retry_guard::mark_running(&mut run, name, args, &call_id, task_id, &A::retry(name));
        let result = json!({"status":"running","call_id":task_id,"output":format!(
            "Still running as background call {task_id}: the user sent a message, so this \
             call continues in the background while you answer it. Its result is delivered \
             to you automatically when it finishes. Do not repeat this call; if the user \
             asks to stop it, cancel it with background_calls_cancel.")});
        Self::append_tool(&mut run, &result)?;
        app.store
            .save_run_observed(
                &mut run,
                "tool_result",
                &json!({"run_id":id,"name":name,"result":result}),
            )
            .await?;
        Ok(std::ops::ControlFlow::Continue(()))
    }
    // Keep tool execution in its own poll frame; the model phase retains its own loop state.
    async fn execute_tool_step(
        app: &Self,
        mut run: Value,
        _guard: webagent_gate::StepHold<'_>,
        workflow_policy: &workflow::Policy,
        access: &access::authority::LiveAccess,
        sid: &String,
        id: &String,
        generation: &String,
        cancel: &CancellationToken,
        agent_id: &str,
    ) -> Result<std::ops::ControlFlow<(), Option<super::HeldRun>>> {
        // A write a loop restart cut off: its outcome comes from the worker, never a rerun.
        if super::resume::marked(&run) {
            drop(_guard);
            return Self::resume_cut_off(app, run, id, generation, cancel)
                .await
                .map(held_none);
        }
        // A user message arrived before these calls started: skip every remaining call so
        // the model sees the message first and re-issues whatever still applies.
        if run["pending"].is_null() && run["batch"].is_null() && app.message_pending(&run).await? {
            let idx = run["call_index"]
                .as_u64()
                .expect("run counters are numbers") as usize;
            let calls = run["calls"].as_array().cloned().unwrap_or_default();
            // The guard judged these calls without the new message.
            if let Some(fields) = run.as_object_mut() {
                fields.remove("guard_answers");
                fields.remove("guard_inputs");
            }
            for call in calls.iter().skip(idx) {
                let result = json!({"status":"not_run","output":
                    "Requested but not run: the user sent a message before this call started. \
                     Read the message; unless it stops or redirects this work, issue the \
                     call again in your next step."});
                run["pending"] = json!({"call_id":call["call_id"],"name":call["name"]});
                Self::append_tool(&mut run, &result)?;
                app.store
                    .save_run_observed(
                        &mut run,
                        "tool_result",
                        &json!({"run_id":id,"name":call["name"],"result":result}),
                    )
                    .await?;
            }
            if idx < calls.len() {
                return Ok(std::ops::ControlFlow::Continue(None));
            }
        }
        if run["calls"].as_array().is_some_and(|calls| {
            calls.len() > 1
                && !calls
                    .iter()
                    .any(|call| X::declares(call["name"].as_str().unwrap_or("")))
                && !calls.iter().any(|call| {
                    matches!(
                        call["name"].as_str(),
                        Some(
                            "publish_main_message"
                                | "v3_build_work"
                                | "build_work"
                                | "set_execution_mode"
                        )
                    )
                })
                // A step that began as a batch before a restart also ends as one.
                && (run["batch"].is_array() || !super::batch::in_order(calls))
        }) {
            // NATIVE-GATE-SERIAL: private controls keep provider order and
            // never enter a parallel batch or the Python tool worker.
            // Discovery changes what later calls may use, and a mode change how
            // they are authorized (entering Auto needs its human checkpoint), and
            // browser calls share one page, so such a batch runs serially.
            Self::execute_parallel_batch(
                &app,
                &id,
                &generation,
                &cancel,
                &workflow_policy,
                &access,
                run,
                _guard,
            )
            .await?;
            return Ok(std::ops::ControlFlow::Continue(None));
        }
        let idx = run["call_index"]
            .as_u64()
            .expect("run counters are numbers") as usize;
        let calls = run["calls"].as_array().expect("run calls are an array");
        if idx >= calls.len() {
            if super::outside::call(&run) {
                app.finish_outside(run).await?;
                return Ok(std::ops::ControlFlow::Break(()));
            }
            run["phase"] = json!("model");
            // LONG-RUN S3: the next step's read can reuse this copy (A4 rule).
            let counter = app.save_counted(&mut run).await?;
            return Ok(std::ops::ControlFlow::Continue(super::HeldRun::after_save(
                run, counter,
            )));
        }
        let call = calls[idx].clone();
        let name = call["name"].as_str().unwrap_or("").to_owned();
        let args = match call["arguments"]
            .as_str()
            .map(serde_json::from_str::<Value>)
        {
            Some(Ok(v)) if v.is_object() => v,
            _ => json!({"invalid_arguments":true}),
        };
        if name == "publish_main_message" {
            // NATIVE-CONTROL-DISPATCH: reserved calls never request approval
            // or enter the Python worker. Rust checks activation and arguments.
            let call_id = call["call_id"].as_str().filter(|value| {
                !value.is_empty() && value.len() <= 128 && !value.chars().any(char::is_control)
            });
            let Some(call_id) = call_id else {
                run["status"] = json!("paused");
                run["error"] = json!("Invalid private control call ID");
                app.save(&mut run).await?;
                return Ok(std::ops::ControlFlow::Break(()));
            };
            let enabled =
                gate_registry::selected(&workflow_policy, workflow::Checkpoint::ModelDispatch)?
                    .iter()
                    .any(|item| item.id == gate_registry::MESSAGE_VISIBILITY)
                    && matches!(run["promotion_mode"].as_str(), Some("manual" | "auto"));
            workflow::record(
                &mut run,
                &workflow_policy,
                &workflow::Input::PreTool(workflow::PreToolInput {
                    name: name.clone(),
                    arguments_digest: digest(&args),
                    policy_version: 0,
                    mode_revision: 0,
                    visibility_revision: 0,
                    ability_state_revision: 0,
                }),
                workflow::Decision::Pass,
            )?;
            run["pending"] = json!({"call_id":call_id,"name":name});
            let mut working_text = None;
            let mut echoed = Vec::new();
            let result = if !enabled {
                json!({"status":"denied","output":"Private control is not enabled"})
            } else if run["promotion_mode"] == "auto" {
                // Every message is already shown to the user; the call changes nothing.
                json!({"status":"ok","output":"Every message is already shown to the user; nothing to publish."})
            } else {
                let input = run["input"].as_array().map_or(&[][..], Vec::as_slice);
                let (preceding, ordinals) = engine_output::preceding_message(input, call_id);
                let skipped = args
                    .get("text")
                    .is_none()
                    .then(|| engine_output::skipped_longer_message(input, call_id, &name))
                    .flatten();
                if let Some(earlier) = skipped {
                    // Without text the call publishes only this reply's own messages; a longer
                    // message before an earlier tool call is not part of it.
                    json!({"status":"denied","output":format!(
                        "Not published: without text this call publishes only the message just before it ({:?}), \
                         but an earlier, longer message in this turn starts {:?}. Call again with text set to exactly what to publish.",
                        preceding.chars().take(60).collect::<String>(),
                        earlier.chars().take(60).collect::<String>())})
                } else {
                    match gate_controls::working_text(&args, &preceding) {
                        Ok(text) => {
                            if args.get("text").is_none() {
                                echoed = ordinals;
                            }
                            working_text = Some(text);
                            json!({"status":"ok","output":"Working message published"})
                        }
                        Err(error) => json!({"status":"denied",
                        "output":format!("Invalid working message: {error}")}),
                    }
                }
            };
            Self::append_tool(&mut run, &result)?;
            if let Some(text) = working_text {
                let mut message_id = format!("working:{id}:{}:{idx}", model_turn(&run));
                // `:echo:<ordinals>` names the reply messages this bubble repeats word for word,
                // so the activity log hides them (src/storage/activity.rs reads it back).
                let echo = echoed
                    .iter()
                    .map(usize::to_string)
                    .collect::<Vec<_>>()
                    .join("-");
                if !echo.is_empty() && message_id.len() + echo.len() + 6 <= 256 {
                    message_id = format!("{message_id}:echo:{echo}");
                }
                app.store
                    .save_run_observed(
                        &mut run,
                        "working_message",
                        &json!({"id":message_id,"text":text,"replaces_live":true}),
                    )
                    .await?;
            } else {
                app.store
                    .save_run_observed(
                        &mut run,
                        "tool_result",
                        &json!({"run_id":id,"name":name,"result":result}),
                    )
                    .await?;
            }
            return Ok(std::ops::ControlFlow::Continue(None));
        }
        let requester = run["requester_user_id"]
            .as_str()
            .unwrap_or(app.store.current_user_id())
            .to_owned();
        let (mode_revision, visibility, ability_state) =
            app.ability_controls_for(&sid, &requester).await?;
        let mode = app.session_mode_for(&sid, &requester).await?;
        // Shadow (P1): these inputs against the step's revision answer; never decides.
        app.shadow_check_at(
            super::revision_shadow::Kind::ToolDecision,
            super::revision_shadow::baseline(id, generation).as_ref(),
            &super::revision_shadow::Observed {
                model_authorized: None,
                mode_revision: Some(mode_revision),
                access: Some(super::revision_shadow::access_part(
                    access,
                    mode_revision,
                    &visibility,
                    &ability_state,
                    &mode,
                )),
            },
            super::revision_shadow::candidate_of(&run),
        )
        .await;
        let authorization_mode = mode.clone();
        let mut effective = if always_on(&name) {
            access.tool_decision(&name, true, true)
        } else {
            app.live_tool_decision(
                &access,
                tools::scout::judged_as(&name, &args),
                &visibility,
                &ability_state,
                &run["loaded_abilities"],
            )
        };
        effective = effective
            .for_execution_mode(&authorization_mode)
            .for_schedule_approval(
                &authorization_mode,
                tools::scout::judged_as(&name, &args),
                &args,
            );
        workflow::record(
            &mut run,
            &workflow_policy,
            &workflow::Input::PreTool(workflow::PreToolInput {
                name: name.clone(),
                arguments_digest: digest(&args),
                policy_version: 0,
                mode_revision,
                visibility_revision: visibility["revision"].as_u64().unwrap_or(0),
                ability_state_revision: ability_state["revision"].as_u64().unwrap_or(0),
            }),
            workflow::Decision::Pass,
        )?;
        if run["pending"].is_null() {
            run["pending"] = json!({"id":uuid(),"name":name,"arguments":args,"call_id":call["call_id"],"digest":digest(&args),
                    "mode_revision":mode_revision,
                    "visibility_revision":visibility["revision"],
                    "ability_state_revision":ability_state["revision"],
                    "access_revision":access.revision.clone(),
                    "state":"requested","decision":null});
        }
        match app
            .native
            .resolve(app.store.records(), &run, &name, &args)
            .await
        {
            Ok(Some(binding)) => {
                if run["pending"]["authorization"] != binding {
                    run["pending"]["decision"] = Value::Null;
                    run["pending"]["id"] = json!(uuid());
                }
                run["pending"]["authorization"] = binding;
                if effective.permission != access::Permission::Off {
                    effective.permission = access::Permission::Ask;
                }
            }
            Ok(None) => {}
            Err(_) => {
                let result = json!({"status":"denied","output":"The requesting user must configure their own credential before authorizing this tool"});
                Self::append_tool(&mut run, &result)?;
                app.store
                    .save_run_observed(
                        &mut run,
                        "tool_result",
                        &json!({"run_id":id,"name":name,"result":result}),
                    )
                    .await?;
                return Ok(std::ops::ControlFlow::Continue(None));
            }
        }
        // A Browser Control call records the browser it is decided for, and is refused with
        // nothing done when it may not run there (`policy::browser_call`).
        let attended = super::policy::attended(&run);
        if let Some(why) = super::policy::browser_call(
            &access,
            attended,
            &name,
            &mut run["pending"],
            &visibility,
            effective.permission,
        ) {
            app.actions
                .not_dispatched(app.store.records(), &run, &run["pending"])
                .await?;
            let result = json!({"status":"denied","no_effect":true,"output":why});
            Self::append_tool(&mut run, &result)?;
            app.store
                .save_run_observed(
                    &mut run,
                    "tool_result",
                    &json!({"run_id":id,"name":name,"result":result}),
                )
                .await?;
            return Ok(std::ops::ControlFlow::Continue(None));
        }
        // Entering Auto waives later approvals, so the switch itself crosses a human
        // checkpoint even when the level otherwise allows the call automatically.
        if name == "set_execution_mode"
            && args["mode"] == "auto"
            && authorization_mode["execution_mode"] != "auto"
            && effective.permission != access::Permission::Off
        {
            effective.permission = access::Permission::Ask;
        }
        // Leaving Plan hands over the agreed plan, which the user sees on the approval
        // card; a call without one is returned to the agent and never reaches the user.
        if name == "set_execution_mode"
            && authorization_mode["execution_mode"] == "plan"
            && args["mode"] != "plan"
            && !args["plan"].is_object()
        {
            app.actions
                .not_dispatched(app.store.records(), &run, &run["pending"])
                .await?;
            let result = json!({"status":"rejected","error_kind":"plan_required",
                "output":"Leaving Plan mode needs the agreed plan: call set_execution_mode again \
                    with plan (title, goal, criteria, notes and checklist)."});
            Self::append_tool(&mut run, &result)?;
            app.store
                .save_run_observed(
                    &mut run,
                    "tool_result",
                    &json!({"run_id":id,"name":name,"result":result}),
                )
                .await?;
            return Ok(std::ops::ControlFlow::Continue(None));
        }
        if run["pending"]["access_revision"] != json!(access.revision)
            || run["pending"]["mode_revision"].as_u64().unwrap_or(0) != mode_revision
            || run["pending"]["visibility_revision"].as_u64().unwrap_or(0)
                != visibility["revision"]
                    .as_u64()
                    .expect("state revisions are numbers")
            || run["pending"]["ability_state_revision"]
                .as_u64()
                .unwrap_or(0)
                != ability_state["revision"]
                    .as_u64()
                    .expect("state revisions are numbers")
        {
            run["pending"]["id"] = json!(uuid());
            run["pending"]["decision"] = Value::Null;
            run["pending"]["access_revision"] = json!(access.revision.clone());
            run["pending"]["mode_revision"] = json!(mode_revision);
            run["pending"]["visibility_revision"] = visibility["revision"].clone();
            run["pending"]["ability_state_revision"] = ability_state["revision"].clone();
        }
        if effective.permission == access::Permission::Off
            || run["pending"]["decision"] == "deny"
            || args.get("invalid_arguments").is_some()
        {
            run["workflow"]["receipts"]["pre_tool"]["result"] = json!(workflow::Decision::Reject {
                reason: "Tool invocation denied by policy or invalid arguments".into()
            });
            app.actions
                .not_dispatched(app.store.records(), &run, &run["pending"])
                .await?;
            let message = if run["pending"]["decision"] == "deny" {
                "Tool invocation denied: the user denied this call".to_owned()
            } else {
                super::batch::denial_message(
                    effective.reason,
                    args.get("invalid_arguments").is_some(),
                )
            };
            if run["pending"]["decision"] == "deny" {
                tools::retry_guard::count_declined(&mut run);
            }
            let result = match tools::retry_guard::declined(&run["pending"]) {
                Some(result) if run["pending"]["decision"] == "deny" => result,
                // The user's own denial is a decision, not friction (improvement_reports).
                _ if run["pending"]["decision"] == "deny" => {
                    json!({"status":"denied","error_kind":"user_denied","output":message})
                }
                _ if args.get("invalid_arguments").is_some() => super::batch::unparseable(&message),
                _ => json!({"status":"denied","output":message}),
            };
            Self::append_tool(&mut run, &result)?;
            app.store
                .save_run_observed(
                    &mut run,
                    "tool_result",
                    &json!({"run_id":id,"name":name,"result":result}),
                )
                .await?;
            return Ok(std::ops::ControlFlow::Continue(None));
        }
        // A call that does not match the tool's schema is returned to the agent with a
        // precise error; it never reaches the tool or asks the user to approve it.
        if effective.permission != access::Permission::Off && run["pending"]["decision"] != "deny" {
            // Tools with a tool.json are checked from its cached definition; the few still
            // defined in code (the loaders) validate their own arguments.
            if let Some(definition) = webagent_abilities::tool_definitions::get(&name) {
                if let Err(message) = tools::arguments::check_hinted(
                    &name,
                    &definition.parameters,
                    &tools::arguments::for_schema(
                        definition.ledgered || definition.duplicate_protection.is_some(),
                        &args,
                    ),
                    definition.usage_hint.as_deref(),
                    &definition.hints,
                )
                .and_then(|()| tools::automation_approval::check(&name, &args))
                {
                    app.actions
                        .not_dispatched(app.store.records(), &run, &run["pending"])
                        .await?;
                    let result = json!({"status":"rejected","error_kind":"invalid_arguments","output":message});
                    Self::append_tool(&mut run, &result)?;
                    app.store
                        .save_run_observed(
                            &mut run,
                            "tool_result",
                            &json!({"run_id":id,"name":name,"result":result}),
                        )
                        .await?;
                    return Ok(std::ops::ControlFlow::Continue(None));
                }
            }
        }
        // The task gate: the session task list files every user request before the call
        // runs (see docs/tool-policy.md).
        run["task_admin"] = json!(own_admin_turn(
            app.store.current_user_id(),
            &run,
            access.principal.administrator()
        ));
        run["improvement_settings"] = improvement_settings(&visibility);
        webagent_issue_reporting::system::note_work_owner(
            webagent_issue_reporting::system::run_owner(&run),
        );
        run["task_off"] = json!(task_list_off(&visibility, &access));
        Box::pin(Self::improvement_flush(&app, &mut run, &sid)).await;
        Self::task_gate(&app, &run, &sid, &id, &name, &visibility).await?;
        if effective.permission != access::Permission::Off && H::messaging_owns(&name) {
            if let Err(error) = app
                .native
                .messaging_preflight(app.native_view(), &mut run, &name, &args)
                .await
            {
                let reason = error
                    .downcast_ref::<webagent_access::PublicRefusal>()
                    .map_or(
                        "Private messaging destination or authority unavailable",
                        |r| r.0,
                    );
                let result = json!({"status":"denied","output":reason});
                Self::append_tool(&mut run, &result)?;
                app.store
                    .save_run_observed(
                        &mut run,
                        "tool_result",
                        &json!({"run_id":id,"name":name,"result":result}),
                    )
                    .await?;
                return Ok(std::ops::ControlFlow::Continue(None));
            }
        }
        // Whether the policy itself asks, before the guards below may add a confirmation:
        // only then can a saved approval stand in for the user's decision.
        let policy_asks = effective.permission == access::Permission::Ask;
        // Critical tools named for an automation wait for the person's own approval.
        tools::automation_approval::hold(&mut run["pending"], &name, &args);
        // The critical tool guard: a critical call that no user message clearly asks for
        // waits for the user's approval (see docs/tool-policy.md). Its record also goes to the
        // action ledger. An approved call comes back here and is not checked again.
        let judged = tools::scout::judged_as(&name, &args);
        let guard_mode = Self::guard_mode(
            judged,
            &visibility["settings"],
            !access.capability_level.runtime.critical_guard_on(),
        );
        if let Some(mode) = guard_mode.filter(|_| {
            effective.permission != access::Permission::Off
                && run["pending"]["guard_hold"].is_null()
                && run["pending"]["decision"] != "approve"
        }) {
            // An outside agent's call is never put to a model (`outside::guard_record`).
            if super::outside::started(&run) {
                run["pending"]["guard"] = super::outside::guard_record(&run, mode);
            } else if tools::automation_approval::covering(&run, judged, &args).is_some() {
                // The person approved it when the automation was set up; no model is asked.
                run["pending"]["guard"] = tools::automation_approval::record(&run, mode);
            }
            // The model is asked with the loop's lock let go; then this step starts again with
            // the answer on the pending call.
            if run["pending"]["guard"].is_null() {
                app.save(&mut run).await?;
                let calls = [super::critical_guard::GuardCall {
                    key: String::new(),
                    name: name.clone(),
                    args: args.clone(),
                    mode,
                }];
                let asked = app.guard_unlocked(_guard, &run, id, generation, cancel, &calls);
                let asked = Box::pin(asked);
                if let Some((_hold, mut current, mut records)) = asked.await? {
                    if current["pending"]["id"] == run["pending"]["id"]
                        && current["pending"]["guard"].is_null()
                    {
                        let mut record = records.remove(0);
                        // Only this call's: an earlier single call's is no longer needed.
                        current["guard_inputs"] = Value::Null;
                        let pending_id = current["pending"]["id"].clone();
                        super::critical_guard::keep_input(&mut current, &pending_id, &mut record);
                        current["pending"]["guard"] = record;
                        app.save(&mut current).await?;
                    }
                }
                return Ok(std::ops::ControlFlow::Continue(None));
            }
            let record = run["pending"]["guard"].take();
            super::critical_guard::apply_guard(&mut run["pending"], Some(record), mode);
            // Broker coordination between one user's own chats skips the guard's hold.
            if run["pending"]["guard_hold"] == true
                && name == "message_session"
                && !super::outside::started(&run)
            {
                let blocking = Self::blocking_sessions(app, &run).await;
                if crate::tools::critical_guard::coordination_message(
                    &run["pending"]["messaging_binding"],
                    &blocking,
                ) {
                    run["pending"]["guard_hold"] = json!(false);
                    run["pending"]["guard"]["coordination"] = json!(true);
                }
            }
        }
        if effective.permission != access::Permission::Off {
            match app
                .actions
                .preflight(app.store.records(), &mut run, &name, &args, &visibility)
                .await
            {
                Ok(Some(result)) => {
                    Self::append_tool(&mut run, &result)?;
                    app.store
                        .save_run_observed(
                            &mut run,
                            "tool_result",
                            &json!({"run_id":id,"name":name,"result":result}),
                        )
                        .await?;
                    return Ok(std::ops::ControlFlow::Continue(None));
                }
                Ok(None) => {}
                Err(_) => {
                    let result = json!({"status":"denied","output":"Invalid action metadata or unavailable durable action record; no action dispatched"});
                    Self::append_tool(&mut run, &result)?;
                    app.store
                        .save_run_observed(
                            &mut run,
                            "tool_result",
                            &json!({"run_id":id,"name":name,"result":result}),
                        )
                        .await?;
                    return Ok(std::ops::ControlFlow::Continue(None));
                }
            }
            let retry = A::retry(&name);
            let call_id = run["pending"]["call_id"].as_str().unwrap_or("").to_owned();
            // A background call this run waits on has ended: record its outcome first.
            if let Some(task_id) = tools::retry_guard::running_task(&run, &name, &args) {
                if let Some(task) = app.store.background_get(&task_id).await? {
                    if task["status"] != "running" {
                        let prior = task["call_id"].as_str().unwrap_or("").to_owned();
                        let outcome = (task["status"] == "completed").then_some(&task["result"]);
                        tools::retry_guard::record(&mut run, &name, &args, &prior, outcome, &retry);
                    }
                }
            }
            // A call detached from an earlier run is still running: hold its repeat here too.
            let same = tools::retry_guard::key(&name, &args);
            for task in app.store.background_scan(Some(sid)).await? {
                // A parked approval's own task is this very call, not a repeat of it.
                let own = task["run_id"] == run["id"] && task["call_id"] == call_id.as_str();
                if task["detached"] == true
                    && task["status"] == "running"
                    && !own
                    && tools::retry_guard::key(&name, &task["arguments"]) == same
                {
                    let prior = task["call_id"].as_str().unwrap_or("");
                    let id = task["id"].as_str().unwrap_or("");
                    tools::retry_guard::mark_running(&mut run, &name, &args, prior, id, &retry);
                }
            }
            let (admission, warning) = tools::retry_guard::warn_only(
                tools::retry_guard::admit(&mut run, &name, &args, &call_id, &retry, None),
                access.capability_level.runtime.repeat_guard_on(),
            );
            if let Some(warning) = warning {
                run["pending"]["repeat_warning"] = warning;
            }
            match admission {
                tools::retry_guard::Admission::Run => {}
                tools::retry_guard::Admission::Approve => {
                    tools::retry_guard::require_approval(&mut run["pending"], &args, &retry);
                }
                tools::retry_guard::Admission::Held(result) => {
                    app.actions
                        .not_dispatched(app.store.records(), &run, &run["pending"])
                        .await?;
                    Self::append_tool(&mut run, &result)?;
                    app.store
                        .save_run_observed(
                            &mut run,
                            "tool_result",
                            &json!({"run_id":id,"name":name,"result":result}),
                        )
                        .await?;
                    return Ok(std::ops::ControlFlow::Continue(None));
                }
            }
            if tools::retry_guard::needs_specific_approval(&run["pending"]) {
                effective.permission = access::Permission::Ask;
            }
        }
        if policy_asks
            && effective.permission == access::Permission::Ask
            && run["pending"]["decision"] != "approve"
        {
            let mut pending = run["pending"].take();
            let saved = app
                .saved_approval(
                    access,
                    &run,
                    &mut pending,
                    &authorization_mode,
                    &visibility,
                    &ability_state,
                )
                .await;
            if let Ok(Some(entry)) = &saved {
                super::policy::approve_by_saved(&mut run, &mut pending, entry);
            }
            run["pending"] = pending;
            saved?;
        }
        if effective.permission == access::Permission::Ask
            && run["pending"]["decision"] != "approve"
        {
            run["status"] = json!("waiting_approval");
            run["pending"]["state"] = json!("waiting");
            if run["pending"]["waiting_since"].is_null() {
                run["pending"]["waiting_since"] = json!(now());
                let tool = run["pending"]["name"].as_str().unwrap_or("").to_owned();
                super::policy::count_tool_use(&mut run, &tool, "asked");
            }
            let mut payload = run["pending"].clone();
            payload["run_id"] = json!(id);
            let opened = run["pending"]["state"] == "waiting"
                && run["pending"]["steward_reported"].is_null();
            if opened {
                run["pending"]["steward_reported"] = json!(true);
            }
            app.store
                .save_run_observed(&mut run, "approval_required", &payload)
                .await?;
            if opened {
                let sid = run["session_id"].as_str().unwrap_or_default();
                let store = app.store.records();
                app.native
                    .steward_event(store, sid, "approval_opened", payload);
            }
            return Ok(std::ops::ControlFlow::Break(()));
        }
        if run["pending"]["digest"] != digest(&args) {
            return Err(anyhow!("Tool argument digest mismatch"));
        }
        let requested = run["pending"].clone();
        if let Some(fields) = run.as_object_mut() {
            fields.remove("guard_inputs");
        }
        run["pending"]["failure"] = Value::Null;
        run["pending"]["state"] = json!("executing");
        // The worker job id of this dispatch, saved with it: a loop restart that cuts the
        // call off asks the worker for this job's outcome (W1 part B, `resume.rs`).
        run["pending"]["job_id"] = json!(uuid());
        run["pending"]["human_approved"] = json!(run["pending"]["decision"] == "approve");
        run["pending"]["decision"] = json!("consumed");
        let current = app
            .chat
            .live_access(
                app.store.records(),
                run["requester_user_id"]
                    .as_str()
                    .unwrap_or(app.store.current_user_id()),
                run["session_id"].as_str().unwrap_or(""),
                &agent_id,
            )
            .await;
        // Statement reduction S2 section 7: the grant takes the access just read (one read for
        // this admission instead of two); another caller, session or agent is read live.
        let checked = match &current {
            Ok(current) if current.admitted() => app.run_model_grant_with(&run, current).await,
            Err(error) if super::access_unreadable(error) => Err(anyhow!("{error:#}")),
            _ => Ok(false),
        };
        // An unreadable answer is no refusal (#605): the call goes back as it was, its approval
        // and its id (the action ledger knows it) kept, and the step starts again with its own
        // check, which counts the tries.
        let Ok(admitted) = checked else {
            run["pending"] = requested;
            app.save(&mut run).await?;
            drop(_guard);
            tokio::select! {
                () = cancel.cancelled() => {}
                () = tokio::time::sleep(super::UNREAD_ACCESS_WAIT) => {}
            }
            return Ok(std::ops::ControlFlow::Continue(None));
        };
        let current = current.ok();
        // Shadow (P2): an unreadable access record is no evidence, so only a read one counts.
        if current.is_some() {
            app.shadow_check_at(
                super::revision_shadow::Kind::ApprovedDispatch,
                super::revision_shadow::baseline(id, generation).as_ref(),
                &super::revision_shadow::Observed {
                    model_authorized: Some(admitted),
                    ..Default::default()
                },
                super::revision_shadow::candidate_of(&run),
            )
            .await;
        }
        let unchanged = current
            .as_ref()
            .is_some_and(|current| json!(current.revision) == run["pending"]["access_revision"]);
        if !admitted || !unchanged {
            run["pending"]["state"] = json!("requested");
            run["pending"]["decision"] = Value::Null;
            if admitted {
                // Only permissions changed: decide this call again under them, so a revoked
                // tool is refused like a disabled one and the run continues.
                app.save(&mut run).await?;
                return Ok(std::ops::ControlFlow::Continue(None));
            }
            run["status"] = json!("stopped");
            run["error"] = json!(if current
                .as_ref()
                .is_some_and(|current| current.blocked.is_some())
            {
                super::failure::AGENT_UNAVAILABLE
            } else {
                "Access changed before tool dispatch: this account or agent lost access"
            });
            app.save(&mut run).await?;
            return Ok(std::ops::ControlFlow::Break(()));
        }
        // LONG-RUN S3: the counter of this save; the read after the call below reuses `run`
        // (not written to in between) while the run's counter is still this one (A4 rule).
        let executing_counter = app.save_counted(&mut run).await?;
        let pending_id = run["pending"]["id"]
            .as_str()
            .expect("a pending call has an id")
            .to_owned();
        drop(_guard);
        // The loop's debug poll frame exceeds 1 MiB. Poll this already-authorized
        // call on its own ordinary executor stack; the one-child scope aborts on drop.
        let tool_started = std::time::Instant::now();
        let mut tool_task = tokio::task::JoinSet::new();
        // The call has its own token: once detached it outlives this run step.
        let call_cancel = app.stop.child_token();
        let job_id = run["pending"]["job_id"].as_str().unwrap_or("").to_owned();
        tool_task.spawn(tools::transport::with_job(
            name.clone(),
            job_id,
            app.clone().call(
                sid.clone(),
                id.clone(),
                generation.clone(),
                name.clone(),
                args.clone(),
                pending_id.clone(),
                run["pending"]["policy_version"].as_u64().unwrap_or(0),
                call_cancel.clone(),
            ),
        ));
        // Build calls keep their broker-job path.
        let detachable = !matches!(name.as_str(), "v3_build_work" | "build_work");
        let grace =
            Duration::from_millis(app.runtime.read().await.scheduler.message_detach_grace_ms);
        let mut message_since: Option<std::time::Instant> = None;
        let joined = loop {
            tokio::select! {
                joined = tool_task.join_next() => break Some(joined),
                _ = cancel.cancelled(), if !call_cancel.is_cancelled() => call_cancel.cancel(),
                _ = tokio::time::sleep(Duration::from_millis(250)), if detachable => {
                    if app.message_pending(&run).await.unwrap_or(false) {
                        let since = *message_since.get_or_insert_with(std::time::Instant::now);
                        // "Send now" skips the grace period.
                        if since.elapsed() >= grace
                            || app.message_forced(&run).await.unwrap_or(false)
                        {
                            break None;
                        }
                    } else {
                        message_since = None;
                    }
                }
            }
        };
        let joined = match joined {
            Some(joined) => joined,
            None => {
                // A user message is waiting: answer it now and let the call finish in the
                // background. Its result reaches the model at a later step.
                let _guard = app.step_hold(&id).await;
                let current = app.run(&id).await?;
                if current["generation"] != *generation
                    || current["pending"]["id"] != pending_id
                    || current["pending"]["state"] != "executing"
                    || status(&current) != "running"
                {
                    call_cancel.cancel();
                    return Ok(std::ops::ControlFlow::Break(()));
                }
                match app
                    .background_detach_record(&current, &args, Value::Null)
                    .await?
                {
                    Some(task_id) => {
                        app.background_follow_detached(task_id.clone(), tool_task, call_cancel);
                        return Self::detached_result(app, current, &name, &args, id, &task_id)
                            .await
                            .map(held_none);
                    }
                    // No task capacity: keep waiting for the call as before.
                    None => {
                        drop(_guard);
                        tool_task.join_next().await
                    }
                }
            }
        };
        let result = match joined {
            Some(Ok(result)) => result,
            Some(Err(error)) => Err(tools::failure::task_error(Some(&error), tool_started)),
            None => Err(tools::failure::task_error(None, tool_started)),
        };
        let _guard = app.step_hold(&id).await;
        let mut run = app
            .run_reusing(&id, super::HeldRun::after_save(run, executing_counter))
            .await?;
        if run["generation"] != *generation
            || run["pending"]["id"] != pending_id
            || run["pending"]["state"] != "executing"
        {
            return Ok(std::ops::ControlFlow::Break(()));
        }
        let result = result.and_then(|outcome| {
            tools::outcome::stage(&mut run, &outcome.metadata)?;
            Ok(outcome.content)
        });
        // Stop/pause can commit while this child is completing. Retain evidence
        // for this exact attempt before reconciliation; observation never resumes it.
        if let Err(error) = &result {
            tools::failure::record(&mut run, error, None);
        }
        if status(&run) != "running" {
            if !terminal(status(&run))
                && matches!(name.as_str(), "v3_build_work" | "build_work")
                && args["action"] == "finish"
                && run["pending"]["state"] == "executing"
                && result
                    .as_ref()
                    .map_or(true, |value| value["status"] == "success")
            {
                // A pause or revocation may race the broker acknowledgement.
                // Keep the job reference; a queued receipt is not the final tool result.
                run["pending"]["external_job"] = json!({"kind":"v3_build",
                        "task_id":args["task_id"],"expected_inputs_sha256":args["expected_inputs_sha256"],
                        "job_id":result.as_ref().ok().map(|value|value["output"]["job_id"].clone()),
                        "submitted_at":now()});
                run["uncertain"] = json!(false);
                let restricted = run["error"] == "Cancelled by user"
                    || run["error"]
                        .as_str()
                        .unwrap_or("")
                        .starts_with("Access changed")
                    || app.shutoff().await?;
                run["status"] = json!(if restricted {
                    "stopped"
                } else {
                    "waiting_external"
                });
                app.save(&mut run).await?;
                return Ok(std::ops::ControlFlow::Break(()));
            }
            if result.is_err() {
                // Keep control timestamps and all result/replay state unchanged,
                // including terminal cancellation. Storage permits only safe evidence.
                let public = app.store.records().present_run(&run);
                app.store
                    .save_run_observed(&mut run, "run_status", &public)
                    .await?;
                return Ok(std::ops::ControlFlow::Break(()));
            }
            // An already committed result can resolve uncertainty without restarting the run.
            if Self::reconcile_late_tool_result(&mut run, result)? {
                app.save(&mut run).await?;
            }
            return Ok(std::ops::ControlFlow::Break(()));
        }
        let held;
        match result {
            Ok(value) => {
                if matches!(name.as_str(), "file_edit" | "file_write") {
                    super::recovery::note_queued_edit(&mut run, &name, &args, &pending_id, &value);
                }
                super::build_tasks::note_draft(&mut run, &name, &args, &value);
                if matches!(name.as_str(), "v3_build_work" | "build_work")
                    && value["status"] == "success"
                {
                    super::recovery::note_build_task(
                        app.store.records(),
                        &run,
                        &args["action"],
                        &value["output"],
                    )
                    .await;
                }
                if matches!(name.as_str(), "v3_build_work" | "build_work")
                    && value["status"] == "success"
                    && super::recovery::awaits_broker_job(&args["action"], &value["output"])
                {
                    // The broker owns the job across our own container replacement. It runs
                    // as a background task: the agent is free, and recovery follows the job
                    // and reports its end, or a slow or stalled stage, as a background notice.
                    let claims = value["output"]["status"] == "waiting_claims";
                    // A claim wait sends the task's refused edit again each poll, so the broker
                    // applies it at the task's turn instead of the agent redoing it.
                    let replay = if claims {
                        super::recovery::take_queued_edit(&mut run, &value["output"]["broker_id"])
                    } else {
                        Value::Null
                    };
                    run["pending"]["external_job"] = json!({"kind":"v3_build",
                            "task_id":args["task_id"],"expected_inputs_sha256":args["expected_inputs_sha256"],
                            "job_id":value["output"]["job_id"],"submitted_at":now(),
                            "claims_for":if claims { value["output"]["broker_id"].clone() } else { Value::Null },
                            "replay":replay});
                    super::recovery::note_build_job(app.store.records(), &run, &value["output"])
                        .await;
                    let external = run["pending"].clone();
                    // A direct call waits for its own result: its run follows the job.
                    let task = if super::outside::call(&run) {
                        None
                    } else {
                        app.background_detach_record(&run, &args, external).await?
                    };
                    if let Some(task_id) = task {
                        let call_id = run["pending"]["call_id"].as_str().unwrap_or("").to_owned();
                        tools::retry_guard::mark_running(
                            &mut run,
                            &name,
                            &args,
                            &call_id,
                            &task_id,
                            &A::retry(&name),
                        );
                        let job = value["output"]["job_id"].as_str().unwrap_or("unknown");
                        // call_id is the background call; broker_task_id and inputs_sha256 name the release.
                        let result = if claims {
                            json!({"status":"running","call_id":task_id,
                            "broker_id":value["output"]["broker_id"],"output":
                            "Your task is queued for its claims as a background call. At its \
                             turn the broker applies your refused edit itself when it still fits \
                             current source. You get a background notice when the task holds its \
                             claims (it says whether that edit was applied or which files to redo), \
                             or if it closes or is still queued after 2 hours. End your turn now: \
                             do not retry or poll."})
                        } else {
                            json!({"status":"running","call_id":task_id,"job_id":job,
                            "broker_task_id":args["task_id"],"inputs_sha256":args["expected_inputs_sha256"],
                            "output":format!(
                            "Broker job {job} is running as background call {task_id}. You get a \
                             background notice when it ends, and if a stage runs slow or stalls. End \
                             your turn now: do not poll or wait. Use build_work status only if the \
                             user asks how it is going, and build_work cancel to stop it.")})
                        };
                        Self::append_tool(&mut run, &result)?;
                        app.store
                            .save_run_observed(
                                &mut run,
                                "tool_result",
                                &json!({"run_id":id,"name":name,"result":result}),
                            )
                            .await?;
                        return Ok(std::ops::ControlFlow::Continue(None));
                    }
                    // No task capacity, or a direct call: wait on the job.
                    run["status"] = json!("waiting_external");
                    run["error"] = Value::Null;
                    app.save(&mut run).await?;
                    return Ok(std::ops::ControlFlow::Break(()));
                }
                // An uncertain result reaches the agent like any other; the repeat guard
                // keeps an identical call from blindly running again in this run.
                let call_id = run["pending"]["call_id"].as_str().unwrap_or("").to_owned();
                tools::retry_guard::record(
                    &mut run,
                    &name,
                    &args,
                    &call_id,
                    Some(&value),
                    &A::retry(&name),
                );
                Self::append_tool(&mut run, &value)?;
                let counter = app
                    .store
                    .save_run_observed_counted(
                        &mut run,
                        "tool_result",
                        &json!({"run_id":id,"name":name,"result":value}),
                    )
                    .await?;
                // RUN-SAVE A4: the step's next read can reuse this copy while the counter its
                // save read is still the run's counter.
                held = super::HeldRun::after_save(run, counter);
            }
            Err(_) => {
                if Self::preserve_restart_interruption(&app, &mut run).await? {
                    // Retain the pending call and its original call ID: startup retries a
                    // read and gives a cut-off write its outcome-unknown result.
                    return Ok(std::ops::ControlFlow::Break(()));
                }
                if matches!(name.as_str(), "v3_build_work" | "build_work")
                    && args["action"] == "finish"
                {
                    // The request may have reached the broker before the socket
                    // closed. Reconcile by task ID; never submit finish again. Mark that no
                    // broker reply came, so an open task with no job reads as unreachable.
                    run["pending"]["external_job"] = json!({"kind":"v3_build",
                            "task_id":args["task_id"],"expected_inputs_sha256":args["expected_inputs_sha256"],
                            "submitted_at":now(),"no_reply":true});
                    run["status"] = json!("waiting_external");
                    run["error"] = Value::Null;
                    app.save(&mut run).await?;
                    return Ok(std::ops::ControlFlow::Break(()));
                }
                // A definite refusal had no effect; the model receives an error and continues.
                if let Some(failure) =
                    tools::failure::refused_before_dispatch(&run["pending"]["failure"])
                {
                    let result = tools::failure::refused_result(&failure);
                    Self::append_tool(&mut run, &result)?;
                    app.store
                        .save_run_observed(
                            &mut run,
                            "tool_result",
                            &json!({"run_id":id,"name":name,"result":result}),
                        )
                        .await?;
                    return Ok(std::ops::ControlFlow::Continue(None));
                }
                // The model receives the failure and continues: a read returned nothing, and
                // a write's unknown outcome is recorded so an identical repeat is held.
                // Cancellation still settles through the interruption path.
                if tools::failure::interruption_reason(&run["pending"]["failure"]) != "cancelled" {
                    let retry = A::retry(&name);
                    let result = if A::is_read(&name) {
                        json!({"status":"error","error_kind":"read_failed",
                            "output":"The tool failed before returning a result; no data was returned. Check the arguments or try another tool."})
                    } else {
                        tools::retry_guard::outcome_unknown(&retry)
                    };
                    let result = tools::failure::with_cause(result, &run["pending"]["failure"]);
                    let call_id = run["pending"]["call_id"].as_str().unwrap_or("").to_owned();
                    tools::retry_guard::record(&mut run, &name, &args, &call_id, None, &retry);
                    Self::append_tool(&mut run, &result)?;
                    app.store
                        .save_run_observed(
                            &mut run,
                            "tool_result",
                            &json!({"run_id":id,"name":name,"result":result}),
                        )
                        .await?;
                    return Ok(std::ops::ControlFlow::Continue(None));
                }
                Self::commit_tool_transport_failure(&app, &mut run, &name).await?;
                return Ok(std::ops::ControlFlow::Break(()));
            }
        }
        Ok(std::ops::ControlFlow::Continue(held))
    }

    /// Advance one claimed run generation, rebuilding current context before model calls and retaining host authority over tool execution and publication.
    /// Count the model call `record_usage` just stored in the daily usage ledger (C5), with the
    /// run's usage feed flush when one is due. `paid`: the agent's payer is charged for the model
    /// that answered it (`usage_ledger::paid`). A failed write is logged, not retried: the call
    /// already happened and must not be repeated.
    async fn ledger_turn(
        app: &Self,
        access: &webagent_access::authority::LiveAccess,
        run: &Value,
        paid: bool,
    ) {
        if let Err(error) = crate::usage_ledger::record(
            ScopedStorage::application_pool(app.store.records()),
            access,
            crate::usage_ledger::Turn::latest(run, paid),
            run,
        )
        .await
        {
            tracing::warn!("Daily usage ledger not updated: {error}");
        }
    }

    async fn execute_run_inner(
        app: Self,
        id: String,
        generation: String,
        cancel: CancellationToken,
    ) -> Result<()> {
        // Bind actor authority from the sealed run even when recovery/direct callers
        // supply a storage-owner App. Conversation ownership never supplies identity.
        let mut app = app;
        let admitted = app.run(&id).await?;
        let requester = admitted["requester_user_id"]
            .as_str()
            .unwrap_or(app.store.current_user_id())
            .to_owned();
        let sid = admitted["session_id"]
            .as_str()
            .ok_or_else(|| anyhow!("Run session missing"))?;
        let access = app
            .chat
            .resolve(app.store.records(), sid, &requester)
            .await?;
        app.chat_actor = Some(requester);
        app.chat_access = Some(access);
        let mut context_accounting = context_accounting::ContextAccounting::default();
        // RUN-SAVE A4: the copy a tool step saved last, reused by the next read only while the
        // run's counter, read afresh there, still equals that save's.
        let mut held_run: Option<super::HeldRun> = None;
        // GATE-HOLD: the gate is let go for read-only windows of a model step's preparation
        // (`release_window`, `regain`). Restarts in a row: from the second the step keeps it.
        let gate = Arc::clone(&app.handles.gate);
        let mut restarts = 0u32;
        // Access checks in a row that could not be read.
        let mut unread_access = 0u32;
        // The same for the check right before a model or summary call.
        let mut unread_dispatch = 0u32;
        loop {
            // Reload validated declarations and bodies each step, before the gate (a file
            // read the gate never covered). A rejected source pauses accepted work; it cannot
            // reuse an earlier catalog grant. The dispatch fence re-checks bundle validity.
            let catalog = app.asset_catalog();
            let mut guard = Some(app.step_hold_on(&gate, &id).await);
            let mut hold = super::step_counters::Hold::start();
            let held_through = restarts >= 2;
            if restarts == 2 {
                super::step_counters::note(super::step_counters::Event::HeldThrough);
                restarts += 1;
            }
            // The run counter the open read-only window started from (`None`: gate held); set
            // by every `release_window` before a `regain` reads it.
            let mut open_window: Option<i64>;
            // Take the gate back after a window; a run written meanwhile starts the step again.
            macro_rules! regain_or_restart {
                ($app:expr, $part:ident) => {
                    if !$app
                        .regain(
                            &gate,
                            &id,
                            &mut open_window,
                            &mut guard,
                            &mut hold,
                            super::step_counters::Part::$part,
                        )
                        .await
                    {
                        restarts += 1;
                        continue;
                    }
                };
            }
            let mut run = app.run_reusing(&id, held_run.take()).await?;
            hold.mark(super::step_counters::Part::RunRead);
            if run["generation"] != generation || status(&run) != "running" {
                return Ok(());
            }
            match super::outside::next(&run) {
                super::outside::Next::Ordinary => {
                    if run["parked"] == true && run["pending"].is_null() && run["batch"].is_null() {
                        return app.finish_parked(run).await;
                    }
                }
                super::outside::Next::Execute => {}
                super::outside::Next::Finish => return app.finish_outside(run).await,
                super::outside::Next::Refuse => return app.refuse_outside(run).await,
            }
            // A summary call cut off by a restart or retry resumes as an ordinary model step.
            if run["phase"] == "compacting" {
                run["phase"] = json!("model");
            }
            if !app.chat.run_chat_exists(app.store.records(), &run).await? {
                return Ok(());
            }
            match catalog {
                Ok(catalog) => app.abilities = Arc::new(catalog),
                Err(error) => {
                    Self::pause_context_preparation(
                        &app,
                        &mut run,
                        &cancel,
                        "ability_catalog",
                        &error,
                    )
                    .await?;
                    return Ok(());
                }
            }
            // A drain (SIGTERM clears `ready`) pauses between steps; startup resumes it silently.
            if cancel.is_cancelled() || !app.ready.load(std::sync::atomic::Ordering::Acquire) {
                Self::preserve_restart_interruption(&app, &mut run).await?;
                return Ok(());
            }
            // Apply a composer choice before validating the next dispatch. This never
            // cancels/replays the model response or tool effects from the previous call.
            // A compaction-only run takes waiting messages only once its summary is done.
            if run["phase"] == "model" && run["compaction_only"] != true {
                if app.apply_steering(&mut run).await? {
                    context_accounting.reset();
                }
                match app
                    .native
                    .chat_model_preference(app.native_view(), &mut run)
                    .await
                {
                    Ok(true) => {
                        context_accounting.reset();
                        app.save(&mut run).await?;
                    }
                    Ok(false) => {}
                    Err(ref error) => {
                        tracing::warn!(
                            run_id=%id,
                            stage=super::bounded_model_authorization_failure_stage(error),
                            "Composer model preference could not be applied"
                        );
                        let waits = crate::balance_wait::wait_for(
                            ScopedStorage::application_pool(app.store.records()),
                            crate::ports::Records::current_user_id(app.store.records()),
                            &mut run,
                            error,
                        )
                        .await?;
                        if !waits {
                            run["status"] = json!("paused");
                            run["error"] = json!("Selected model unavailable; choose a permitted connected model and resume");
                        }
                        app.save(&mut run).await?;
                        return Ok(());
                    }
                }
            }
            let agent_id = run["agent_id"]
                .as_str()
                .unwrap_or("shared_default")
                .to_owned();
            // Shadow (stream B4): the revisions are read before this step's access inputs. Under
            // sampling the read is skipped when no check kind is due (`shadow_sampling`).
            let read_shadow =
                super::shadow_sampling::current().step_top(super::shadow_sampling::now_ms());
            super::revision_shadow::note_step_top(read_shadow);
            let shadow_vector = if read_shadow {
                Some(
                    app.revision_vector(
                        run["requester_user_id"]
                            .as_str()
                            .unwrap_or(app.store.current_user_id()),
                        run["session_id"].as_str().unwrap_or(""),
                        &agent_id,
                    )
                    .await,
                )
            } else {
                None
            };
            let access = app
                .chat
                .live_access(
                    app.store.records(),
                    run["requester_user_id"]
                        .as_str()
                        .unwrap_or(app.store.current_user_id()),
                    run["session_id"].as_str().unwrap_or(""),
                    &agent_id,
                )
                .await;
            match &access {
                Err(error) => tracing::warn!(
                    run_id=%id,
                    stage=super::bounded_model_authorization_failure_stage(error),
                    "Live model access check failed"
                ),
                Ok(access) if !access.admitted() => tracing::warn!(
                    run_id=%id,
                    stage="access_denied",
                    "Live model access check denied"
                ),
                _ => {}
            }
            // #432: the agent's owner is restricted. The run stops with a plain notice that does
            // not say why (docs/security-spec.md); it is not a failure.
            let unavailable = matches!(&access, Ok(access) if access.blocked.is_some());
            // The model grant is checked with the access just read (`CallContext`).
            let checked = match access {
                Ok(access) if access.admitted() => app
                    .run_model_grant_with(&run, &access)
                    .await
                    .map(|authorized| authorized.then_some(access)),
                Err(error) if super::access_unreadable(&error) => Err(error),
                _ => Ok(None),
            };
            let access = match checked {
                Ok(Some(access)) => access,
                Ok(None) => {
                    run["status"] = json!("stopped");
                    run["error"] = json!(if unavailable {
                        super::failure::AGENT_UNAVAILABLE
                    } else {
                        "Access changed; run stopped"
                    });
                    app.save(&mut run).await?;
                    return Ok(());
                }
                // An unreadable answer is no refusal: nothing runs, and the step starts again.
                Err(error) => {
                    if super::unread_access_stop(&mut run, &error, &mut unread_access) {
                        app.save(&mut run).await?;
                        return Ok(());
                    }
                    drop(guard.take());
                    tokio::select! {
                        () = cancel.cancelled() => {}
                        () = tokio::time::sleep(super::UNREAD_ACCESS_WAIT) => {}
                    }
                    continue;
                }
            };
            unread_access = 0;
            // The catalog loaded for this step above (`app.abilities`) goes with the clone.
            let mut app = app.clone();
            app.store = match app.store.for_agent(&agent_id).await {
                Ok(store) => store,
                Err(_) => {
                    run["status"] = json!("paused");
                    run["error"] = json!("Agent storage unavailable; review required");
                    app.save(&mut run).await?;
                    return Ok(());
                }
            };
            if app.shutoff().await? {
                run["status"] = json!("stopped");
                app.save(&mut run).await?;
                return Ok(());
            }
            let sid = run["session_id"]
                .as_str()
                .expect("a run has a session id")
                .to_owned();
            let fold_id = background_compaction::of_run(&run, &sid, app.store.current_user_id());
            // LOOP-CPU step counters: one more step preparation (counters only).
            super::step_counters::note(super::step_counters::Event::Preparation);
            hold.mark(super::step_counters::Part::Checks);
            // This step's access inputs, read once for context preparation (stream B4).
            let call_context = app
                .call_context(
                    &sid,
                    &agent_id,
                    run["requester_user_id"]
                        .as_str()
                        .unwrap_or(app.store.current_user_id()),
                    &access,
                )
                .await;
            // Auto-plus counting (docs/auto-plus.md) from the access and mode just read.
            crate::send_future(super::auto_plus::at_step(
                app.store.records(),
                &mut run,
                &access,
                call_context.as_ref(),
            ))
            .await;
            // Without a starting point this step (skipped, or no context) the run's older one
            // is dropped, so no check compares against it.
            let shadow_baseline = super::revision_shadow::step_baseline(
                &id,
                call_context
                    .as_ref()
                    .zip(shadow_vector)
                    .map(|(context, vector)| Self::shadow_baseline(context, vector, &run)),
            );
            let workflow_policy = match app.current_workflow_policy().await {
                Ok(policy) => policy,
                Err(_) => {
                    run["status"] = json!("paused");
                    run["error"] = json!("Invalid workflow policy; administrator review required");
                    app.save(&mut run).await?;
                    return Ok(());
                }
            };
            if run["ability_catalog_version"] != app.abilities.version() {
                run["loaded_abilities"] = json!([]);
                run["ability_catalog_version"] = json!(app.abilities.version());
                app.save(&mut run).await?;
            }
            hold.mark(super::step_counters::Part::Policy);
            if super::outside::call(&run) {
                // Second barrier before the model part (`outside::next` is the first).
                if run["phase"] != "tools" {
                    return app.refuse_outside(run).await;
                }
                app.journal_outside(&mut run).await?;
            }
            if run["phase"] == "model" {
                let optimization_before = digest(&json!([
                    run["optimization_checked"],
                    run["optimization_request"],
                    run["loaded_abilities"]
                ]));
                app.native
                    .optimization_prepare(app.native_view(), &sid, &mut run)
                    .await?;
                if optimization_before
                    != digest(&json!([
                        run["optimization_checked"],
                        run["optimization_request"],
                        run["loaded_abilities"]
                    ]))
                {
                    app.save(&mut run).await?;
                }
                if run.get("tool_context_state").is_none()
                    && run["requester_user_id"]
                        .as_str()
                        .unwrap_or(app.store.current_user_id())
                        != app.store.current_user_id()
                {
                    run["tool_context_state"] = json!({"clock":0,"entries":[]});
                }
                if run.get("tool_context_state").is_none() {
                    let session = app.store.get(&format!("session:{sid}")).await?;
                    run["tool_context_state"] = session
                        .as_ref()
                        .and_then(|s| s.get("tool_context_state"))
                        .cloned()
                        .unwrap_or_else(|| json!({"clock":0,"entries":[]}));
                }
                if app.background_collect(&mut run).await? {
                    context_accounting.reset();
                }
                // BACKUP STICK: start on the alias this session's last run ended on.
                if run["backup_stick_checked"] != json!(true) {
                    run["backup_stick_checked"] = json!(true);
                    let stick = app.store.get(&super::failure::stick_key(&sid)).await?;
                    if super::failure::apply_stick(&mut run, &stick.unwrap_or(Value::Null)) {
                        app.save(&mut run).await?;
                    }
                }
                // Older runs had no selection; bind once before any model dispatch.
                let selection = match run.get("provider_selection") {
                    Some(value) => provider::ProviderSelection::parse(value, X::default_model()),
                    None => app.selection().await,
                };
                let selection = match selection {
                    Ok(selection) => selection,
                    Err(_) => {
                        run["status"] = json!("paused");
                        run["error"] =
                            json!("Unsupported or invalid provider selection; review this run");
                        app.save(&mut run).await?;
                        return Ok(());
                    }
                };
                if run.get("provider_selection").is_none() {
                    run["provider_selection"] = selection.value();
                    app.save(&mut run).await?;
                }
                if run.get("instructions").is_none() {
                    run["instructions"] = json!(
                        app.assembled_agent_instructions(
                            app.store.records(),
                            run["agent_id"].as_str().unwrap_or("shared_default")
                        )
                        .await?
                    );
                    app.save(&mut run).await?;
                }
                if !crate::components::ready_all(
                    crate::ports::AgentMetadata::root(app.store.records()),
                    &cancel,
                )
                .await
                {
                    app.component_pause(&mut run).await?;
                    return Ok(());
                }
                if let Err(error) = app.hydrate_context(&mut run).await {
                    Self::pause_context_preparation(&app, &mut run, &cancel, "history", &error)
                        .await?;
                    return Ok(());
                }
                // Read-only window: the fence and the asset key read; nothing is written.
                open_window = app
                    .release_window(
                        &id,
                        &mut guard,
                        &mut hold,
                        super::step_counters::Part::Preparation,
                        held_through,
                    )
                    .await;
                let prepared_source_fence = match app.source_fence() {
                    Ok(value) => value,
                    Err(_) => {
                        regain_or_restart!(app, Preparation);
                        if Self::rebuild_context(&app, &mut run).await? {
                            continue;
                        }
                        return Ok(());
                    }
                };
                let prepared_asset_key = Self::dispatch_asset_key(
                    &app,
                    &sid,
                    &agent_id,
                    &run["loaded_abilities"],
                    &run["selected_tools"],
                    &run["loaded_skills"],
                    &run["optimization_request"],
                    run["requester_user_id"]
                        .as_str()
                        .unwrap_or(app.store.current_user_id()),
                    call_context.as_ref(),
                )
                .await?;
                // The run limits and the daily usage check are decided under the gate.
                regain_or_restart!(app, Preparation);
                // The requester's capability level sets the run limits (unset: no limit), met
                // with the agent owner's plan limits: the stricter of each applies.
                let runtime = &access.capability_level.runtime;
                let attempts = run["attempt"].as_u64().expect("run counters are numbers");
                if let Some(reason) = crate::workflow::run_limit_pause(
                    &mut run,
                    runtime,
                    &access.run_limits_of_plan(),
                    &access.owner_tier_id,
                    crate::now(),
                ) {
                    // Nobody can continue a hidden Chat designer run, so it ends instead of
                    // pausing: the page stops waiting and the next request runs at once.
                    run["status"] = json!(limit_status(&run));
                    run["error"] = json!(reason);
                    app.save(&mut run).await?;
                    return Ok(());
                }
                let max_attempts = u64::from(runtime.attempts());
                // C5: the daily usage limits of the requester's account level and of the agent
                // (administrators are never limited, nor is a call the agent's payer is charged
                // for). Over a limit the run pauses with the reason and gives its run slot back;
                // the owner continues it once the day has turned.
                let refused = if crate::usage_ledger::paid_step(&run, &access) {
                    None
                } else {
                    let pool = ScopedStorage::application_pool(app.store.records());
                    crate::usage_ledger::refusal(pool, &access).await?
                };
                if let Some(reason) = refused {
                    // The account's paused runs resume at the next UTC day through its
                    // `limit_resume` due row (due row first, then the run).
                    let pool = ScopedStorage::application_pool(app.store.records());
                    let account = crate::ports::Records::current_user_id(app.store.records());
                    crate::due::earlier(
                        pool,
                        account,
                        crate::due::LIMIT_RESUME,
                        crate::usage_ledger::next_reset(crate::now()),
                    )
                    .await?;
                    run["status"] = json!("paused");
                    run["error"] = json!(reason);
                    super::failure::begin_limit_wait(&mut run);
                    app.save(&mut run).await?;
                    return Ok(());
                }
                if attempts >= max_attempts {
                    run["status"] = json!("paused");
                    // Retries are reset by a completed reply, so any left mean this call's
                    // model kept failing.
                    if run["failover_state"]["retries"].as_u64().unwrap_or(0) > 0 {
                        super::failure::model_unreachable(
                            &mut run,
                            &format!(
                                "{attempts} of {max_attempts} model calls for this step used \
                                 (Runtime: attempts per turn)"
                            ),
                            webagent_models::model_selection::FailureKind::Protocol,
                        );
                    } else {
                        run["error"] = json!(format!(
                            "The model used all {attempts} calls for this step without a usable reply"
                        ));
                    }
                    app.save(&mut run).await?;
                    return Ok(());
                }
                hold.mark(super::step_counters::Part::Preparation);
                // Input hydrated before model steps had unique keys can hold results whose
                // calls were never saved; context projection rejects them.
                if let Some(input) = run["input"].as_array_mut() {
                    drop_orphan_outputs(input);
                }
                let (_, mut visibility, ability_state) = app
                    .ability_controls_in(
                        &sid,
                        run["requester_user_id"]
                            .as_str()
                            .unwrap_or(app.store.current_user_id()),
                        call_context.as_ref(),
                    )
                    .await?;
                // Every enabled schema is sent, so an ability needing a model role this agent
                // lacks is switched off here.
                app.hide_without_model_role(&agent_id, &mut visibility, &ability_state)
                    .await?;
                // Improvement Reports: this step's settings, then the friction the last tool
                // results showed, so the reports in this call's guidance are current. Whether
                // the user is an administrator is set here too: results of a parallel batch
                // reach this flush without passing the per-call gate that also sets it.
                run["task_admin"] = json!(own_admin_turn(
                    app.store.current_user_id(),
                    &run,
                    access.principal.administrator()
                ));
                run["improvement_settings"] = improvement_settings(&visibility);
                // This task's log lines count for the run's owner (docs/issue-reporting.md).
                webagent_issue_reporting::system::note_work_owner(
                    webagent_issue_reporting::system::run_owner(&run),
                );
                run["issue_nudge_off"] = json!(
                    !ability_on(&visibility, "issue_reporting", false)
                        || access.principal.role == access::Role::Guest
                        || run["task_admin"] != true
                );
                run["task_off"] = json!(task_list_off(&visibility, &access));
                Box::pin(Self::improvement_flush(&app, &mut run, &sid)).await;
                // Read-only window: schemas, gating and guidance are built from reads, and the
                // skill guidance read retries (sleeps) without the gate. The dispatch fence
                // re-checks all access inputs under the gate.
                open_window = app
                    .release_window(
                        &id,
                        &mut guard,
                        &mut hold,
                        super::step_counters::Part::Tools,
                        held_through,
                    )
                    .await;
                // LOOP-CPU fix 2: one read of what decides "installed" (drift, live module and
                // MCP names) for this step's selection, gates, description and guidance, so they
                // agree; the next step reads it again. Execution-time tool decisions read their own.
                let presence = app.abilities.step_presence();
                let ability_state = app.abilities.selected_state_in(
                    &visibility,
                    &ability_state,
                    &run["loaded_abilities"],
                    &presence,
                );
                let mode = app
                    .session_mode_in(&sid, app.actor(), call_context.as_ref())
                    .await?;
                // CONTEXT-ASSET-KEY: include full freshly resolved access (including
                // grants), live bundle validity, policy, visibility, loaded state and session mode.
                // Hash only in memory; never publish private grant data in reports.
                run["asset_revision"] = if app.abilities.published() {
                    app.abilities
                        .source_root()
                        .and_then(|p| p.parent())
                        .and_then(|p| p.file_name())
                        .and_then(|s| s.to_str())
                        .map(|s| json!(s))
                        .unwrap_or(Value::Null)
                } else {
                    Value::Null
                };
                // Tool schemas are built once for this step: bindings, gating and core tools.
                let all_schemas = app.abilities.all_schemas();
                // Plugin bindings are pinned now and stored on the run only for the tools
                // this step's answer calls (below), not for every tool on every save.
                let plugin_bindings = all_schemas
                    .iter()
                    .filter_map(|s| {
                        s["name"].as_str().and_then(|name| {
                            app.abilities
                                .plugin_binding(name)
                                .map(|binding| (name.to_owned(), binding))
                        })
                    })
                    .collect::<std::collections::BTreeMap<_, _>>();
                if let Some(fields) = run.as_object_mut() {
                    fields.remove("plugin_bindings");
                }
                let assembled_asset_key = prepared_asset_key;
                // Every enabled tool is decided below; gate them all in one pass.
                let gates = app.abilities.tool_gates_in(
                    &visibility,
                    &ability_state,
                    &run["loaded_abilities"],
                    &presence,
                );
                let schemas = super::offered::offered_tools(
                    &app,
                    &access,
                    run["agent_id"].as_str().unwrap_or("shared_default"),
                    &visibility,
                    all_schemas,
                    &gates,
                );
                let mut entries =
                    app.abilities
                        .catalog_with_in(&visibility, &ability_state, &presence);
                entries.retain_mut(|entry| {
                    app.filter_ability_entry_gated(&access, entry, &visibility, &gates)
                });
                let mut guidance_blocks = app.abilities.capability_guidance_in(
                    &entries,
                    &schemas,
                    &visibility,
                    &ability_state,
                    &run["loaded_abilities"],
                    &run["loaded_skills"],
                    &presence,
                );
                hold.mark(super::step_counters::Part::Tools);
                // A release elsewhere can change skills mid-read; retry before pausing the run.
                let mut guidance_read = Err(anyhow::anyhow!("Skill guidance unavailable"));
                for attempt in 0..3 {
                    guidance_read = app
                        .native
                        .own_skill_guidance(app.native_view(), &sid, &id)
                        .await;
                    if guidance_read.is_ok() {
                        break;
                    }
                    if attempt < 2 {
                        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                    }
                }
                match guidance_read {
                    Ok(blocks) => guidance_blocks.extend(blocks),
                    Err(error) => {
                        regain_or_restart!(app, SkillRead);
                        Self::pause_context_preparation(
                            &app,
                            &mut run,
                            &cancel,
                            "skill_guidance",
                            &error,
                        )
                        .await?;
                        return Ok(());
                    }
                }
                hold.mark(super::step_counters::Part::SkillRead);
                // ABILITY-PAGE SKILLS: the instructions keep each prompt-mode skill's text as
                // frozen at the session's first call or last major reorder, so the cache holds;
                // at a turn's start a skill loaded or changed since joins the history instead.
                // GATE-HOLD: the sync state is first read in the window (only this step writes
                // it, under the gate). A step that would change it takes the gate back and
                // reads and applies it again there, so what it writes is decided under the gate.
                let sync_key = super::skill_sync::key(&sid);
                // A run that goes on after a person's answer starts with steps already counted.
                let turn_start = (run["turns"].as_u64() == Some(0) || model_turn(&run) == 0)
                    && run["compaction_only"] != true;
                let stamp = format!("{id}-{}", run["input"].as_array().map_or(0, Vec::len));
                let unsynced = guidance_blocks.clone();
                let mut sync_state = app
                    .store
                    .get(&sync_key)
                    .await?
                    .and_then(|value| serde_json::from_value(value).ok());
                let (mut sync_rows, mut sync_changed) = super::skill_sync::apply(
                    &mut guidance_blocks,
                    &mut sync_state,
                    turn_start,
                    &stamp,
                );
                if sync_changed || !sync_rows.is_empty() {
                    regain_or_restart!(app, SkillRead);
                    guidance_blocks = unsynced;
                    sync_state = app
                        .store
                        .get(&sync_key)
                        .await?
                        .and_then(|value| serde_json::from_value(value).ok());
                    (sync_rows, sync_changed) = super::skill_sync::apply(
                        &mut guidance_blocks,
                        &mut sync_state,
                        turn_start,
                        &stamp,
                    );
                }
                if sync_changed {
                    app.store
                        .put(&sync_key, &serde_json::to_value(&sync_state)?)
                        .await?;
                }
                if !sync_rows.is_empty() {
                    if let Some(input) = run["input"].as_array_mut() {
                        input.extend(sync_rows);
                    }
                    app.save(&mut run).await?;
                }
                // Read-only window: provider profile, guidance, gate controls and the
                // compaction, cache and retention settings are read; a pause takes the gate back.
                // A window still open from the skill read stays open (no sync write was due).
                if open_window.is_none() {
                    open_window = app
                        .release_window(
                            &id,
                            &mut guard,
                            &mut hold,
                            super::step_counters::Part::Guidance,
                            held_through,
                        )
                        .await;
                }
                // A loaded skill's text is its load_skill result; it joins the skills only
                // once compaction has taken that result out of the history.
                let in_history = skills_in_history(&run["input"]);
                guidance_blocks.retain(|block| block.natural || !in_history.contains(&block.id));
                let menu = X::optimization_guidance(&run).to_owned();
                let profile_request = webagent_provider_contracts::RequestV1::Profile {
                    version: 1,
                    provider: crate::provider::projection_id(selection.provider),
                    model: selection.model.clone(),
                };
                let profile = match crate::components::provider_project(
                    crate::ports::AgentMetadata::root(app.store.records()),
                    &profile_request,
                    &cancel,
                )
                .await
                {
                    Ok(webagent_provider_contracts::ResultV1::Profile { profile, .. }) => profile,
                    Ok(_) => {
                        regain_or_restart!(app, Guidance);
                        Self::pause_context_preparation(
                            &app,
                            &mut run,
                            &cancel,
                            "provider_profile",
                            &anyhow::anyhow!("Unexpected profile result"),
                        )
                        .await?;
                        return Ok(());
                    }
                    Err(error) => {
                        regain_or_restart!(app, Guidance);
                        Self::pause_context_preparation(
                            &app,
                            &mut run,
                            &cancel,
                            "provider_profile",
                            &error,
                        )
                        .await?;
                        return Ok(());
                    }
                };
                let mut inclusion = app.abilities.context_inclusion(
                    &entries,
                    &schemas,
                    &visibility,
                    &ability_state,
                    &run["loaded_abilities"],
                    &run["loaded_skills"],
                );
                let mut gate_schemas = schemas;
                for schema in &mut gate_schemas {
                    if let Some(object) = schema.as_object_mut() {
                        object.remove("authorization");
                    }
                    let name = schema["name"].as_str().unwrap_or("");
                    if tool_execution::background_capable(name)
                        && tool_execution::resolve::<A>(&visibility, name)?.mode == "model"
                    {
                        schema["parameters"]["properties"]["_execution_mode"] = json!({"type":"string","enum":["foreground","background"],"description":"Return a durable background call id immediately when background is selected"});
                    }
                }
                let call_number = run["attempt"].as_u64().unwrap_or(0) + 1;
                // The mode's full guidance is in the history (set_execution_mode results);
                // mode_guidance.json picks what this step's guidance message adds: nothing, a
                // one-line status, or the full guidance. set_execution_mode uses the revision
                // recorded here when the agent changes the mode.
                let mut contributions = Vec::new();
                run["mode_revision_shown"] = mode["revision"].clone();
                let placement = webagent_context::defaults::mode_guidance();
                let label = mode["definition"]["label"].as_str().unwrap_or("Unknown");
                // The per-step guidance message: the mode's per-turn label, then its per-turn
                // guidance ("per_step" adds the full mode guidance before it).
                let turn = mode["definition"]["turn_guidance"]
                    .as_str()
                    .unwrap_or("")
                    .trim();
                let body = match placement.as_str() {
                    "per_step" => format!(
                        "Execution mode: {label}\n{}\n\n{turn}",
                        mode["definition"]["prompt"].as_str().unwrap_or("").trim()
                    ),
                    "both" => turn.to_owned(),
                    _ => String::new(),
                };
                let turn_label = mode["definition"]["turn_label"]
                    .as_str()
                    .unwrap_or("")
                    .trim();
                let mode_text = (!body.trim().is_empty()).then(|| {
                    if turn_label.is_empty() {
                        body.trim().to_owned()
                    } else {
                        format!("{turn_label} {}", body.trim())
                    }
                });
                if let Some(content) = mode_text {
                    contributions.push(context_input::Contribution {
                        id: "session_mode".into(),
                        source: "native_session_mode".into(),
                        lifetime: context_input::Lifetime::Call,
                        content,
                        turn: run["turns"].as_u64().unwrap_or(0),
                        call: call_number,
                    });
                }
                // Today's date and the requester's local time, for this call only (never saved).
                // The zone is read once per run, so an automation gets its requester's current
                // zone at each run.
                if !run["requester_time_zone"].is_string() || !run["requester_name"].is_string() {
                    let user = run["requester_user_id"].as_str().unwrap_or("").to_owned();
                    let profile = if user.is_empty() {
                        None
                    } else {
                        crate::ports::Records::requester_profile(app.store.records(), &user).await
                    };
                    super::local_time::remember(&mut run, profile.as_ref());
                }
                contributions.push(context_input::Contribution {
                    id: "local_time".into(),
                    source: "native_local_time".into(),
                    lifetime: context_input::Lifetime::Call,
                    content: super::local_time::line(
                        chrono::Utc::now(),
                        run["requester_time_zone"].as_str().unwrap_or(""),
                        run["requester_name"].as_str().unwrap_or(""),
                    ),
                    turn: run["turns"].as_u64().unwrap_or(0),
                    call: call_number,
                });
                // Other people are in this chat: whose words count as the owner's.
                if mode["shared"] == true {
                    contributions.push(context_input::Contribution {
                        id: "speakers".into(),
                        source: "native_speakers".into(),
                        lifetime: context_input::Lifetime::Call,
                        content: speakers::STANDING.into(),
                        turn: run["turns"].as_u64().unwrap_or(0),
                        call: call_number,
                    });
                }
                // A newly seen issue group gets one call-scoped chance to be explained.
                let review_entry = run["run_health"]["review_pending"].clone();
                if review_entry.is_null() {
                    tracing::warn!(
                        calls = run["run_health"]["calls"].as_u64().unwrap_or(0),
                        failed = run["run_health"]["failed"].as_u64().unwrap_or(0),
                        "review marker absent at turn start"
                    );
                }
                if let Some(entry) = review_entry.as_object() {
                    // Diagnostics ships with the optional Administrator pack; without it
                    // there is no agent_review tool to ask for.
                    let installed = app
                        .abilities
                        .tool_abilities("agent_review", &Value::Null, &Value::Null, &Value::Null)
                        .iter()
                        .any(|id| id == "diagnostics");
                    let prompted = REVIEW_PROMPTS_ENABLED
                        && installed
                        && access.ability_permission("diagnostics") != access::Permission::Off;
                    super::health::record_review_prompt(&mut run, prompted);
                    tracing::warn!(
                        prompted,
                        tool = entry["tool"].as_str().unwrap_or(""),
                        kind = entry["kind"].as_str().unwrap_or(""),
                        "review prompt for a newly seen issue group"
                    );
                    if prompted {
                        let field = |name: &str| entry[name].as_str().unwrap_or("").to_owned();
                        let request = format!(
                            "Before you continue: this is a new issue group (tool {}, class {}, kind {}, template \"{}\"). Call agent_review with those four values exactly and a note saying what you were trying to do, what you expected, and what would have prevented it. If you cannot tell why it happened, say so in the note. This is asked once.",
                            field("tool"), field("class"), field("kind"), field("template")
                        );
                        // The request rides on the failed tool's result, which this call sends
                        // for the first time; a call note is only the fallback.
                        if !attach_review_request(&mut run, &field("tool"), &request) {
                            contributions.push(context_input::Contribution {
                                id: "review_entry".into(),
                                source: "native_review_entry".into(),
                                lifetime: context_input::Lifetime::Call,
                                content: request,
                                turn: run["turns"].as_u64().unwrap_or(0),
                                call: call_number,
                            });
                        }
                    }
                    run["run_health"]["review_pending"] = Value::Null;
                }
                // GATE-INJECTION: Rust reads validated gate JSON and adds trusted
                // call-scoped guidance. The model sees private control schemas, but
                // their replies return to Rust for validation and durable storage.
                let before_model =
                    gate_registry::selected(&workflow_policy, workflow::Checkpoint::ModelDispatch)?;
                let agent_visibility =
                    gate_controls::agent_visibility(app.store.records(), &agent_id).await?;
                let promotion_mode = promotion_mode(
                    &run,
                    before_model
                        .iter()
                        .any(|item| item.id == gate_registry::MESSAGE_VISIBILITY),
                    agent_visibility.mode,
                );
                // The publish tool is offered the same way whether or not every message is
                // promoted (no schema change when the toggle flips); its guidance is part of
                // the mode's per-turn guidance.
                if promotion_mode != gate_controls::PromotionMode::None {
                    let config = gate_registry::visibility_config()?;
                    gate_schemas.push(gate_controls::working_schema(&config));
                }
                let before_publication =
                    gate_registry::selected(&workflow_policy, workflow::Checkpoint::Publication)?;
                if before_publication
                    .iter()
                    .any(|item| item.id == gate_registry::CLOSING_STATUS)
                {
                    // Agent Identity selects whether the status runs and which parts it requires.
                    let closing =
                        gate_controls::agent_closing(app.store.records(), &agent_id).await?;
                    // A final reply reuses these settings for its status.
                    run["closing_settings"] = serde_json::to_value(&closing)?;
                }
                hold.mark(super::step_counters::Part::Guidance);
                // COMPACTION CONFIG: reread the app file at each call boundary, then the agent's
                // agent-wide settings (the Model page's card) and the running model's row there:
                // its trigger, ceiling, output allowance, cache timeout and summarizer (D4, D5).
                // Published changes apply from the next call (D23). Held through planning and
                // summary validation for this call.
                let defaults = match context_compaction::Config::read(&app.compaction_config_path) {
                    Ok(config) => config,
                    Err(error) => {
                        regain_or_restart!(app, Settings);
                        run["status"] = json!("paused");
                        run["error"] = json!(format!("Invalid context-compaction.json: {error}"));
                        app.save(&mut run).await?;
                        return Ok(());
                    }
                };
                let thresholds =
                    context_compaction::agent_thresholds(app.store.records(), &agent_id).await;
                let keep_alive = thresholds
                    .as_ref()
                    .ok()
                    .and_then(Option::as_ref)
                    .and_then(|settings| settings.keep_alive)
                    .is_some_and(|settings| settings.enabled);
                let fold_when_cache_lost = thresholds
                    .as_ref()
                    .ok()
                    .and_then(Option::as_ref)
                    .is_none_or(|settings| settings.fold_when_cache_lost);
                let candidate_index = run["failover_state"]["candidate_index"]
                    .as_u64()
                    .unwrap_or(0) as usize;
                let entry_id = run["selection_plan"]["candidates"][candidate_index]["entry_id"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                let row = app
                    .models()
                    .agent_model_catalog(&agent_id)
                    .await?
                    .agent_models
                    .get(&agent_id)
                    .and_then(|roster| roster.compaction.get(&entry_id).cloned())
                    .unwrap_or_default();
                let window = webagent_models::compaction::ModelWindow::of(
                    selection.provider,
                    &selection.model,
                    &selection.model,
                )
                // An adopted catalog model: the Model Catalog's limits as the plan pinned them
                // from the published catalog.
                .with_catalog(
                    serde_json::from_value::<webagent_models::compaction::ModelCompaction>(
                        run["selection_plan"]["candidates"][candidate_index]["platform"]["entry"]
                            ["compaction"]
                            .clone(),
                    )
                    .ok()
                    .as_ref(),
                );
                // The agent-wide ceiling, output reservation and trigger share apply to every
                // model; a row's own trigger and lower ceiling stand.
                let agent_wide = thresholds
                    .as_ref()
                    .ok()
                    .and_then(Option::as_ref)
                    .map(context_compaction::AgentThresholds::agent_wide)
                    .unwrap_or_default();
                let limits = webagent_models::compaction::limits(
                    Some(&row),
                    &window,
                    defaults.output_tokens,
                    &agent_wide,
                );
                // The agent's row with the catalog's values in its blanks (the cache timeout).
                let row = window.row(Some(&row));
                let applied = thresholds.and_then(|settings| {
                    settings
                        .unwrap_or_else(|| {
                            context_compaction::AgentThresholds::from_defaults(&defaults)
                        })
                        .apply(&defaults, limits.as_ref())
                });
                let mut compaction_config = match applied {
                    Ok(config) => config,
                    // A model whose window or row no longer holds the agent's tail and summary
                    // pauses with a clear message (D18).
                    Err(_) => {
                        regain_or_restart!(app, Settings);
                        run["status"] = json!("paused");
                        run["error"] = json!(format!(
                            "Compaction settings do not fit {}: the verbatim tail plus the summary \
                             allowance must stay below its summary trigger. An agent manager can \
                             fix this on the agent's Model page; then resume",
                            selection.model
                        ));
                        app.save(&mut run).await?;
                        return Ok(());
                    }
                };
                // Thresholds count provider tokens: convert them with this model's measured ratio.
                compaction_config.bytes_per_token = bytes_per_token(&run, &selection);
                // The row's cache timeout wins over the model's provider setting.
                let timeout = Duration::from_secs(
                    60 * row.cache_timeout_minutes.unwrap_or_else(|| {
                        webagent_models::providers::cache_timeout_minutes(
                            selection.provider,
                            &selection.model,
                        )
                    }),
                );
                // CACHE WARMTH (D14-D16): whether this model made the chat's last call within
                // its cache timeout. The chat's stored last call decides, since every loop process
                // writes and reads it; without one this process's calls do, and a chat older than
                // that record falls back to its other runs' last activity.
                let model_key = super::cache_estimate::model_key(&selection.value());
                let stored_call = app
                    .store
                    .get(&super::cache_estimate::stored_key(&sid))
                    .await?;
                let mut warmth = super::cache_estimate::decide(
                    stored_call.as_ref(),
                    &sid,
                    &model_key,
                    crate::now(),
                    timeout,
                );
                // A Fork or Undo since the last call may have lost the cache (see
                // `cache_estimate::history_change`); the next model call's record replaces it.
                if let Some(lost) = stored_call.as_ref().and_then(|stored| {
                    super::cache_estimate::history_change(
                        stored,
                        selection.provider.is_bridge(),
                        selection.provider.bridge_session_copy(),
                    )
                }) {
                    warmth = lost;
                }
                if warmth == Warmth::Unknown {
                    let last_at = app.store.last_other_run_at(&sid, &id).await?;
                    warmth =
                        match super::cache_estimate::stored_idle(last_at, crate::now(), timeout) {
                            Some(reason) => Warmth::Lost(reason),
                            None => Warmth::Cold,
                        };
                }
                // CACHE LOST: record the loss once; with the agent's setting on, Compaction folds
                // before this model's first call (D15), then the reorder below clears it. A
                // compaction-only run makes no model call, so it has no cache to lose.
                if let Warmth::Lost(reason) = warmth {
                    if run["cache_lost"].is_null() && run["compaction_only"] != true {
                        run["cache_lost"] = json!({"reason":reason,"fold":fold_when_cache_lost});
                    }
                }
                // SUMMARIZER (D14): the running model writes a summary only from its warm cache,
                // when its row allows it and it can fork its own session; every other fold is
                // the Compaction model's.
                let self_summary = warmth == Warmth::Warm
                    && row.summarizer == ModelSummarizer::SelfWithinCache
                    && (!selection.provider.is_bridge() || selection.provider.bridge_forks());
                // Project replay only: retain the original journal/input and live policy authority.
                let retention_policy =
                    match crate::tool_output::effective(app.store.records(), &agent_id).await {
                        Ok(policy) => policy,
                        Err(_) => {
                            regain_or_restart!(app, Settings);
                            run["status"] = json!("paused");
                            run["error"] = json!("Invalid tool output policy; review Identity");
                            app.save(&mut run).await?;
                            return Ok(());
                        }
                    };
                let retention_prompts = match crate::tool_output::Prompts::read_at(
                    crate::ports::AgentMetadata::root(app.store.records()),
                    app.abilities.source_root(),
                ) {
                    Ok(prompts) => prompts,
                    Err(_) => {
                        regain_or_restart!(app, Settings);
                        run["status"] = json!("paused");
                        run["error"] =
                            json!("Invalid tool output prompts; review app prompts configuration");
                        app.save(&mut run).await?;
                        return Ok(());
                    }
                };
                regain_or_restart!(app, Settings);
                run["tool_context_policy"] = serde_json::to_value(&retention_policy)?;
                if app
                    .restore_retained(&sid, &agent_id, &mut run, &retention_policy)
                    .await?
                {
                    context_accounting.reset();
                }
                crate::tool_output::synchronize(&mut run, &retention_policy);
                if retention_policy.enabled {
                    // A gate tool has no skill file: its guidance rides in its description,
                    // sent only while retention is on, instead of a note on every call.
                    let mut schema = crate::tool_output::schema();
                    schema["description"] = json!(format!(
                        "{} {}",
                        schema["description"].as_str().unwrap_or_default(),
                        retention_prompts.guidance.trim()
                    ));
                    gate_schemas.push(schema);
                }
                // Read-only window: dedup computes the projected history on this run copy and
                // capability preparation reads; the gate is taken back before dedup's save, which
                // writes only when the run's counter is still the one this copy was read at.
                open_window = app
                    .release_window(
                        &id,
                        &mut guard,
                        &mut hold,
                        super::step_counters::Part::Settings,
                        held_through,
                    )
                    .await;
                let (retention_input, dedup_changed) = match app
                    .dedup_compute_bounded(
                        &mut run,
                        compaction_config.tool_result_preview_bytes,
                        compaction_config.dedup_max_output_bytes,
                        &cancel,
                    )
                    .await
                {
                    Ok((input, changed)) => (Some(input), changed),
                    Err(error) => {
                        regain_or_restart!(app, Settings);
                        app.pause_dedup(&mut run, &error).await?;
                        return Ok(());
                    }
                };
                if retention_input.is_some() {
                    context_accounting.reset();
                }
                let capability = match app
                    .prepare_capability(
                        &run,
                        &gate_schemas,
                        guidance_blocks,
                        menu,
                        &assembled_asset_key,
                        &cancel,
                    )
                    .await
                {
                    Ok(value) => value,
                    Err(error) => {
                        regain_or_restart!(app, Settings);
                        if dedup_changed {
                            app.save(&mut run).await?;
                        }
                        Self::pause_context_preparation(
                            &app,
                            &mut run,
                            &cancel,
                            "capability",
                            &error,
                        )
                        .await?;
                        return Ok(());
                    }
                };
                regain_or_restart!(app, Settings);
                if dedup_changed {
                    app.save(&mut run).await?;
                }
                if let Some(base) = inclusion.iter_mut().find(|entry| entry.id == "base") {
                    for asset in capability.inclusion.iter().filter(|asset| {
                        asset.kind == webagent_capability_contracts::GuidanceKind::Own
                    }) {
                        base.guidance_bytes += if asset.included {
                            asset.content_bytes
                        } else {
                            0
                        };
                        base.skills.push(abilities::SkillInclusion {
                            kind: "own".into(),
                            id: asset
                                .id
                                .strip_prefix("own:base:")
                                .unwrap_or(&asset.id)
                                .into(),
                            mode: "on_request".into(),
                            included: asset.included,
                            content_bytes: if asset.included {
                                asset.content_bytes
                            } else {
                                0
                            },
                            reason: if asset.included {
                                "included"
                            } else {
                                "on_request"
                            }
                            .into(),
                        });
                    }
                }
                run["ability_context"] = serde_json::to_value(abilities::AbilityContext {
                    turn: run["turns"].as_u64().unwrap_or(0),
                    call: call_number,
                    abilities: inclusion.clone(),
                })?;
                hold.mark(super::step_counters::Part::Settings);
                // LONG-RUN S4: placement only reads the history, so it borrows the projected
                // history dedup just built (always present: dedup's error ends the step) instead
                // of copying it. Only without one is the run's own history copied, since
                // `project_context` below also changes the run.
                let owned_history;
                let placement_history: &[Value] = match retention_input.as_deref() {
                    Some(projected) => projected,
                    None => {
                        owned_history = run["input"]
                            .as_array()
                            .expect("run input is an array")
                            .to_vec();
                        &owned_history
                    }
                };
                // The model's copy marks its earlier messages private or published before
                // projection; assembly and compaction keep the stored history, and count the
                // label bytes as projection extras below.
                let labelled_history;
                let mut label_bytes = 0;
                let placement_history: &[Value] = match crate::agent_output::read() {
                    Ok(output) if output.history_labels.enabled => {
                        let mut history = placement_history.to_vec();
                        let labels = &output.history_labels;
                        label_bytes = crate::output::label_history(
                            &mut history,
                            &output.publish_tool.name,
                            &labels.private,
                            &labels.published,
                        );
                        labelled_history = history;
                        &labelled_history
                    }
                    _ => placement_history,
                };
                let placement_identity = context_input::CallIdentity {
                    turn: run["turns"].as_u64().unwrap_or(0),
                    call: call_number,
                };
                let projection = match app
                    .project_context(
                        &mut run,
                        &capability,
                        &profile,
                        &gate_schemas,
                        placement_history,
                        &contributions,
                        placement_identity,
                        &cancel,
                        call_context.as_ref(),
                    )
                    .await
                {
                    Ok(value) => value,
                    Err(error) => {
                        eprintln!(
                            "Projection history for run {}: {}",
                            run["id"].as_str().unwrap_or("unknown"),
                            history_shape(placement_history)
                        );
                        Self::pause_context_preparation(
                            &app,
                            &mut run,
                            &cancel,
                            "projection",
                            &error,
                        )
                        .await?;
                        return Ok(());
                    }
                };
                let crate::context_assets::Working {
                    instructions,
                    guidance,
                    input: projected_input,
                    schemas: ordered_schemas,
                    extra_json_bytes,
                    contributions_projected,
                    instruction_parts,
                } = projection;
                gate_schemas = ordered_schemas;
                context_accounting.projection_extra_bytes = extra_json_bytes + label_bytes;
                context_accounting.contributions_projected = contributions_projected;
                // MODEL-CONTEXT-CEILING: runtime profiles bound the entire envelope;
                // compaction JSON still owns folding policy and summary reserves.
                // The provider counts the requested output against the same window, so the
                // call's output allowance is reserved here too. The row's ceiling stands in
                // for the window: request and reply together never pass it.
                let context_tokens = limits
                    .map(|limits| limits.ceiling_tokens)
                    .or_else(|| {
                        webagent_models::providers::context(selection.provider, &selection.model)
                    })
                    .unwrap_or(1_048_576);
                let output_budget = compaction_config
                    .output_tokens
                    .unwrap_or(64_000)
                    .min(
                        webagent_models::providers::max_output(
                            selection.provider,
                            &selection.model,
                        )
                        .unwrap_or(usize::MAX),
                    )
                    .min(context_tokens.saturating_sub(16_384).max(1_024));
                let summary_output = (compaction_config.max_summary_bytes / 4).clamp(1_024, 65_536);
                let output_reserve = output_budget
                    .max(summary_output)
                    .min(context_tokens.saturating_sub(8_192));
                let model_ceiling = config::Config::<C>::read(&app.runtime_path)?
                    .context
                    .ceiling_with(&selection, output_reserve)?
                    .min(workflow_policy.max_context_bytes)
                    // The ceiling less this call's own reply: a summary reply has its own call.
                    .min(
                        compaction_config.token_bytes(context_tokens.saturating_sub(output_budget)),
                    )
                    // Never past the largest request the model accepts (its published input
                    // limit, whatever output reservation the row or agent sets).
                    .min(
                        compaction_config
                            .token_bytes(limits.map_or(usize::MAX, |limits| limits.input_tokens)),
                    );
                // BACKGROUND COMPACTION: between the trigger and the ceiling a summary runs
                // beside the main call, so the main call assembles with the ceiling as its
                // fold limit. The model's hard limit (`model_ceiling`) still bounds both.
                let background = compaction_config.ceiling() > compaction_config.trigger_tokens;
                // The limits this call follows, for the context panel: recorded before a summary
                // may be needed, so a changed limit shows even when that summary fails.
                run["context_controls"] = json!({"trigger_tokens":compaction_config.trigger_tokens,"tail_tokens":compaction_config.tail(),"tail_percent":compaction_config.tail_percent,"tail_floor_tokens":compaction_config.tail_floor_tokens,"characters_per_token":compaction_config.characters_per_token,"bytes_per_token":compaction_config.bytes_per_token,
                    "ceiling_tokens":compaction_config.ceiling(),"merge_tokens":compaction_config.merge_threshold(),"merge_floor_tokens":compaction_config.merge_floor_tokens,"merge_percent":compaction_config.merge_percent,"min_fold_tokens":compaction_config.min_fold_tokens,
                    "summary_tokens":compaction_config.summary_tokens,"summarizer":compaction_config.summarizer,
                    "output_reserve_tokens":output_reserve,"context_tokens":context_tokens});
                // HARD-LIMIT FORK: with the same-model setting, a history past the configured
                // ceiling is summarized from a fork too. This pass assembles against the
                // model's own limit, starts that summary and waits for it.
                let hard_limit_fork = run["hard_limit_fork"] == "trying";
                // CONTEXT-LIMIT FOLD: a provider rejection for its window gets one forced fold
                // (almost everything before the tail) and a resend, bounded per run.
                let context_limit_fold = run["context_limit_fold"] == true;
                if context_limit_fold {
                    run["context_limit_fold"] = Value::Null;
                }
                let assembly_compaction = if context_limit_fold {
                    let mut forced = compaction_config.at_ceiling();
                    forced.trigger_tokens = forced
                        .tail()
                        .saturating_add(forced.summary_tokens)
                        .saturating_add(1_000);
                    forced.ceiling_tokens = Some(forced.trigger_tokens);
                    context_compaction::Config(forced)
                } else if hard_limit_fork {
                    let mut at_model = compaction_config.at_ceiling();
                    let tokens = model_ceiling / compaction_config.token_bytes(1).max(1);
                    at_model.trigger_tokens = tokens;
                    at_model.ceiling_tokens = Some(tokens);
                    context_compaction::Config(at_model)
                } else if background {
                    context_compaction::Config(compaction_config.at_ceiling())
                } else {
                    compaction_config.clone()
                };
                let job_key = background_compaction::key(&fold_id);
                let mut job = app.store.get(&job_key).await?.unwrap_or(Value::Null);
                // A job this process does not run was cut off by a restart; record it and let
                // the trigger plan a fresh one. A failed job never stops the run.
                if job["state"] == "running" && background_compaction::running(&fold_id).is_none() {
                    job["state"] = json!("failed");
                    job["error"] = json!("Background summary interrupted by a restart");
                }
                if job["state"] == "failed" {
                    let step = job["step"].as_str().unwrap_or("compaction:0").to_owned();
                    compaction_result(
                        &mut run,
                        &step,
                        json!({"error":job["error"],"summarizer":job["summarizer"],
                            "mode":"background"}),
                    );
                    // After a failed self-summary the next summary is Compaction's. A requested
                    // fold (the agent's task fold, `/compact`) is queued again so Compaction retries
                    // it now; the user sees a failure only when Compaction fails too.
                    let same_model = job["summarizer"] == "self";
                    let request_key = background_compaction::request_key(&fold_id);
                    let retried = same_model
                        && job["reason"] == "requested"
                        && match app.store.get(&request_key).await? {
                            Some(mut request) if request["state"] == "started" => {
                                request["state"] = json!("pending");
                                app.store.put(&request_key, &request).await?;
                                true
                            }
                            _ => false,
                        };
                    if !retried {
                        run["compaction_only_note"] = json!(format!(
                            "Compaction failed ({}); the conversation is unchanged.",
                            job["error"].as_str().unwrap_or("summary unavailable")
                        ));
                    }
                    // A failed bridge fork counts toward `fork_attempts`; any other outcome
                    // keeps the count as it was.
                    let failures =
                        job["fork_failures"].as_u64().unwrap_or(0) + u64::from(job["fork"] == true);
                    // A summary refused for its length was paid for.
                    if job["usage"].is_object() {
                        X::record_usage(&mut run, &json!({"usage": job["usage"]}));
                        record_compaction_usage(
                            &mut run,
                            job["entry_id"].as_str().unwrap_or_default(),
                            job["model"].as_str().unwrap_or_default(),
                            job["connection_owner_id"].as_str().unwrap_or_default(),
                        );
                        let paid = access.owner_catalog.charged && job["catalog"] == true;
                        Self::ledger_turn(&app, &access, &run, paid).await;
                    }
                    job = json!({"state":"idle","compaction_next":same_model,
                        "fork_failures":failures});
                    app.store.put(&job_key, &job).await?;
                }
                // BACKGROUND COMPACTION RESULT: history is append-only, so the plan made at
                // the trigger still applies here; its digest rejects a changed prefix.
                if job["state"] == "done" {
                    let step = job["step"].as_str().unwrap_or("compaction:0").to_owned();
                    let summary = job["summary"].as_str().unwrap_or_default().to_owned();
                    let applied =
                        serde_json::from_value::<context_compaction::Plan>(job["plan"].clone())
                            .map_err(anyhow::Error::from)
                            .and_then(|plan| {
                                let history = retention_input.as_deref().unwrap_or(
                                    run["input"].as_array().expect("run input is an array"),
                                );
                                context_compaction::apply_summary(history, &plan, &summary)
                                    .map(|compacted| (plan, compacted))
                            });
                    let outcome = json!({"summarizer":job["summarizer"],"mode":"background",
                        "cached_input_tokens":job["cached_input_tokens"]});
                    app.store.put(&job_key, &json!({"state":"idle"})).await?;
                    match applied {
                        Ok((plan, compacted)) => {
                            let mut outcome = outcome;
                            outcome["summary"] = json!(summary);
                            compaction_result(&mut run, &step, outcome);
                            X::record_usage(&mut run, &json!({"usage": job["usage"]}));
                            record_compaction_usage(
                                &mut run,
                                job["entry_id"].as_str().unwrap_or_default(),
                                job["model"].as_str().unwrap_or_default(),
                                job["connection_owner_id"].as_str().unwrap_or_default(),
                            );
                            let paid = access.owner_catalog.charged && job["catalog"] == true;
                            Self::ledger_turn(&app, &access, &run, paid).await;
                            run["input"] = json!(compacted);
                            Self::mark_fold_cache_loss(&mut run, &selection);
                            run["tool_result_projection"]["rebase"] = json!(true);
                            context_accounting.reset();
                            run["compactions"] =
                                json!(run["compactions"].as_u64().unwrap_or(0) + 1);
                            run["updated_at"] = json!(now());
                            let segment_id = format!(
                                "{}-{}",
                                id,
                                run["compactions"]
                                    .as_u64()
                                    .expect("run counters are numbers")
                            );
                            app.store
                                .save_run_observed(
                                    &mut run,
                                    "context_compacted",
                                    &json!({"run_id":id,"source_digest":plan.source_digest,
                                        "segment_id":segment_id,"source":plan.source,
                                        "dropped_items":plan.drop_until,
                                        "merge":plan.kind == context_compaction::PlanKind::Merge,
                                        "summary_bytes":summary.len()}),
                                )
                                .await?;
                            continue;
                        }
                        Err(error) => {
                            let mut outcome = outcome;
                            outcome["error"] = json!(format!("Summary no longer applies: {error}"));
                            compaction_result(&mut run, &step, outcome);
                            run["compaction_only_note"] = json!(
                                "Compaction failed (the summary no longer applies); the \
                                 conversation is unchanged."
                            );
                        }
                    }
                }
                hold.mark(super::step_counters::Part::Projection);
                let assembly_request = context_input::Request {
                    history: retention_input
                        .as_deref()
                        .unwrap_or(run["input"].as_array().expect("run input is an array")),
                    base: &instructions,
                    guidance: &guidance,
                    schemas: &gate_schemas,
                    contributions: &contributions,
                    identity: context_input::CallIdentity {
                        turn: run["turns"].as_u64().unwrap_or(0),
                        call: run["attempt"].as_u64().unwrap_or(0) + 1,
                    },
                    selection: &selection,
                    max_bytes: model_ceiling,
                    compaction: &assembly_compaction,
                };
                if !crate::components::ready_all(
                    crate::ports::AgentMetadata::root(app.store.records()),
                    &cancel,
                )
                .await
                {
                    app.component_pause(&mut run).await?;
                    return Ok(());
                }
                let prepared = crate::components::prepare(
                    crate::ports::AgentMetadata::root(app.store.records()),
                    &run,
                    assembly_request,
                    &mut context_accounting,
                    &cancel,
                )
                .await;
                let assembly_diagnostic =
                    app.native
                        .assembly(app.store.records(), &run, &assembly_request, &prepared);
                let assembled = match prepared {
                    Ok(prepared) => prepared,
                    Err(error) => {
                        if let Some(report) = assembly_diagnostic {
                            run["latest_context_assembly"] = report;
                        }
                        if error.downcast_ref::<context_assembly::Failure>().is_none() {
                            if app.end_too_large(&mut run, &error).await? {
                                return Ok(());
                            }
                            app.component_pause(&mut run).await?;
                            return Ok(());
                        }
                        let (code, stage) = context_assembly::failure_code(&error);
                        // A budget or configuration fault, not a pause: the run ends
                        // failed and a new message (or resume) starts over.
                        run["status"] = json!("failed");
                        run["error"] = json!(assembly_failure_message(
                            code,
                            stage,
                            &run["latest_context_assembly"]["report"],
                            &assembly_compaction,
                        ));
                        let proposed = (code == "trigger_overhead_exceeds_budget")
                            .then(|| {
                                trigger_remedy(
                                    &run["latest_context_assembly"]["report"],
                                    &assembly_compaction,
                                )
                            })
                            .flatten();
                        if let Some(to) = proposed {
                            // Only an agent operator may approve; anyone else's chat says
                            // an operator was notified through the staff message store.
                            let operator = agent_operator(&access);
                            // The fix raises the trigger of the model this run is on (its row).
                            run["context_remedy"] = json!({"kind":"raise_compaction_trigger",
                                "agent_id":agent_id,"entry_id":entry_id,"model":selection.model,
                                "from_tokens":assembly_compaction.trigger_tokens,
                                "to_tokens":to,"state":"proposed","operator_notified":!operator});
                            if !operator {
                                if let Err(error) = notify_trigger_operators(
                                    app.store.records(),
                                    &run,
                                    &agent_id,
                                    &selection.model,
                                    (assembly_compaction.trigger_tokens, to),
                                )
                                .await
                                {
                                    tracing::warn!(run_id=%id, "Operator notice not saved: {error}");
                                    run["context_remedy"]["operator_notified"] = json!(false);
                                }
                            }
                        }
                        app.save(&mut run).await?;
                        return Ok(());
                    }
                };
                hold.mark(super::step_counters::Part::Assembly);
                // CACHE-LOST FOLD (D15): before this model's first call after its cache was lost,
                // Compaction folds everything before the verbatim tail. It never counts as the
                // run's one emergency fold (D17). With too little to fold, the history stays and
                // the reorder below clears the loss.
                let mut fold_reason = if context_limit_fold {
                    "context_limit"
                } else {
                    "automatic"
                };
                // The fold is an optimization: without a usable Compaction model it is skipped and
                // the reorder still runs (only a fold the history needs pauses for Compaction).
                // A history already over the limit folds once, to the tail, not twice.
                let cache_lost_fold = run["cache_lost"]["fold"] == true
                    && !context_limit_fold
                    && background_compaction::running(&fold_id).is_none()
                    && role_dispatch_run(&run, ModelRole::Compaction).is_ok();
                let assembled = match assembled {
                    assembled if cache_lost_fold => {
                        let history = retention_input
                            .as_deref()
                            .unwrap_or(run["input"].as_array().expect("run input is an array"));
                        match (
                            context_compaction::plan_command(history, &compaction_config),
                            assembled,
                        ) {
                            (Ok(Some(plan)), _) => {
                                fold_reason = "cache_lost";
                                context_assembly::Prepared::Compact(plan)
                            }
                            (_, context_assembly::Prepared::Compact(plan)) => {
                                fold_reason = "cache_lost";
                                context_assembly::Prepared::Compact(plan)
                            }
                            (_, ready) => ready,
                        }
                    }
                    assembled => assembled,
                };
                // At the ceiling a running summary is awaited
                // instead of starting a second one; its result applies on the next pass.
                if matches!(assembled, context_assembly::Prepared::Compact(_)) {
                    if let Some(mut finished) = background_compaction::running(&fold_id) {
                        run["phase"] = json!("compacting");
                        app.save(&mut run).await?;
                        hold.stop();
                        drop(guard.take());
                        tokio::select! {
                            _ = cancel.cancelled() => return Ok(()),
                            _ = finished.wait_for(|done| *done) => {}
                        }
                        continue;
                    }
                }
                // While the running model may summarize itself (D14), the ceiling first tries a
                // fork (next pass); past even the model's own limit, or when the fork could not
                // start, the Compaction fold below is the only way on. A provider's context-limit
                // rejection folds on Compaction at once: the running request no longer fits.
                if matches!(assembled, context_assembly::Prepared::Compact(_))
                    && self_summary
                    && fold_reason == "automatic"
                    && run["hard_limit_fork"].is_null()
                {
                    drop(assembled);
                    run["hard_limit_fork"] = json!("trying");
                    app.save(&mut run).await?;
                    continue;
                }
                // The assembler only plans; the loop owns summarization and persistence.
                if let context_assembly::Prepared::Compact(plan) = assembled {
                    run["hard_limit_fork"] = Value::Null;
                    if let Some(report) = assembly_diagnostic {
                        run["latest_context_assembly"] = report;
                    }
                    // A fold dispatches the admission-pinned Compaction role and its own backup
                    // cursor; without a usable Compaction model the running model writes it.
                    let compaction = match CompactionCall::of_or_running(&run, X::default_model()) {
                        Ok(value) => value,
                        Err(error) => {
                            run["status"] = json!("paused");
                            run["error"] = json!(error.to_string());
                            if let Some(report) = app.native.validation(
                                app.store.records(),
                                &run,
                                "system_summary_input_unavailable",
                                "summary_input",
                            ) {
                                run["latest_context_assembly"] = report;
                            }
                            app.save(&mut run).await?;
                            return Ok(());
                        }
                    };
                    let CompactionCall {
                        run: compaction_run,
                        selection,
                        entry_id: compaction_entry,
                        effort: compaction_effort,
                    } = compaction;
                    let summary_source = app.dedup_summary_source(&run, &plan.source).await?;
                    // The Compaction prompt carries the source, whole: a source that does not fit
                    // that model's window is summarized in blocks (below), never shortened.
                    let summary_context = config::Config::<C>::read(&app.runtime_path)?.context;
                    let summary_instructions = provider::Provider::instructions_for_snapshot(
                        provider::DEFAULT_INSTRUCTIONS,
                        crate::ports::AgentMetadata::root(app.store.records()),
                        app.abilities.source_root(),
                    )?;
                    let ceiling = super::block_compaction::summary_ceiling(
                        &summary_context,
                        &selection,
                        &compaction_config,
                        workflow_policy.max_context_bytes,
                    )?;
                    let budget = super::block_compaction::prompt_budget(
                        ceiling,
                        summary_instructions.len(),
                        &selection,
                        &compaction_config,
                    );
                    let render = |config: &context_compaction::Config| {
                        config
                            .prompt_for(&plan, &summary_source)
                            .or_else(|_| config.prompt_for(&plan, &plan.source))
                            .map(|prompt| {
                                speakers::keep_names(prompt, plan.summarized(&plan.source))
                            })
                    };
                    // The single call already failed for good: pieces, or the chat's own model.
                    let takeover = run["compaction_takeover"].as_str().map(str::to_owned);
                    let in_pieces = takeover.as_deref() == Some(super::failure::TAKEOVER_PIECES);
                    let rendered = render(&compaction_config);
                    let max_block_bytes = rendered
                        .as_ref()
                        .ok()
                        .filter(|_| in_pieces)
                        .map(|prompt| prompt.len() / 2);
                    let single = match rendered {
                        _ if takeover.is_some() => None,
                        Ok(prompt) if prompt.len() <= budget => Some(prompt),
                        // A prompt past the margin that the window still takes is sent as
                        // before; blocks are only for a prompt the window would refuse.
                        Ok(prompt) => validate_system_summary_input(
                            &summary_context,
                            &selection,
                            &[json!({"role":"user","content":&prompt})],
                            &summary_instructions,
                            ceiling,
                        )
                        .is_ok()
                        .then_some(prompt),
                        // A source past even the app's summary-source bound goes to blocks too:
                        // each block is sized to the Compaction model's window.
                        Err(_) => None,
                    };
                    let Some(prompt) = single else {
                        // BLOCK COMPACTION: the history outgrows the Compaction model's window,
                        // so it is summarized in blocks and merged; blocks every Compaction
                        // model failed go to the running model with the same block prompts.
                        let retained: Vec<String> = run["improvement_retained"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|id| id.as_str().map(str::to_owned))
                            .collect();
                        let fold = super::block_compaction::BlockFold {
                            retained: &retained,
                            plan: &plan,
                            items: plan.summarized(&summary_source),
                            config: &compaction_config,
                            context: &summary_context,
                            max_context_bytes: workflow_policy.max_context_bytes,
                            instructions: &summary_instructions,
                            sid: &sid,
                            focus: None,
                            max_block_bytes,
                        };
                        let running = match CompactionCall::running(&run, X::default_model()) {
                            Ok(value) => value,
                            Err(error) => {
                                run["status"] = json!("paused");
                                run["error"] = json!(error.to_string());
                                app.save(&mut run).await?;
                                return Ok(());
                            }
                        };
                        let mut models =
                            if takeover.as_deref() == Some(super::failure::TAKEOVER_RUNNING) {
                                Vec::new()
                            } else {
                                CompactionCall::backups(&run, X::default_model())
                            };
                        if models.is_empty() {
                            models.push(running.clone());
                        }
                        let compaction_step = format!(
                            "compaction:{}:{}",
                            run["compactions"].as_u64().unwrap_or(0) + 1,
                            uuid::Uuid::new_v4()
                        );
                        run["phase"] = json!("compacting");
                        let cache_lost = (fold_reason == "cache_lost")
                            .then(|| run["cache_lost"]["reason"].clone());
                        compaction_activity(
                            &mut run,
                            format!("{compaction_step}:call"),
                            json!({"type":"compaction_call","model":models[0].selection.model,
                                "input_bytes":summary_source.iter().map(|item| item.to_string().len()).sum::<usize>(),
                                "reason":fold_reason,"mode":"hard_limit","summarizer":"compaction",
                                "fork":false,"cache_lost":cache_lost,"blocked":true}),
                        );
                        app.save(&mut run).await?;
                        hold.stop();
                        drop(guard.take());
                        let outcome =
                            Self::block_fold(&app, &fold, &models, &running, &cancel).await;
                        let _guard = app.step_hold(&id).await;
                        let mut run = app.run(&id).await?;
                        if run["generation"] != generation || status(&run) != "running" {
                            return Ok(());
                        }
                        if app.shutoff().await? || cancel.is_cancelled() {
                            if Self::preserve_restart_interruption(&app, &mut run).await? {
                                return Ok(());
                            }
                            compaction_result(
                                &mut run,
                                &compaction_step,
                                json!({"error": "Context summary interrupted"}),
                            );
                            run["status"] = json!("stopped");
                            run["error"] = json!("Context summary interrupted");
                            app.save(&mut run).await?;
                            return Ok(());
                        }
                        // Resuming after a failure starts again from the Compaction model.
                        run["compaction_takeover"] = Value::Null;
                        let mut database = None;
                        let (mut attempts, summary) = match outcome {
                            Ok(value) => value,
                            Err(error) => (Vec::new(), {
                                run["error"] = json!(error.to_string());
                                database = Some(error);
                                None
                            }),
                        };
                        if let Some(error) = attempts.iter_mut().find_map(|a| a.database.take()) {
                            database = Some(error);
                        }
                        // One call and one result row per block call, with its position.
                        for (index, attempt) in attempts.iter().enumerate() {
                            let step = format!("{compaction_step}-{}", index + 1);
                            let mut call = json!({"type":"compaction_call","model":attempt.model,
                                "input_bytes":attempt.input_bytes,"reason":fold_reason,
                                "mode":"hard_limit","summarizer":"compaction","fork":false});
                            for (key, value) in attempt.label.as_object().into_iter().flatten() {
                                call[key] = value.clone();
                            }
                            compaction_activity(&mut run, format!("{step}:call"), call);
                            match &attempt.response {
                                Ok(value) => {
                                    X::record_usage(&mut run, value);
                                    record_compaction_usage(
                                        &mut run,
                                        &attempt.entry_id,
                                        &attempt.model,
                                        &attempt.connection_owner_id,
                                    );
                                    compaction_result(
                                        &mut run,
                                        &step,
                                        json!({"summary": attempt.summary}),
                                    );
                                }
                                Err(error) => {
                                    compaction_result(&mut run, &step, json!({"error": error}));
                                }
                            }
                        }
                        if attempts.iter().any(|a| a.response.is_ok()) {
                            // The blocks count as one call, which is the requester's unless
                            // charged models wrote them all.
                            let paid = super::block_compaction::all_paid(
                                &attempts,
                                access.owner_catalog.charged,
                            );
                            Self::ledger_turn(&app, &access, &run, paid).await;
                        }
                        if summary.is_none() {
                            let cause = run["error"]
                                .as_str()
                                .unwrap_or("every block summary failed")
                                .to_owned();
                            compaction_result(&mut run, &compaction_step, json!({"error": cause}));
                            run["status"] = json!("paused");
                            run["error"] = json!(format!(
                                "{}: the Compaction model, its backups and the running model \
                                 could not summarize this chat's history ({cause}). Resume to \
                                 try again",
                                super::failure::COMPACTION_FAILED
                            ));
                            // The app's own database is named instead of the models.
                            if let Some(error) = &database {
                                super::failure::database_stop(&mut run, error, "paused");
                            } else {
                                super::block_compaction::wait_if_blocked(
                                    ScopedStorage::application_pool(app.store.records()),
                                    crate::ports::Records::current_user_id(app.store.records()),
                                    &mut run,
                                    &attempts,
                                )
                                .await?;
                            }
                            let skipped = skip_optional_fold(&mut run, fold_reason);
                            app.save(&mut run).await?;
                            if skipped {
                                continue;
                            }
                            return Ok(());
                        }
                        if Self::apply_fold(
                            &app,
                            &mut run,
                            &plan,
                            retention_input.as_deref(),
                            summary.as_deref(),
                            &compaction_step,
                            &selection,
                            &id,
                            fold_reason,
                            false,
                        )
                        .await?
                        {
                            context_accounting.reset();
                            continue;
                        }
                        return Ok(());
                    };
                    // Validate the exact summary envelope against Compaction, including on a backup
                    // retry.
                    let summary_input = summary_retry_input(&run, &plan, prompt);
                    let validation = validate_system_summary_input(
                        &summary_context,
                        &selection,
                        &summary_input,
                        &summary_instructions,
                        workflow_policy.max_context_bytes,
                    );
                    let summary_request = context_input::Request {
                        history: &summary_input,
                        base: &summary_instructions,
                        guidance: "",
                        schemas: &[],
                        contributions: &[],
                        identity: context_input::CallIdentity {
                            turn: run["turns"].as_u64().unwrap_or(0),
                            call: run["attempt"].as_u64().unwrap_or(0) + 1,
                        },
                        selection: &selection,
                        max_bytes: summary_context
                            .ceiling(&selection)?
                            .min(workflow_policy.max_context_bytes),
                        compaction: &compaction_config,
                    };
                    if let Some(report) =
                        app.native
                            .summary(app.store.records(), &run, &summary_request, &validation)
                    {
                        run["latest_context_assembly"] = report;
                        app.save(&mut run).await?;
                    }
                    if validation.is_err() {
                        run["status"] = json!("paused");
                        run["error"] = json!(super::failure::SUMMARY_CONTEXT_LIMIT);
                        app.save(&mut run).await?;
                        return Ok(());
                    }
                    run["engine_component_prepared"] = json!({"version":1,"component":crate::components::CONTEXT,"kind":"compaction","call":call_number});
                    // The progress note reads the phase; the call row stays until its result row.
                    let compaction_step = format!(
                        "compaction:{}:{}",
                        run["compactions"].as_u64().unwrap_or(0) + 1,
                        uuid::Uuid::new_v4()
                    );
                    let input_bytes: usize = summary_input
                        .iter()
                        .map(|item| item["content"].as_str().map_or(0, str::len))
                        .sum();
                    run["phase"] = json!("compacting");
                    // Why the cache was lost (idle, switch, fork, undo): the chat says it.
                    let cache_lost =
                        (fold_reason == "cache_lost").then(|| run["cache_lost"]["reason"].clone());
                    compaction_activity(
                        &mut run,
                        format!("{compaction_step}:call"),
                        json!({"type":"compaction_call","model":selection.model,
                            "input_bytes":input_bytes,"reason":fold_reason,"mode":"hard_limit",
                            "summarizer":"compaction","fork":false,"cache_lost":cache_lost}),
                    );
                    app.save(&mut run).await?;
                    let summary_output =
                        super::block_compaction::summary_output(&compaction_config, &selection);
                    let summary_prompt_bytes: usize = summary_input
                        .iter()
                        .map(|item| item["content"].as_str().map_or(0, str::len))
                        .sum();
                    let summary_cap = output_allowance(
                        &selection,
                        tokens_for(summary_prompt_bytes, &compaction_config),
                        summary_output,
                    );
                    let summary_session =
                        super::block_compaction::summary_session(&sid, &selection, 0);
                    let prepared_summary = match crate::provider::CallDraft::new(
                        &selection,
                        summary_input,
                        Vec::new(),
                        &summary_session,
                        &summary_instructions,
                    )
                    .with_fresh_history()
                    .with_reasoning_effort(compaction_effort.as_deref())
                    .with_output_cap(Some(summary_cap))
                    .prepare(
                        crate::ports::AgentMetadata::root(app.store.records()),
                        &cancel,
                    )
                    .await
                    {
                        Ok(value) => value,
                        Err(error) => {
                            compaction_result(
                                &mut run,
                                &compaction_step,
                                json!({"error": error.to_string()}),
                            );
                            Self::pause_context_preparation(
                                &app,
                                &mut run,
                                &cancel,
                                "summary_request",
                                &error,
                            )
                            .await?;
                            return Ok(());
                        }
                    };
                    hold.stop();
                    drop(guard.take());
                    let tokens = match app.tokens_for(&selection, &compaction_run).await {
                        Ok(value) => value,
                        Err(error) => {
                            let _guard = app.step_hold(&id).await;
                            let mut run = app.run(&id).await?;
                            if run["generation"] == generation && status(&run) == "running" {
                                compaction_result(
                                    &mut run,
                                    &compaction_step,
                                    json!({"error": error.to_string()}),
                                );
                                if fold_reason == "context_limit" {
                                    // The one emergency fold is still owed: its next attempt is that fold again.
                                    run["context_limit_fold"] = json!(true);
                                }
                                // Nothing was sent yet, so a busy database is waited out.
                                if !super::failure::retry_busy_database(&mut run, &error, false) {
                                    app.trusted_model_failure(
                                        &mut run,
                                        &error,
                                        Some(ModelRole::Compaction),
                                    )
                                    .await?;
                                }
                                let skipped = skip_optional_fold(&mut run, fold_reason);
                                app.save(&mut run).await?;
                                if skipped {
                                    continue;
                                }
                            }
                            return Ok(());
                        }
                    };
                    let (sender, mut receiver) = tokio::sync::mpsc::channel::<String>(32);
                    let drain =
                        tokio::spawn(async move { while receiver.recv().await.is_some() {} });
                    // Preserve the same shutoff/dispatch ordering as normal model calls.
                    let dispatch_guard = app.step_hold(&id).await;
                    let mut current = app.run(&id).await?;
                    if current["generation"] != generation
                        || status(&current) != "running"
                        || app.shutoff().await?
                        || cancel.is_cancelled()
                    {
                        drop(sender);
                        drop(dispatch_guard);
                        let _ = drain.await;
                        return Ok(());
                    }
                    if !crate::components::usable(crate::ports::AgentMetadata::root(
                        app.store.records(),
                    )) {
                        app.component_pause(&mut current).await?;
                        drop(sender);
                        drop(dispatch_guard);
                        let _ = drain.await;
                        return Ok(());
                    }
                    let granted = match app
                        .run_model_grant(&role_dispatch_run(&current, ModelRole::Compaction)?)
                        .await
                    {
                        Ok(granted) => granted,
                        // An unreadable answer is no refusal (#605): the step starts again.
                        Err(error) => {
                            let stop = super::unread_access_stop(
                                &mut current,
                                &error,
                                &mut unread_dispatch,
                            );
                            compaction_result(
                                &mut current,
                                &compaction_step,
                                json!({"error": "Access could not be checked before model dispatch"}),
                            );
                            app.save(&mut current).await?;
                            drop(sender);
                            drop(dispatch_guard);
                            let _ = drain.await;
                            if stop {
                                return Ok(());
                            }
                            tokio::select! {
                                () = cancel.cancelled() => {}
                                () = tokio::time::sleep(super::UNREAD_ACCESS_WAIT) => {}
                            }
                            continue;
                        }
                    };
                    unread_dispatch = 0;
                    if !granted {
                        compaction_result(
                            &mut current,
                            &compaction_step,
                            json!({"error": "Access changed before model dispatch"}),
                        );
                        current["status"] = json!("stopped");
                        current["error"] = json!(
                            app.access_stop_text(&current, "Access changed before model dispatch")
                                .await
                        );
                        app.save(&mut current).await?;
                        drop(sender);
                        drop(dispatch_guard);
                        let _ = drain.await;
                        return Ok(());
                    }
                    // A user choice made during credential retrieval is a new envelope,
                    // not an access failure. Reassemble before sending anything upstream.
                    let live_mode = app.session_mode_for(&sid, app.actor()).await?;
                    // The requester's own choice, so another person's change restarts nothing here.
                    let live_choice = app.session_chat_controls_for(&sid, app.actor()).await?;
                    if live_mode["revision"] != mode["revision"]
                        || live_choice["revision"].as_u64().unwrap_or(0)
                            != current["chat_model_revision"].as_u64().unwrap_or(0)
                    {
                        drop(sender);
                        drop(dispatch_guard);
                        let _ = drain.await;
                        continue;
                    }
                    if !Self::dispatch_asset_key(
                        &app,
                        &sid,
                        &agent_id,
                        &current["loaded_abilities"],
                        &current["selected_tools"],
                        &current["loaded_skills"],
                        &current["optimization_request"],
                        current["requester_user_id"]
                            .as_str()
                            .unwrap_or(app.store.current_user_id()),
                        None,
                    )
                    .await
                    .is_ok_and(|key| key == assembled_asset_key)
                    {
                        let retry = Self::rebuild_context(&app, &mut current).await?;
                        drop(sender);
                        drop(dispatch_guard);
                        let _ = drain.await;
                        if retry {
                            continue;
                        }
                        return Ok(());
                    }
                    app.run_candidate(&role_dispatch_run(&current, ModelRole::Compaction)?)
                        .await?;
                    if !app
                        .source_fence()
                        .is_ok_and(|key| key == prepared_source_fence)
                    {
                        let retry = Self::rebuild_context(&app, &mut current).await?;
                        drop(sender);
                        drop(dispatch_guard);
                        let _ = drain.await;
                        if retry {
                            continue;
                        }
                        return Ok(());
                    }
                    super::step_counters::note(super::step_counters::Event::Dispatch);
                    let ready = prepared_summary
                        .bind_credentials(&tokens, &cancel)
                        .map(|ready| ready.with_response_start(response_start(&compaction_run)));
                    let receipt = ready.as_ref().ok().map(|ready| ready.receipt());
                    let mut completion = Box::pin(async {
                        let cancel = cancel.clone();
                        app.provider.dispatch(ready?, sender, cancel).await
                    });
                    let mut immediate = None;
                    futures_util::future::poll_fn(|cx| {
                        use std::future::Future;
                        if let std::task::Poll::Ready(value) = completion.as_mut().poll(cx) {
                            immediate = Some(value);
                        }
                        std::task::Poll::Ready(())
                    })
                    .await;
                    drop(dispatch_guard);
                    let time_limit = compaction_config.summary_timeout_seconds;
                    let response = if let Some(value) = immediate {
                        value
                    } else {
                        tokio::select! {
                            biased;
                            _ = cancel.cancelled() => Err(anyhow!("Context summary cancelled")),
                            result = &mut completion => result,
                            _ = tokio::time::sleep(Duration::from_secs(time_limit)) => {
                                Err(summary_timed_out(time_limit))
                            }
                        }
                    };
                    drop(completion);
                    let _ = drain.await;
                    Self::settle_summary_call(&app, &id, &cancel, receipt).await;
                    // An unreadable answer is no refusal (#605): the summary is kept and the
                    // check repeated without the lock.
                    let mut unread_return = 0u32;
                    let (_guard, mut run, granted) = loop {
                        let guard = app.step_hold(&id).await;
                        let mut run = app.run(&id).await?;
                        if run["generation"] != generation || status(&run) != "running" {
                            return Ok(());
                        }
                        let error = match app
                            .run_model_grant(&role_dispatch_run(&run, ModelRole::Compaction)?)
                            .await
                        {
                            Ok(granted) => break (guard, run, granted),
                            Err(error) => error,
                        };
                        if cancel.is_cancelled()
                            && Self::preserve_restart_interruption(&app, &mut run).await?
                        {
                            return Ok(());
                        }
                        if super::unread_access_stop(&mut run, &error, &mut unread_return) {
                            compaction_result(
                                &mut run,
                                &compaction_step,
                                json!({"error": "Access could not be checked after the context summary"}),
                            );
                            app.save(&mut run).await?;
                            return Ok(());
                        }
                        drop(guard);
                        tokio::select! {
                            () = cancel.cancelled() => {}
                            () = tokio::time::sleep(super::UNREAD_ACCESS_WAIT) => {}
                        }
                    };
                    if !granted {
                        compaction_result(
                            &mut run,
                            &compaction_step,
                            json!({"error": "Access changed during context summary"}),
                        );
                        run["status"] = json!("stopped");
                        run["error"] = json!("Access changed during context summary");
                        app.save(&mut run).await?;
                        return Ok(());
                    }
                    if app.shutoff().await? || cancel.is_cancelled() {
                        if Self::preserve_restart_interruption(&app, &mut run).await? {
                            return Ok(());
                        }
                        compaction_result(
                            &mut run,
                            &compaction_step,
                            json!({"error": "Context summary interrupted"}),
                        );
                        run["status"] = json!("stopped");
                        run["error"] = json!("Context summary interrupted");
                        app.save(&mut run).await?;
                        return Ok(());
                    }
                    if let Err(error) = &response {
                        compaction_result(
                            &mut run,
                            &compaction_step,
                            json!({"error": error.to_string()}),
                        );
                        if fold_reason == "context_limit" {
                            // The one emergency fold is still owed: its next attempt is that fold again.
                            run["context_limit_fold"] = json!(true);
                        }
                        app.trusted_model_failure(&mut run, error, Some(ModelRole::Compaction))
                            .await?;
                        let skipped = skip_optional_fold(&mut run, fold_reason);
                        app.save(&mut run).await?;
                        if skipped {
                            continue;
                        }
                        return Ok(());
                    }
                    if let Ok(value) = &response {
                        X::record_usage(&mut run, value);
                        record_compaction_usage(
                            &mut run,
                            &compaction_entry,
                            &selection.model,
                            &crate::usage_ledger::connection_owner(
                                &compaction_run,
                                &compaction_entry,
                            ),
                        );
                        let paid = crate::usage_ledger::paid_call(
                            &compaction_run,
                            &compaction_entry,
                            &access,
                        );
                        Self::ledger_turn(&app, &access, &run, paid).await;
                    }
                    let summary = response.ok().and_then(|value| {
                        value["output"].as_array().map(|output| {
                            output
                                .iter()
                                .filter(|item| item["type"] == "message")
                                .flat_map(|item| item["content"].as_array().into_iter().flatten())
                                .filter_map(|item| item["text"].as_str())
                                .collect::<Vec<_>>()
                                .join("")
                        })
                    });
                    if Self::apply_fold(
                        &app,
                        &mut run,
                        &plan,
                        retention_input.as_deref(),
                        summary.as_deref(),
                        &compaction_step,
                        &selection,
                        &id,
                        fold_reason,
                        true,
                    )
                    .await?
                    {
                        context_accounting.reset();
                        continue;
                    }
                    return Ok(());
                }
                hold.mark(super::step_counters::Part::Compaction);
                let context_assembly::Prepared::Ready(envelope) = assembled else {
                    unreachable!("compaction path continues before model dispatch")
                };
                let report = serde_json::to_value(&envelope.report)?;
                let envelope_bytes = envelope.report.envelope_bytes;
                let job_free =
                    job["state"] != "running" && background_compaction::running(&fold_id).is_none();
                // REQUESTED COMPACTION: the agent's task fold or `/compact`
                // folds in the background like the trigger's summary. A request is used once;
                // one that finds nothing to fold leaves a notice row.
                let request_key = background_compaction::request_key(&fold_id);
                let request = if job_free {
                    app.store
                        .get(&request_key)
                        .await?
                        .filter(|request| request["state"] == "pending")
                } else {
                    None
                };
                let mut request_notice = None;
                let requested = match request {
                    Some(mut request) => {
                        request["state"] = json!("started");
                        app.store.put(&request_key, &request).await?;
                        match background_compaction::requested_plan(
                            &request,
                            envelope.input,
                            &compaction_config,
                        ) {
                            Ok(plan) => Some((plan, request)),
                            Err(error) => {
                                request_notice = Some(format!("Nothing was compacted: {error}"));
                                None
                            }
                        }
                    }
                    None => None,
                };
                // Past the trigger with no summary pending: plan one to run beside this call.
                let mut trigger_notice = None;
                let background_plan = if let Some((plan, request)) = requested {
                    let focus = request["focus"]
                        .as_str()
                        .filter(|focus| !focus.trim().is_empty())
                        .map(str::to_owned);
                    let message = background_compaction::with_focus(
                        background_compaction::fork_message(
                            &plan,
                            envelope.input,
                            &compaction_config,
                        ),
                        focus.as_deref(),
                    );
                    Some((plan, message, "requested", focus))
                } else if (background || hard_limit_fork) && job_free {
                    let planned = context_compaction::plan_trigger(
                        envelope.input,
                        envelope.report.history_budget_bytes,
                        &compaction_config,
                        envelope.report.max_bytes - envelope.report.history_budget_bytes,
                    );
                    // A trigger below the fixed instructions and tools can never start a
                    // background summary; say so once per run (the ceiling still folds).
                    if let Err(error) = &planned {
                        if error.to_string()
                            == "Compaction trigger cannot fit fixed request overhead"
                            && run["compaction_trigger_notice"] != true
                        {
                            let report = assembly_diagnostic
                                .as_ref()
                                .map_or(&Value::Null, |report| &report["report"]);
                            trigger_notice = Some(assembly_failure_message(
                                "trigger_overhead_exceeds_budget",
                                "compaction_plan",
                                report,
                                &compaction_config,
                            ));
                        }
                    }
                    planned.ok().flatten().map(|plan| {
                        let message = background_compaction::fork_message(
                            &plan,
                            envelope.input,
                            &compaction_config,
                        );
                        (plan, message, "automatic", None)
                    })
                } else {
                    None
                };
                // Improvement Reports: a summary starting beside this call asks the next
                // call's guidance to have open reports drafted now.
                let compacting = background_plan.is_some();
                let instructions = envelope.instructions;
                // DISPATCH-HISTORY-TRANSFER: fingerprint the borrowed history before
                // metadata mutation, then transfer its allocation only after saves.
                // Durable input remains intact; this local run is reloaded after dispatch.
                let input_digest = digest(&projected_input);
                let schemas = envelope.schemas.to_vec();
                if let Some(error) = trigger_notice {
                    run["compaction_trigger_notice"] = json!(true);
                    compaction_result(
                        &mut run,
                        &format!("compaction:trigger:{}", uuid::Uuid::new_v4()),
                        json!({"mode":"background","error":error}),
                    );
                }
                if let Some(report) = assembly_diagnostic {
                    run["latest_context_assembly"] = report;
                }
                if let Some(notice) = request_notice {
                    compaction_result(
                        &mut run,
                        &format!("compaction:request:{}", uuid::Uuid::new_v4()),
                        json!({"error":notice,"reason":"requested","mode":"background"}),
                    );
                    run["compaction_only_note"] = json!(notice);
                }
                run["improvement_compacting"] = json!(compacting);
                run["attempt"] =
                    json!(run["attempt"].as_u64().expect("run counters are numbers") + 1);
                // When this model call began, so a retry row can say how long the failed attempt took.
                run["attempt_started_at"] = json!(crate::now());
                run["context_assembly_report"] = report;
                // The context panel's split of the instructions (content-free kinds and sizes).
                run["context_assembly_report"]["instruction_parts"] = json!(instruction_parts
                    .iter()
                    .map(|(kind, bytes)| json!({"kind":kind,"bytes":bytes}))
                    .collect::<Vec<_>>());
                run["dispatch_mode"] =
                    json!({"execution_mode":mode["execution_mode"],"revision":mode["revision"]});
                // Pair this request's size with the usage its reply reports (see bytes_per_token).
                run["token_calibration"] = json!({"model":selection.model,"envelope_bytes":envelope_bytes,
                    "reported_calls":run["usage"]["reported_calls"].as_u64().unwrap_or(0)});
                let snapshot = workflow::ModelSnapshot {
                    input_digest,
                    instructions_digest: digest(&instructions),
                    schemas_digest: digest(&schemas),
                };
                // GATE-HOLD: one save for the call's fields and its receipt. A receipt that
                // cannot be made leaves the run as the first of the former two saves did:
                // the call's fields saved, no receipt and no empty workflow block.
                let had_workflow = run.get("workflow").is_some();
                if let Err(error) = workflow::record(
                    &mut run,
                    &workflow_policy,
                    &workflow::Input::ContextAssembly(snapshot.clone()),
                    workflow::Decision::Pass,
                ) {
                    if !had_workflow {
                        if let Some(object) = run.as_object_mut() {
                            object.remove("workflow");
                        }
                    }
                    app.save(&mut run).await?;
                    return Err(error);
                }
                app.save(&mut run).await?;
                // Levels the provider file no longer lists fall back to the provider default.
                let index = run["failover_state"]["candidate_index"]
                    .as_u64()
                    .unwrap_or(0) as usize;
                let candidate = &run["selection_plan"]["candidates"][index];
                let requested = requested_effort(&run, index);
                let core_effort = webagent_models::providers::supported(
                    selection.provider,
                    &selection.model,
                    requested,
                );
                // Image-capable candidates see sent images directly; others keep the durable text.
                let mut projected_input = projected_input;
                if candidate["vision"] == true {
                    // Read-only window: the images are read from disk without the gate.
                    open_window = app
                        .release_window(
                            &id,
                            &mut guard,
                            &mut hold,
                            super::step_counters::Part::Record,
                            held_through,
                        )
                        .await;
                    let mut records = std::collections::HashMap::new();
                    for id in super::images::wanted(&projected_input)
                        .into_iter()
                        .take(super::images::MAX_IMAGES * 4)
                    {
                        // Only sent images of this session are worth reading from disk.
                        if let Some(record) = app
                            .store
                            .get(&format!("attachment:{id}"))
                            .await?
                            .filter(|r| r["session_id"] == sid && r["preview"] == true)
                        {
                            // Typed text can name any picture of the chat: one of a refused or
                            // unreviewed message stays hidden.
                            let sent_with = record["run_id"].as_str().unwrap_or("");
                            let person = run["requester_user_id"]
                                .as_str()
                                .unwrap_or(app.store.current_user_id());
                            if !app.store.message_readable(&sid, sent_with, person).await? {
                                continue;
                            }
                            if let Ok(record) = app.store.attachment_with_data(record).await {
                                records.insert(id, record);
                            }
                        }
                    }
                    let chosen = super::images::select(&sid, &projected_input, &records);
                    super::images::apply(&mut projected_input, &chosen);
                    // The model sees its own tool screenshots instead of asking another model about them.
                    let bridge = selection.provider.is_bridge();
                    let found = super::images::tool_images(&projected_input, bridge);
                    let mut shots = std::collections::HashMap::new();
                    let most = if bridge {
                        super::images::BRIDGE_MAX_IMAGES
                    } else {
                        super::images::MAX_IMAGES
                    };
                    for (id, _) in found.iter().take(most) {
                        if let Some(record) = app
                            .store
                            .get(&format!("attachment:{id}"))
                            .await?
                            .filter(|r| r["session_id"] == sid)
                        {
                            if let Ok(record) = app.store.attachment_with_data(record).await {
                                shots.insert(id.clone(), record);
                            }
                        }
                    }
                    super::images::insert_tool_images(
                        &mut projected_input,
                        &sid,
                        &found,
                        &shots,
                        bridge,
                    );
                    regain_or_restart!(app, Record);
                }
                if let Some((plan, message, reason, focus)) = background_plan {
                    // A whole-session summary (Compact now with a note) is the running model's
                    // whenever it can fork, warm cache or cold: it already holds the session
                    // within its ceiling, and the note asks for judgment. After it fails once,
                    // Compaction retries it.
                    let forkable =
                        !selection.provider.is_bridge() || selection.provider.bridge_forks();
                    let self_summary = if plan.whole { forkable } else { self_summary };
                    let request = BackgroundRequest {
                        sid: &sid,
                        selection: &selection,
                        input: &projected_input,
                        schemas: &schemas,
                        instructions: &instructions,
                        effort: core_effort.as_deref(),
                        envelope_bytes,
                        ceiling: model_ceiling,
                        fork_failures: job["fork_failures"].as_u64().unwrap_or(0),
                        // `system_next`: the same flag in jobs stored before Compaction (read for
                        // one release).
                        self_summary: self_summary
                            && job["compaction_next"] != true
                            && job["system_next"] != true,
                        entry_id: &entry_id,
                    };
                    Self::start_background_compaction(
                        &app,
                        &mut run,
                        BackgroundFold {
                            plan,
                            message,
                            reason,
                            focus,
                        },
                        request,
                        &compaction_config,
                        &workflow_policy,
                        &cancel,
                    )
                    .await?;
                }
                // A hard-limit fork holds the main call until its summary is done; it applies
                // on the next pass. When it did not start, the next pass uses the Compaction fold.
                if hard_limit_fork {
                    run["hard_limit_fork"] = Value::Null;
                    if let Some(mut finished) = background_compaction::running(&fold_id) {
                        run["phase"] = json!("compacting");
                        app.save(&mut run).await?;
                        hold.stop();
                        drop(guard.take());
                        tokio::select! {
                            _ = cancel.cancelled() => return Ok(()),
                            _ = finished.wait_for(|done| *done) => {}
                        }
                    } else {
                        run["hard_limit_fork"] = json!("compaction");
                        app.save(&mut run).await?;
                    }
                    continue;
                }
                // USAGE-LIMIT RESUME: the first call after a usage-limit wait holds for a
                // summary the trigger started, so the fresh bridge session starts from the
                // folded context instead of restarting again when the fold lands.
                if run["usage_resume"] == true {
                    run["usage_resume"] = Value::Null;
                    // The resumed call records its activity row once it knows the revision.
                    run["usage_resumed"] = json!({"waited":false});
                    if let Some(mut finished) = background_compaction::running(&fold_id) {
                        run["usage_resumed"] = json!({"waited":true});
                        run["phase"] = json!("compacting");
                        app.save(&mut run).await?;
                        hold.stop();
                        drop(guard.take());
                        tokio::select! {
                            _ = cancel.cancelled() => return Ok(()),
                            _ = finished.wait_for(|done| *done) => {}
                        }
                        continue;
                    }
                }
                // COMPACTION-ONLY RUN: `/compact` on an idle chat makes
                // no model call. It waits for its summary, applies it on the next pass and
                // ends with a short reply. Messages sent meanwhile wait for it unless the
                // user chooses "Send now", which turns this into an ordinary run; the
                // summary then applies at a later boundary.
                if run["compaction_only"] == true {
                    if app.message_forced(&run).await.unwrap_or(false) {
                        run["compaction_only"] = json!(false);
                        run["phase"] = json!("model");
                        app.save(&mut run).await?;
                        continue;
                    }
                    background_compaction::finish_fold_before_check(&fold_id).await;
                    if let Some(mut finished) = background_compaction::running(&fold_id) {
                        run["phase"] = json!("compacting");
                        app.save(&mut run).await?;
                        hold.stop();
                        drop(guard.take());
                        loop {
                            let waiting = tokio::select! {
                                _ = cancel.cancelled() => return Ok(()),
                                _ = async { finished.wait_for(|done| *done).await.map(|_| ()) } => false,
                                _ = tokio::time::sleep(Duration::from_secs(1)) => true,
                            };
                            if !waiting || app.message_forced(&run).await.unwrap_or(false) {
                                break;
                            }
                        }
                        continue;
                    }
                    // A fold can finish between its start in this pass and the check above (its
                    // job then has left the registry): stored but not yet applied, it would end
                    // the run without the fold. The next pass applies a done job or retries a
                    // failed one; both leave the job idle, so this cannot repeat.
                    let stored = app.store.get(&background_compaction::key(&fold_id)).await?;
                    if stored.is_some_and(|job| job["state"] == "done" || job["state"] == "failed")
                    {
                        continue;
                    }
                    if app.apply_steering(&mut run).await? {
                        run["compaction_only"] = json!(false);
                        run["phase"] = json!("model");
                        app.save(&mut run).await?;
                        context_accounting.reset();
                        continue;
                    }
                    // An applied summary counts more than the note of one that failed before it.
                    let text = if run["compactions"].as_u64().unwrap_or(0) > 0 {
                        "Earlier context is compacted into a summary block."
                    } else {
                        run["compaction_only_note"]
                            .as_str()
                            .unwrap_or("No summary was made; the conversation is unchanged.")
                    }
                    .to_owned();
                    match publication::terminal(&app.store, &mut run, &[], &text, &workflow_policy)
                        .await
                    {
                        Ok(()) => return Ok(()),
                        Err(error)
                            if error
                                .to_string()
                                .contains("Pending followup prevents terminal publication") =>
                        {
                            run["compaction_only"] = json!(false);
                            run["phase"] = json!("model");
                            app.save(&mut run).await?;
                            continue;
                        }
                        Err(error) => return Err(error),
                    }
                }
                // MAJOR REORDER: once the provider cache is gone (the model idle past its cache
                // timeout, another model taking over, or changed tool definitions) moving things
                // costs nothing, so the retained rows ahead of the blocks go to the instructions
                // before this call.
                let reason = match run["cache_lost"]["reason"].as_str() {
                    Some(reason) => Some(reason.to_owned()),
                    None => super::cache_estimate::tools_changed(&sid, &model_key, &schemas)
                        .then(|| "tools".to_owned()),
                };
                if let Some(reason) = reason {
                    let input = run["input"].as_array().cloned().unwrap_or_default();
                    run["input"] = json!(context_compaction::reorder(&input, &compaction_config));
                    run["tool_result_projection"]["rebase"] = json!(true);
                    run["cache_lost"] = Value::Null;
                    context_accounting.reset();
                    // The rebuilt instructions carry the current skill texts: freeze them anew.
                    app.store
                        .put(&super::skill_sync::key(&sid), &Value::Null)
                        .await?;
                    super::cache_estimate::log_reorder(&sid, &id, &reason);
                    // No cache is left to lose, so a run on an alias tries its first model again;
                    // a switch has just moved the run to the model it is on.
                    if reason != "switch" && super::failure::first_model_again(&mut run) {
                        app.store
                            .put(&super::failure::stick_key(&sid), &Value::Null)
                            .await?;
                    }
                    // The next call, on the model the run is now on, starts a fresh comparison and
                    // cold, with no loss pending, in this process and in the stored record.
                    let next_model = super::cache_estimate::model_key(&run["provider_selection"]);
                    super::cache_estimate::reset(&sid, &next_model);
                    app.store
                        .put(
                            &super::cache_estimate::stored_key(&sid),
                            &super::cache_estimate::stored_reset(&next_model),
                        )
                        .await?;
                    app.store
                        .save_run_observed(
                            &mut run,
                            "context_reordered",
                            &json!({"run_id":id,"reason":reason}),
                        )
                        .await?;
                    continue;
                }
                let fingerprint = super::cache_estimate::Fingerprint::of(
                    &schemas,
                    &instructions,
                    &projected_input,
                );
                // Experimental keep-alive keeps this request to resend shortly before the
                // cache timeout; nothing is kept while the agent has it off.
                if keep_alive {
                    super::keep_alive::record(
                        app.store.records(),
                        &sid,
                        super::keep_alive::Request {
                            run_id: id.to_string(),
                            agent_id: agent_id.to_string(),
                            selection: selection.clone(),
                            input: projected_input.clone(),
                            tools: schemas.clone(),
                            instructions: instructions.to_string(),
                            effort: core_effort.clone(),
                            token_run: run.clone(),
                            timeout,
                        },
                        crate::now(),
                    )
                    .await;
                }
                // A fork shares its original's subscription cache key; a bridge learns of an
                // Undo (history revision), of the chat a fork came from, and of the latest
                // fold (its compaction segment), so it tells a fold from other rewrites.
                // From here to dispatch nothing is written: the gate goes now, not after the
                // provider request is prepared; the dispatch block re-checks under the gate.
                open_window = app
                    .release_window(
                        &id,
                        &mut guard,
                        &mut hold,
                        super::step_counters::Part::Record,
                        held_through,
                    )
                    .await;
                let lineage = if selection.provider.is_bridge()
                    || selection.provider
                        == webagent_models::provider::ProviderId::OpenaiSubscription
                {
                    app.store.get(&format!("session:{sid}")).await?
                } else {
                    None
                };
                let lineage = lineage.unwrap_or(Value::Null);
                if run["usage_resumed"].is_object() {
                    let waited = run["usage_resumed"]["waited"] == true;
                    run["usage_resumed"] = Value::Null;
                    super::failure::usage_resumed_activity(
                        &mut run,
                        lineage["history_revision"].as_u64().unwrap_or(0)
                            + lineage["usage_resumes"].as_u64().unwrap_or(0),
                        lineage["compaction_segments"]
                            .as_array()
                            .and_then(|entries| entries.last())
                            .map_or(Value::Null, |entry| entry["segment_id"].clone()),
                        waited,
                    );
                }
                hold.mark(super::step_counters::Part::Record);
                let prepared_provider = match crate::provider::CallDraft::new(
                    &selection,
                    projected_input,
                    schemas,
                    &sid,
                    &instructions,
                )
                .with_history(
                    lineage["cache_key"].as_str(),
                    // Each usage-limit wait raises the revision for good, so the bridge starts
                    // one fresh harness session for the resumed call and keeps it after.
                    json!({"revision":lineage["history_revision"].as_u64().unwrap_or(0)
                            + lineage["usage_resumes"].as_u64().unwrap_or(0),
                        "fork_of":lineage["forked_from"]["session_id"],
                        "fold":lineage["compaction_segments"].as_array()
                            .and_then(|entries| entries.last())
                            .map_or(Value::Null, |entry| entry["segment_id"].clone())}),
                )
                .with_reasoning_effort(core_effort.as_deref())
                .with_output_cap(Some(output_allowance_within(
                    &selection,
                    tokens_for(envelope_bytes, &compaction_config),
                    output_budget,
                    Some(context_tokens),
                )))
                .prepare(
                    crate::ports::AgentMetadata::root(app.store.records()),
                    &cancel,
                )
                .await
                {
                    Ok(value) => value,
                    Err(error) => {
                        regain_or_restart!(app, ProviderRequest);
                        Self::pause_context_preparation(
                            &app,
                            &mut run,
                            &cancel,
                            "provider_request",
                            &error,
                        )
                        .await?;
                        return Ok(());
                    }
                };
                hold.mark(super::step_counters::Part::ProviderRequest);
                restarts = 0;
                drop(guard.take());
                let tokens = match app.tokens_for(&selection, &run).await {
                    Ok(v) => v,
                    Err(error) => {
                        let _guard = app.step_hold(&id).await;
                        let mut run = app.run(&id).await?;
                        if run["generation"] == generation && status(&run) == "running" {
                            // Nothing was sent yet, so a busy database is waited out.
                            if !super::failure::retry_busy_database(&mut run, &error, true) {
                                app.trusted_model_failure(&mut run, &error, None).await?;
                            }
                            app.save(&mut run).await?;
                        }
                        drop(_guard);
                        tokio::time::sleep(Duration::from_secs(2)).await;
                        return Ok(());
                    }
                };
                // DISPATCH-HISTORY-TRANSFER: no save may use this consumed local run.
                // Ownership/generation checks below load their own authoritative run.

                let (sender, mut receiver) = tokio::sync::mpsc::channel::<String>(32);
                // Provider fragments remain private; only a final chat row is streamed. Their
                // text is kept (bounded) so a stopped call can show what it had written.
                let collector = tokio::spawn(async move {
                    let mut text = String::new();
                    while let Some(fragment) = receiver.recv().await {
                        if text.len() + fragment.len() <= AFTER_STOP_MAX_BYTES {
                            text.push_str(&fragment);
                        }
                    }
                    text
                });

                // First poll initiates local dispatch while holding the same gate as shutoff.
                let dispatch_guard = app.step_hold(&id).await;
                let mut current = app.run(&id).await?;
                if current["generation"] != generation
                    || status(&current) != "running"
                    || app.shutoff().await?
                    || cancel.is_cancelled()
                {
                    drop(sender);
                    drop(dispatch_guard);
                    let _ = collector.await;
                    return Ok(());
                }
                if !crate::components::usable(crate::ports::AgentMetadata::root(
                    app.store.records(),
                )) {
                    app.component_pause(&mut current).await?;
                    drop(sender);
                    drop(dispatch_guard);
                    let _ = collector.await;
                    return Ok(());
                }
                // The full recomputation below decides; the shadow only records what it found.
                let mut observed = super::revision_shadow::Observed::default();
                let model_authorized = match app.run_model_grant(&current).await {
                    Ok(authorized) => authorized,
                    // An unreadable answer is no refusal (#605): the step starts again.
                    Err(error) => {
                        let stop =
                            super::unread_access_stop(&mut current, &error, &mut unread_dispatch);
                        // Nothing was sent, so no attempt was used (#703).
                        super::failure::give_back_attempt(&mut current);
                        match app.save(&mut current).await {
                            Err(error) if !stop => tracing::warn!(
                                run_id = %id,
                                %error,
                                "An unsent model call stays counted as an attempt"
                            ),
                            saved => saved?,
                        }
                        drop(sender);
                        drop(dispatch_guard);
                        let _ = collector.await;
                        if stop {
                            return Ok(());
                        }
                        tokio::select! {
                            () = cancel.cancelled() => {}
                            () = tokio::time::sleep(super::UNREAD_ACCESS_WAIT) => {}
                        }
                        continue;
                    }
                };
                unread_dispatch = 0;
                observed.model_authorized = Some(model_authorized);
                if !model_authorized {
                    app.shadow_check_at(
                        super::revision_shadow::Kind::Fence,
                        shadow_baseline.as_ref(),
                        &observed,
                        super::revision_shadow::candidate_of(&current),
                    )
                    .await;
                    current["status"] = json!("stopped");
                    current["error"] = json!(
                        app.access_stop_text(&current, "Access changed before model dispatch")
                            .await
                    );
                    app.save(&mut current).await?;
                    drop(sender);
                    drop(dispatch_guard);
                    let _ = collector.await;
                    return Ok(());
                }
                // Refresh choices which arrived during credential retrieval before dispatch.
                let live_mode = app.session_mode_for(&sid, app.actor()).await?;
                observed.mode_revision = live_mode["revision"].as_u64();
                // The requester's own choice, so another person's change restarts nothing here.
                let live_choice = app.session_chat_controls_for(&sid, app.actor()).await?;
                if live_mode["revision"] != mode["revision"]
                    || live_choice["revision"].as_u64().unwrap_or(0)
                        != current["chat_model_revision"].as_u64().unwrap_or(0)
                {
                    app.shadow_check_at(
                        super::revision_shadow::Kind::Fence,
                        shadow_baseline.as_ref(),
                        &observed,
                        super::revision_shadow::candidate_of(&current),
                    )
                    .await;
                    drop(sender);
                    drop(dispatch_guard);
                    let _ = collector.await;
                    continue;
                }
                let fence_key = Self::dispatch_asset_key_parts(
                    &app,
                    &sid,
                    &agent_id,
                    &current["loaded_abilities"],
                    &current["selected_tools"],
                    &current["loaded_skills"],
                    &current["optimization_request"],
                    current["requester_user_id"]
                        .as_str()
                        .unwrap_or(app.store.current_user_id()),
                )
                .await;
                observed.access = fence_key.as_ref().ok().map(|(_, access)| access.clone());
                app.shadow_check_at(
                    super::revision_shadow::Kind::Fence,
                    shadow_baseline.as_ref(),
                    &observed,
                    super::revision_shadow::candidate_of(&current),
                )
                .await;
                if !fence_key.is_ok_and(|(key, _)| key == assembled_asset_key) {
                    let retry = Self::rebuild_context(&app, &mut current).await?;
                    drop(sender);
                    drop(dispatch_guard);
                    let _ = collector.await;
                    if retry {
                        continue;
                    }
                    return Ok(());
                }
                app.run_candidate(&current).await?;
                if app.current_workflow_policy().await?.revision()? != workflow_policy.revision()? {
                    super::step_counters::note(super::step_counters::Event::PolicyRestart);
                    drop(sender);
                    drop(dispatch_guard);
                    let _ = collector.await;
                    continue;
                }
                crate::tool_output::advance(&mut current)?;
                if match app.dedup_config_fingerprint(&agent_id, &sid).await {
                    Ok(value) => current["tool_result_projection"]["config_fingerprint"] != value,
                    Err(_) => true,
                } || crate::tool_output::effective(app.store.records(), &agent_id).await?
                    != retention_policy
                    || crate::tool_output::Prompts::read_at(
                        crate::ports::AgentMetadata::root(app.store.records()),
                        app.abilities.source_root(),
                    )? != retention_prompts
                {
                    super::step_counters::note(super::step_counters::Event::ConfigRestart);
                    drop(sender);
                    drop(dispatch_guard);
                    let _ = collector.await;
                    continue;
                }
                workflow::record(
                    &mut current,
                    &workflow_policy,
                    &workflow::Input::ModelDispatch(snapshot),
                    workflow::Decision::Pass,
                )?;
                // Pin publication routing to the call whose text will return. A
                // later settings edit changes the next call, not this response.
                current["promotion_mode"] = json!(promotion_mode);
                // Recorded at dispatch so the response's provider cache figures sit beside it.
                current["usage"]["cache_estimate"] =
                    super::cache_estimate::observe(&sid, &model_key, fingerprint);
                app.save(&mut current).await?;
                if !app
                    .source_fence()
                    .is_ok_and(|key| key == prepared_source_fence)
                {
                    let retry = Self::rebuild_context(&app, &mut current).await?;
                    drop(sender);
                    drop(dispatch_guard);
                    let _ = collector.await;
                    if retry {
                        continue;
                    }
                    return Ok(());
                }
                super::step_counters::note(super::step_counters::Event::Dispatch);
                // DISPATCH-RELEASE-SNAPSHOTS: fencing is committed; do not retain its
                // reconstructed history or consumed local metadata during network waits.
                // Response handling below reloads authoritative state under the gate.
                // "Send now" cancels only this model call; the run token stays live.
                let model_cancel = cancel.child_token();
                let response_start = response_start(&current);
                let steer_probe = json!({"session_id":current["session_id"],
                    "requester_user_id":current["requester_user_id"]});
                drop(current);
                drop(run);
                let ready = prepared_provider
                    .bind_credentials(&tokens, &cancel)
                    .map(|ready| ready.with_response_start(response_start));
                // Keeps the call's record open until it is known why the call ended.
                let receipt = ready.as_ref().ok().map(|ready| ready.receipt());
                let mut stopped_or_replaced = false;
                let mut completion = Box::pin(async {
                    app.provider
                        .dispatch(ready?, sender, model_cancel.clone())
                        .await
                });
                let mut immediate = None;
                futures_util::future::poll_fn(|cx| {
                    use std::future::Future;
                    if let std::task::Poll::Ready(value) = completion.as_mut().poll(cx) {
                        immediate = Some(value);
                    }
                    std::task::Poll::Ready(())
                })
                .await;
                drop(dispatch_guard);
                let response = if let Some(value) = immediate {
                    value
                } else {
                    loop {
                        tokio::select! {
                            biased;
                            _=cancel.cancelled()=>{
                                // The user's Stop: give the call a moment to hand back what it
                                // had written (a bridge client posts its harness's text after
                                // interrupting it). A shutdown or restart does not wait.
                                if Self::stopped_by_user(&app, &id).await {
                                    // A shutdown that comes with it is recorded as the reason.
                                    stopped_or_replaced = !app.stop.is_cancelled();
                                    let _ = tokio::time::timeout(AFTER_STOP_GRACE, &mut completion).await;
                                }
                                break Err(anyhow!("Execution cancelled"));
                            }
                            r=&mut completion=>break r,
                            _=tokio::time::sleep(Duration::from_millis(250))=>{
                                if app.message_forced(&steer_probe).await.unwrap_or(false) {
                                    model_cancel.cancel();
                                    stopped_or_replaced = true;
                                    break Err(anyhow!("Model call replaced by a sent-now message"));
                                }
                            }
                        }
                    }
                };
                drop(completion);
                // The secret guard: a secret in the reply is masked before it is shown or saved
                // (docs/secret-guard.md); the owner's switch for the agent can turn it off.
                let guard_on = visibility["secret_guard_off"] != true;
                let written = collector.await.unwrap_or_default();
                let written = if guard_on {
                    webagent_access::secret_guard::mask(&written).into_owned()
                } else {
                    written
                };
                let response = response.map(|mut reply| {
                    if guard_on {
                        engine_output::mask_secrets(&mut reply);
                    }
                    reply
                });
                if let Some(receipt) = receipt.filter(|_| stopped_or_replaced) {
                    receipt.stopped();
                }
                // As the reply arrived: a restart during the question below must not discard it.
                let stopping = cancel.is_cancelled();
                let replaced = model_cancel.is_cancelled();
                let early = match &response {
                    Ok(reply) => {
                        let settings = &visibility["settings"]["task_progress"];
                        Box::pin(Self::early_flag(
                            &app,
                            &id,
                            &generation,
                            &cancel,
                            settings,
                            reply,
                        ))
                        .await
                    }
                    Err(_) => EarlyFlag::default(),
                };
                // An unreadable access answer is no refusal (#605): the reply is kept and the
                // check repeated without the lock.
                let mut unread_return = 0u32;
                let (_guard, mut run, model_authorized) = loop {
                    let guard = app.step_hold(&id).await;
                    let mut run = app.run(&id).await?;
                    if run["generation"] != generation || status(&run) != "running" {
                        break (guard, run, false);
                    }
                    let error = match app.run_model_grant(&run).await {
                        Ok(authorized) => break (guard, run, authorized),
                        Err(error) => error,
                    };
                    if cancel.is_cancelled()
                        && Self::preserve_restart_interruption(&app, &mut run).await?
                    {
                        return Ok(());
                    }
                    if super::unread_access_stop(&mut run, &error, &mut unread_return) {
                        app.save(&mut run).await?;
                        return Ok(());
                    }
                    drop(guard);
                    tokio::select! {
                        () = cancel.cancelled() => {}
                        () = tokio::time::sleep(super::UNREAD_ACCESS_WAIT) => {}
                    }
                };
                if run["generation"] != generation || status(&run) != "running" {
                    if cancel.is_cancelled() && run["stopped_by"] == "user" {
                        let mut text = written;
                        // A whole reply, stopped while its status was asked: it is shown and
                        // counts for the day. The ended run itself takes no more changes.
                        if let Ok(reply) = &response {
                            let output = reply["output"].as_array();
                            let whole = engine_output::text(output.map_or(&[][..], Vec::as_slice));
                            if !whole.trim().is_empty() {
                                text = whole;
                            }
                            X::record_usage(&mut run, reply);
                            crate::usage_ledger::record_own_reply(&mut run);
                            let paid = crate::usage_ledger::paid_step(&run, &access);
                            Self::ledger_turn(&app, &access, &run, paid).await;
                        }
                        app.store.after_stop(&run, &text).await?;
                    }
                    return Ok(());
                }
                // The status answers were used, whatever becomes of this reply.
                Self::record_status_calls(&mut run, &early.served);
                // Shadow (P3): the grant against the step's revision answer; never decides.
                app.shadow_check_at(
                    super::revision_shadow::Kind::ModelReturn,
                    super::revision_shadow::baseline(&id, &generation).as_ref(),
                    &super::revision_shadow::Observed {
                        model_authorized: Some(model_authorized),
                        ..Default::default()
                    },
                    super::revision_shadow::candidate_of(&run),
                )
                .await;
                if !model_authorized {
                    run["status"] = json!("stopped");
                    run["error"] = json!(
                        app.access_stop_text(&run, "Access changed during model call")
                            .await
                    );
                    app.save(&mut run).await?;
                    return Ok(());
                }
                if stopping || app.shutoff().await? {
                    if Self::preserve_restart_interruption(&app, &mut run).await? {
                        return Ok(());
                    }
                    run["status"] = json!("stopped");
                    run["error"] =
                        json!("Provider response discarded after cancellation or shutoff");
                    app.save(&mut run).await?;
                    return Ok(());
                }
                // Only the model call was cancelled ("send now"): discard its partial
                // response, take the waiting message and call the model again.
                if replaced {
                    if app.apply_steering(&mut run).await? {
                        run["phase"] = json!("model");
                        app.save(&mut run).await?;
                        context_accounting.reset();
                    }
                    continue;
                }
                // Reset the bounded freshness retries only after the provider was polled.
                // A change detected by the final source fence must retain its prior count.
                run["context_rebuilds"] = json!(0);
                match response {
                    Err(error) => {
                        if cancel.is_cancelled() {
                            run["status"] = json!("stopped");
                            run["error"] = json!("Provider request interrupted");
                        } else if context_limit_foldable(&run, &error) {
                            run["context_limit_folds"] =
                                json!(run["context_limit_folds"].as_u64().unwrap_or(0) + 1);
                            run["context_limit_fold"] = json!(true);
                            run["phase"] = json!("model");
                            app.save(&mut run).await?;
                            context_accounting.reset();
                            drop(_guard);
                            continue;
                        } else {
                            app.trusted_model_failure(&mut run, &error, None).await?;
                        }
                        let payload = json!({"run_id":id,
                        "failover_state":run["failover_state"],"error":run["error"]});
                        app.store
                            .save_run_observed(&mut run, "model_selection_failure", &payload)
                            .await?;
                        drop(_guard);
                        if !cancel.is_cancelled() {
                            tokio::time::sleep(Duration::from_secs(2)).await;
                        }
                        return Ok(());
                    }
                    Ok(response) => {
                        X::record_usage(&mut run, &response);
                        crate::usage_ledger::record_own_reply(&mut run);
                        let paid = crate::usage_ledger::paid_step(&run, &access);
                        Self::ledger_turn(&app, &access, &run, paid).await;
                        super::cache_estimate::log_call(&sid, &id, &run);
                        super::cache_estimate::reply_received(&sid);
                        // The chat's last model call, kept across restarts (D16).
                        app.store
                            .put(
                                &super::cache_estimate::stored_key(&sid),
                                &super::cache_estimate::stored_call(&model_key, crate::now()),
                            )
                            .await?;
                        let usage_row = super::cache_estimate::activity_item(&run);
                        compaction_activity(
                            &mut run,
                            format!("usage:{}", uuid::Uuid::new_v4()),
                            usage_row,
                        );
                        // A completed reply ends this call's failover attempt: the next
                        // call starts with a fresh retry budget and no carried-over
                        // response or tool-effect flags. The pinned candidate and its
                        // history stay; a live uncertain effect is checked at failure.
                        if run["failover_state"].is_object() {
                            run["failover_state"]["retries"] = json!(0);
                            run["failover_state"]["response_started"] = json!(false);
                            run["failover_state"]["uncertain_tool_effect"] = json!(false);
                        }
                        super::failure::retry_answered(&mut run);
                        // The session stays on an alias that answered until its next reorder.
                        if let Some(stick) = super::failure::stick_to_save(&mut run) {
                            app.store
                                .put(&super::failure::stick_key(&sid), &stick)
                                .await?;
                        }
                        let mut output = response["output"]
                            .as_array()
                            .ok_or_else(|| anyhow!("Missing provider output"))?
                            .clone();
                        let controls = output
                            .iter()
                            .filter(|v| {
                                v["type"] == "function_call"
                                    && v["name"] == crate::tool_output::CONTROL_NAME
                            })
                            .cloned()
                            .collect::<Vec<_>>();
                        for call in controls {
                            let enabled = run["tool_context_policy"]["enabled"] == true;
                            let result = crate::tool_output::control(&mut run, &call, enabled);
                            output.push(
                                json!({"type":"function_call_output","call_id":call["call_id"],
                            "output":result.to_string()}),
                            );
                        }
                        // Stray flag/note lines a model copies from guidance or logs leave the
                        // reply before it joins history or is shown.
                        let mut output = reply_trailer(&run, &output)?.unwrap_or(output);
                        engine_output::canonical_build_calls(&mut output);
                        let output = &output;
                        let calls =
                            engine_output::tool_calls(output, crate::tool_output::CONTROL_NAME);
                        let called: std::collections::BTreeMap<_, _> = calls
                            .iter()
                            .filter_map(|call| call["name"].as_str())
                            .filter_map(|name| {
                                plugin_bindings
                                    .get(name)
                                    .map(|binding| (name.to_owned(), binding.clone()))
                            })
                            .collect();
                        if !called.is_empty() {
                            run["plugin_bindings"] = json!(called);
                        }
                        for item in output {
                            run["input"]
                                .as_array_mut()
                                .expect("run input is an array")
                                .push(item.clone());
                        }
                        let text = engine_output::text(output);
                        let publication_policy = app.current_workflow_policy().await?;
                        workflow::record(
                            &mut run,
                            &publication_policy,
                            &workflow::Input::ModelOutput {
                                output_digest: digest(&json!(output)),
                            },
                            workflow::Decision::Pass,
                        )?;
                        advance_turn(&mut run);
                        run["attempt"] = json!(0);
                        run["calls"] = json!(calls);
                        run["call_index"] = json!(0);
                        run["phase"] = json!("tools");
                        // A turn-end nudge is for the one call that answered it.
                        run["task_nudge"] = Value::Null;
                        let closing_enabled = closing_enabled(&run, &publication_policy)?;
                        if calls.is_empty() {
                            if text.trim().is_empty() {
                                let continuations =
                                    run["reasoning_only_completions"].as_u64().unwrap_or(0);
                                if (engine_output::continuation(
                                    output,
                                    crate::tool_output::CONTROL_NAME,
                                ) || engine_output::empty_reply(output))
                                    && continuations < 2
                                {
                                    run["reasoning_only_completions"] = json!(continuations + 1);
                                    run["phase"] = json!("model");
                                    let counter = app
                                        .store
                                        .save_run_observed_counted(
                                            &mut run,
                                            "model_output",
                                            &json!({"output":output}),
                                        )
                                        .await?;
                                    // LONG-RUN S3: the next step reuses this copy (A4 rule).
                                    held_run = super::HeldRun::after_save(run, counter);
                                    continue;
                                }
                                let kinds = output
                                    .iter()
                                    .map(|item| item["type"].as_str().unwrap_or("unknown"))
                                    .collect::<Vec<_>>();
                                tracing::warn!(run_id=%id, output_types=?kinds,
                                "Provider completed without an assistant message or tool call");
                                let (task_sid, _, _) = webagent_context::assets::identity(
                                    &run,
                                    app.store.current_user_id(),
                                )?;
                                let open_work = app
                                    .store
                                    .background_scan(Some(&task_sid))
                                    .await?
                                    .iter()
                                    .filter(|task| !super::background::finished(task))
                                    .map(|task| {
                                        format!(
                                            "{} ({})",
                                            task["name"].as_str().unwrap_or("task"),
                                            task["status"].as_str().unwrap_or("open")
                                        )
                                    })
                                    .collect::<Vec<_>>();
                                let detail = engine_output::no_reply_detail(
                                    output,
                                    run["input"].as_array().map_or(&[][..], Vec::as_slice),
                                    model_turn(&run),
                                    &selection.model,
                                    continuations,
                                    &open_work,
                                );
                                run["status"] = json!("failed");
                                run["error"] = json!("Provider completed without a final reply; verify the selected model");
                                super::failure::set_operator_detail(&mut run, Some(detail));
                                app.store
                                    .save_run_observed(
                                        &mut run,
                                        "model_output",
                                        &json!({"output":output}),
                                    )
                                    .await?;
                                return Ok(());
                            }
                            // SESSION TASKS: user requests the run answered without tool work
                            // are set aside and finished sections close with the reply as
                            // summary, so keeping the list costs no model call. A run that ends
                            // waiting on its own background work (a broker check or release)
                            // keeps its sections open: the result arrives as a notice that
                            // starts the next run.
                            {
                                let (task_sid, _, _) = webagent_context::assets::identity(
                                    &run,
                                    app.store.current_user_id(),
                                )?;
                                let waiting = app
                                    .store
                                    .background_scan(Some(&task_sid))
                                    .await?
                                    .iter()
                                    .any(|task| {
                                        task["run_id"] == json!(id)
                                            && !super::background::finished(task)
                                    });
                                // TASK NUDGE: a reply that would leave task work undone and
                                // names no blocker continues the run with a reminder instead
                                // (docs/task-progress.md). The reply stays shown in the chat.
                                if !waiting {
                                    match Self::task_turn_end(
                                        &app,
                                        &mut run,
                                        &task_sid,
                                        &visibility["settings"]["task_progress"],
                                        early,
                                        output,
                                    )
                                    .await
                                    {
                                        Ok(true) => {
                                            let output = mark_step_end(&mut run, output);
                                            app.store
                                                .save_run_observed(
                                                    &mut run,
                                                    "model_output",
                                                    &json!({"output":output,"keep_live":true}),
                                                )
                                                .await?;
                                            // A message the user sent meanwhile joins the next
                                            // call, as after any other step.
                                            app.apply_steering(&mut run).await?;
                                            run["phase"] = json!("model");
                                            let counter = app.save_counted(&mut run).await?;
                                            // LONG-RUN S3: the next step reuses this copy.
                                            held_run = super::HeldRun::after_save(run, counter);
                                            continue;
                                        }
                                        Ok(false) => {}
                                        Err(error) => tracing::warn!(run_id=%id, %error,
                                            "turn-end task check skipped"),
                                    }
                                }
                                // Settling is bookkeeping: a failure never fails the turn.
                                // Task Progress off on the Abilities page writes no list.
                                if run["task_off"] != true {
                                    if let Err(error) = Box::pin(app.native.session_tasks_end(
                                        app.store.records(),
                                        &task_sid,
                                        &id,
                                        (!waiting).then_some(text.as_str()),
                                    ))
                                    .await
                                    {
                                        tracing::warn!(run_id=%id, %error, "task list settle skipped");
                                    }
                                }
                            }
                            if text.len() > publication_policy.max_publication_bytes {
                                workflow::record(
                                    &mut run,
                                    &publication_policy,
                                    &workflow::Input::Publication {
                                        text_digest: digest(&json!(text)),
                                    },
                                    workflow::Decision::Reject {
                                        reason: "Publication exceeds configured limit".into(),
                                    },
                                )?;
                                run["status"] = json!("paused");
                                run["error"] =
                                    json!("Publication exceeds configured limit; review required");
                                app.store
                                    .save_run_observed(
                                        &mut run,
                                        "model_output",
                                        &json!({"output":output}),
                                    )
                                    .await?;
                                return Ok(());
                            }
                            match gate_protocol::evaluate_publication(
                                &publication_policy,
                                text.len(),
                            )? {
                                gate_protocol::GateOutcome::Pass => {}
                                gate_protocol::GateOutcome::Reject {
                                    module_id,
                                    reason_code,
                                } => {
                                    workflow::record(&mut run,&publication_policy,
                                    &workflow::Input::Publication {
                                        text_digest:digest(&json!(text)) },
                                    workflow::Decision::Reject {
                                        reason:format!("Publication module {module_id} rejected: {reason_code}") })?;
                                    run["status"] = json!("paused");
                                    run["error"] = json!("Publication rejected by configured gate");
                                    app.store
                                        .save_run_observed(
                                            &mut run,
                                            "model_output",
                                            &json!({"output":output}),
                                        )
                                        .await?;
                                    return Ok(());
                                }
                            }
                            // Journal model output before any following user interaction.
                            // Terminal insertion uses the same stable interaction keys, so
                            // publication and restart cannot duplicate the private output.
                            app.store
                                .save_run_observed(
                                    &mut run,
                                    "model_output",
                                    &json!({"output":output}),
                                )
                                .await?;
                            if app.apply_steering(&mut run).await? {
                                run["phase"] = json!("model");
                                let counter = app.save_counted(&mut run).await?;
                                context_accounting.reset();
                                // LONG-RUN S3: the next step reuses this copy (A4 rule).
                                held_run = super::HeldRun::after_save(run, counter);
                                continue;
                            }
                            // The status call answers after publication: the code-decided
                            // flag (or none) is shown now and the note is marked pending.
                            if closing_enabled && run["closing"].is_null() {
                                run["closing_pending"] =
                                    settled(&run, Self::code_flag(&app, &run).await);
                            }
                            match publication::terminal(
                                &app.store,
                                &mut run,
                                output,
                                &text,
                                &publication_policy,
                            )
                            .await
                            {
                                Ok(()) => {
                                    // The reply is shown; a status the reply did not give is
                                    // asked for now, outside the run and its history.
                                    if closing_enabled && run["closing"].is_null() {
                                        Self::start_closing_call(&app, &run, output);
                                    }
                                    return Ok(());
                                }
                                Err(error)
                                    if error.to_string().contains(
                                        "Pending followup prevents terminal publication",
                                    ) =>
                                {
                                    run["phase"] = json!("model");
                                    let counter = app.save_counted(&mut run).await?;
                                    // LONG-RUN S3: the next step reuses this copy (A4 rule).
                                    held_run = super::HeldRun::after_save(run, counter);
                                    continue;
                                }
                                Err(error) => return Err(error),
                            }
                        }
                        let auto_promote = run["promotion_mode"] == "auto";
                        if auto_promote && engine_output::message_exceeds(output, 16384) {
                            // Keep the provider output private and pause explicitly. A
                            // rejected public row must not leave a half-saved model turn.
                            run["status"] = json!("paused");
                            run["error"] = json!("Auto promotion message exceeds 16384 bytes");
                            app.store
                                .save_run_observed(
                                    &mut run,
                                    "model_output",
                                    &json!({"output":output}),
                                )
                                .await?;
                            return Ok(());
                        }
                        let counter = app
                            .store
                            .save_run_observed_counted(
                                &mut run,
                                "model_output",
                                &json!({"output":output,
                            "auto_promote":auto_promote}),
                            )
                            .await?;
                        // LONG-RUN S3: the model asked for tools; the next step (the tool
                        // step) reuses this copy while the run's counter is still this one.
                        held_run = super::HeldRun::after_save(run, counter);
                    }
                }
            } else {
                hold.stop();
                match Self::execute_tool_step(
                    &app,
                    run,
                    guard.take().expect("a tool step opens no read-only window"),
                    &workflow_policy,
                    &access,
                    &sid,
                    &id,
                    &generation,
                    &cancel,
                    &agent_id,
                )
                .await?
                {
                    std::ops::ControlFlow::Continue(held) => {
                        held_run = held;
                        continue;
                    }
                    std::ops::ControlFlow::Break(()) => return Ok(()),
                }
            }
        }
    }
}

/// The running request a background summary may copy; see `start_background_compaction`.
struct BackgroundRequest<'a> {
    sid: &'a str,
    selection: &'a provider::ProviderSelection,
    input: &'a [Value],
    schemas: &'a [Value],
    instructions: &'a str,
    effort: Option<&'a str>,
    envelope_bytes: usize,
    ceiling: usize,
    /// Failed bridge forks in a row for this session (reset by a finished summary).
    fork_failures: u64,
    /// The running model may write this summary from its warm cache (D14).
    self_summary: bool,
    /// The running model's roster entry, under which its own summaries' usage counts.
    entry_id: &'a str,
}

/// Marks `run`, a temporary view that is never saved, so that its model calls are recorded as
/// summaries whichever model answers them.
fn summary_view(mut run: Value) -> Value {
    run["call_kind"] = json!("summary");
    run
}

/// The Compaction model's next call for a fold: the dispatch view of the run on that role's
/// admission-pinned plan and cursor, its provider selection and roster entry, and the effort
/// it runs at: its row's default effort, else the provider's (D13).
struct CompactionCall {
    run: Value,
    selection: provider::ProviderSelection,
    entry_id: String,
    effort: Option<String>,
}

impl CompactionCall {
    /// The call for `run`'s pinned Compaction plan; an error names a missing Compaction model.
    fn of(run: &Value, default_model: &str) -> Result<Self> {
        let dispatch = summary_view(role_dispatch_run(run, ModelRole::Compaction)?);
        let selection =
            provider::ProviderSelection::parse(&dispatch["provider_selection"], default_model)?;
        let index = dispatch["failover_state"]["candidate_index"]
            .as_u64()
            .unwrap_or(0) as usize;
        let candidate = &dispatch["selection_plan"]["candidates"][index];
        let effort = webagent_models::providers::supported(
            selection.provider,
            &selection.model,
            candidate["default_effort"].as_str(),
        );
        Ok(Self {
            entry_id: candidate["entry_id"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            run: dispatch,
            selection,
            effort,
        })
    }

    /// This call as a block-fold model.
    fn block_model(self) -> super::block_compaction::BlockModel {
        super::block_compaction::BlockModel {
            run: self.run,
            selection: self.selection,
            entry_id: self.entry_id,
            effort: self.effort,
        }
    }

    /// The Compaction model at the run's cursor and every backup after it, in order.
    fn backups(run: &Value, default_model: &str) -> Vec<super::block_compaction::BlockModel> {
        let start = run["compaction_failover_state"]["candidate_index"]
            .as_u64()
            .unwrap_or(0) as usize;
        let count = run["compaction_selection_plan"]["candidates"]
            .as_array()
            .map_or(0, Vec::len);
        (start..count.max(start + 1))
            .filter_map(|index| {
                let mut view = run.clone();
                view["compaction_failover_state"]["candidate_index"] = json!(index);
                Self::of(&view, default_model).ok().map(Self::block_model)
            })
            .collect()
    }

    /// The Compaction call, else the running model when no Compaction model can be used
    /// (none appointed and the Default model cannot stand in).
    fn of_or_running(run: &Value, default_model: &str) -> Result<Self> {
        Self::of(run, default_model).or_else(|_| {
            let model = Self::running(run, default_model)?;
            Ok(Self {
                run: model.run,
                selection: model.selection,
                entry_id: model.entry_id,
                effort: model.effort,
            })
        })
    }

    /// The running model, at the chat's own cursor, as a dedicated summary model: it gets
    /// the same block prompts, never the chat's in-cache self-summary request.
    fn running(run: &Value, default_model: &str) -> Result<super::block_compaction::BlockModel> {
        let selection =
            provider::ProviderSelection::parse(&run["provider_selection"], default_model)?;
        let index = run["failover_state"]["candidate_index"]
            .as_u64()
            .unwrap_or(0) as usize;
        let candidate = &run["selection_plan"]["candidates"][index];
        let effort = webagent_models::providers::supported(
            selection.provider,
            &selection.model,
            candidate["default_effort"].as_str(),
        );
        Ok(super::block_compaction::BlockModel {
            run: summary_view(run.clone()),
            entry_id: candidate["entry_id"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            selection,
            effort,
        })
    }
}

/// Count a compaction call's usage, just recorded as the run's latest, under the model that
/// ran it as well (D19): `compaction_usage` holds each model's share of the run's total, so
/// the usage chart shows it under that model, marked as compaction.
fn record_compaction_usage(run: &mut Value, entry_id: &str, model: &str, owner: &str) {
    crate::usage_ledger::record_compaction_share(run, entry_id, model, owner);
}

/// Starts the error of a run paused because its summary could not be used.
const SUMMARY_REFUSED: &str = "Context summary paused";

/// A fold made only because the cache was lost is an optimization: when no model could write it,
/// the run goes on with its history as it is, and folds again only if that is over the limit.
/// True when `run` goes on; a needed fold, or a run that waits or stopped otherwise, stays as is.
fn skip_optional_fold(run: &mut Value, fold_reason: &str) -> bool {
    let failed = run["status"] == "paused"
        && run["error"].as_str().is_some_and(|error| {
            error.starts_with(super::failure::COMPACTION_FAILED)
                || error.starts_with(SUMMARY_REFUSED)
        })
        && crate::balance_wait::waiting(run).is_none();
    if fold_reason != "cache_lost" || !failed || run["cache_lost"]["fold"] != true {
        return false;
    }
    run["cache_lost"]["fold"] = json!(false);
    run["status"] = json!("running");
    run["error"] = Value::Null;
    super::failure::set_operator_detail(run, None);
    true
}

/// What a status call asks the Run status model for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum StatusAsk {
    /// The finished run's flag, note and suggestions, as the agent's settings require them.
    Full,
    /// The flag alone, for the turn-end check of a reply that may still get a reminder.
    FlagOnly,
}

/// A Run status call the model answered, and the model that served it.
struct StatusCall {
    response: Value,
    entry_id: String,
    model: String,
    connection_owner_id: String,
}

/// How long the whole turn-end flag check may take. Shorter in tests, which wait for it.
const EARLY_FLAG_DEADLINE: Duration = Duration::from_secs(if cfg!(feature = "test-support") {
    5
} else {
    60
});

/// The flag check made before the lock: the flag, its activity rows, and the answered Run status
/// calls, whose usage counts even when the flag does not.
#[derive(Default)]
struct EarlyFlag {
    flag: Option<String>,
    rows: Vec<Value>,
    served: Vec<StatusCall>,
}

/// Task work a reply would leave undone: the reminder, the work named for the status, and the
/// reminders used of those allowed.
struct TasksLeft {
    nudge: String,
    left: String,
    used: u64,
    of: u64,
}

/// Whether the agent wants a Run status and the publication policy selects it.
fn closing_enabled(run: &Value, policy: &workflow::Policy) -> Result<bool> {
    // A hidden Chat designer run has no reader for a status, note or suggestions.
    if run["designer_hidden"] == true {
        return Ok(false);
    }
    let closing: gate_controls::AgentClosing =
        serde_json::from_value(run["closing_settings"].clone()).unwrap_or_default();
    Ok(closing.active()
        && gate_registry::selected(policy, workflow::Checkpoint::Publication)?
            .iter()
            .any(|item| item.id == gate_registry::CLOSING_STATUS))
}

/// The message items of a reply.
fn reply_messages(output: &[Value]) -> Vec<Value> {
    output
        .iter()
        .filter(|item| item["type"] == "message")
        .cloned()
        .collect()
}

/// Shorter attempts an oversize fold summary gets before the run pauses.
const SUMMARY_RETRIES: u64 = 2;

/// Record that `plan`'s summary came back longer than its block may hold, so the next pass
/// asks for a shorter one. False once the plan has had [`SUMMARY_RETRIES`] attempts (or for
/// an empty summary, which is no length to shorten).
fn note_summary_retry(run: &mut Value, plan: &context_compaction::Plan, previous: &str) -> bool {
    let previous = previous.trim();
    let limit = plan.summary_limit();
    if previous.is_empty() || previous.len() <= limit {
        return false;
    }
    let same = run["summary_retry"]["source_digest"] == plan.source_digest.as_str();
    let attempt = if same {
        run["summary_retry"]["attempt"].as_u64().unwrap_or(0) + 1
    } else {
        1
    };
    if attempt > SUMMARY_RETRIES {
        return false;
    }
    run["summary_retry"] = json!({"source_digest":plan.source_digest,"attempt":attempt,
        "previous":previous,"limit_bytes":limit});
    true
}

/// The summary call's input: the prompt, and, when this plan's last summary was too long,
/// that attempt and a request to shorten it, so the model works from its own text (the same
/// summary conversation, continued).
fn summary_retry_input(run: &Value, plan: &context_compaction::Plan, prompt: String) -> Vec<Value> {
    let mut input = vec![json!({"role":"user","content":prompt})];
    let retry = &run["summary_retry"];
    if retry["source_digest"] == plan.source_digest.as_str() {
        if let (Some(previous), Some(limit)) =
            (retry["previous"].as_str(), retry["limit_bytes"].as_u64())
        {
            input.push(json!({"role":"assistant","content":previous}));
            input.push(json!({"role":"user","content":format!(
                "That summary is {} characters, over the limit of {limit}. Rewrite it in \
                 fewer than {limit} characters, in the same sections: keep every user \
                 instruction, decision, exact detail and open item, and shorten or drop \
                 narration and anything a later step does not need. Return only the summary.",
                previous.len()
            )}));
        }
    }
    input
}

/// The usage of every successful call of a chunked summary, added up field by field.
fn summed_usage<'a>(responses: impl Iterator<Item = &'a Value>) -> Value {
    let mut total = json!({});
    for response in responses {
        add_usage(&mut total, &response["usage"]);
    }
    total
}

/// Adds the numbers of `usage` to `total`, also inside a `_details` object. A bridge's account
/// `limits` are no amounts to add.
fn add_usage(total: &mut Value, usage: &Value) {
    for (key, value) in usage.as_object().into_iter().flatten() {
        if value.is_object() && key.ends_with("_details") {
            if total[key].is_null() {
                total[key] = json!({});
            }
            add_usage(&mut total[key], value);
        } else if value.is_number() {
            total[key] = match (total[key].as_u64(), value.as_u64()) {
                (Some(a), Some(b)) => json!(a.saturating_add(b)),
                _ if total[key].is_null() => value.clone(),
                _ => json!(total[key].as_f64().unwrap_or(0.0) + value.as_f64().unwrap_or(0.0)),
            };
        }
    }
}

/// Ends a background summary's job: `done` with a summary its plan accepts, else `failed`.
fn finish_summary_job(job: &mut Value, plan: &context_compaction::Plan, summary: Option<String>) {
    match summary {
        Some(summary) if summary.trim().len() <= plan.summary_limit() => {
            job["state"] = json!("done");
            job["summary"] = json!(summary);
        }
        summary => {
            job["state"] = json!("failed");
            job["error"] = json!(if summary.is_some() {
                "The summary was too long"
            } else {
                "The summary was too long and shortening it failed"
            });
        }
    }
}

/// One background summary to start: its plan, the private message a same-model fork adds,
/// why it runs (`automatic` at the trigger, `requested` by the agent's task fold or `/compact`) and the
/// user's focus, if any.
struct BackgroundFold {
    plan: context_compaction::Plan,
    message: String,
    reason: &'static str,
    focus: Option<String>,
}

/// The session-list note shown when the Run status call gives no note.
const NOTE_UNAVAILABLE: &str = "Summary note not available";

/// Queue one activity row for the next run save. Rows are stored in `interactions`
/// under an activity-only step (`compaction:`, `usage:`), which session context assembly
/// skips.
fn compaction_activity(run: &mut Value, step: String, item: Value) {
    let entry = json!({"step":step,"item":item});
    match run["_activity_items"].as_array_mut() {
        Some(items) => items.push(entry),
        None => run["_activity_items"] = json!([entry]),
    }
}

/// The arguments of this model step's `task_list_write` calls that have not run yet: the
/// task gate counts them as made. One that already ran is in the stored list, and judging it
/// again would add a second copy of a section it opened (session ca1ed93c). A serial step has
/// run the calls before `call_index`; a parallel batch marks each finished call `done` (its
/// gates all run before any call does).
fn unrun_list_writes(run: &Value) -> Vec<Value> {
    let ran = |index: usize| match run["batch"].as_array() {
        Some(items) => items.get(index).is_some_and(|item| item["state"] == "done"),
        None => (index as u64) < run["call_index"].as_u64().unwrap_or(0),
    };
    run["calls"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .filter(|(index, call)| call["name"] == "task_list_write" && !ran(*index))
        .filter_map(|(_, call)| call["arguments"].as_str())
        .filter_map(|arguments| serde_json::from_str::<Value>(arguments).ok())
        .collect()
}

/// With task work left after the last turn-end nudge (`run["task_left"]`), a status that
/// calls the work done (`complete`, `unverified`) is `incomplete`; a flag that names a
/// blocker (`needs_input`, `waiting`, `failed`) stays (docs/task-progress.md).
fn task_left_flag(run: &Value, status: &mut Value) {
    if run["task_left"].is_string()
        && matches!(status["flag"].as_str(), Some("complete" | "unverified"))
    {
        status["flag"] = json!("incomplete");
    }
}

/// A reply the turn-end check sent back ended its step but not the run: its assistant
/// messages get the `STEP_END` mark (provider-contracts), in the run's input and in the
/// output saved for later runs, so the next step's tool calls never join them and the
/// history already sent stays the same (bridge sessions and provider caches see an append).
fn mark_step_end(run: &mut Value, output: &[Value]) -> Vec<Value> {
    use webagent_provider_contracts::{item_type, role, STEP_END};
    let mut marked = output.to_vec();
    for item in &mut marked {
        if item_type(item) == "message" && role(item) == "assistant" {
            item[STEP_END] = json!(true);
        }
    }
    // The output is the end of the input: it was added when the reply arrived.
    if let Some(input) = run["input"].as_array_mut() {
        let start = input.len().saturating_sub(output.len());
        for (current, (original, marked)) in
            input[start..].iter_mut().zip(output.iter().zip(&marked))
        {
            if current == original {
                current.clone_from(marked);
            }
        }
    }
    marked
}

/// A final reply with stray `flag:`/`note:` lines cut from its last text (models copy them
/// from guidance or logs; the status comes from the System model's call). `None` when the
/// reply has no such block or calls tools.
fn reply_trailer(run: &Value, output: &[Value]) -> Result<Option<Vec<Value>>> {
    let Ok(settings) =
        serde_json::from_value::<gate_controls::AgentClosing>(run["closing_settings"].clone())
    else {
        return Ok(None);
    };
    if !engine_output::tool_calls(output, crate::tool_output::CONTROL_NAME).is_empty() {
        return Ok(None);
    }
    let config = gate_registry::closing_config()?;
    let Some(index) = output.iter().rposition(|item| item["type"] == "message") else {
        return Ok(None);
    };
    let mut items = output.to_vec();
    let content = &mut items[index]["content"];
    let text = match content {
        Value::String(text) => text,
        Value::Array(parts) => match parts.iter_mut().rev().find_map(|part| match part {
            Value::Object(part) => match part.get_mut("text") {
                Some(Value::String(text)) => Some(text),
                _ => None,
            },
            _ => None,
        }) {
            Some(text) => text,
            None => return Ok(None),
        },
        _ => return Ok(None),
    };
    let (shown, _) = gate_controls::split_trailer(text, &config, &settings);
    if shown == *text {
        return Ok(None);
    }
    *text = shown;
    Ok(Some(items))
}

/// A summary call that outlived `summary_timeout_seconds`. It is a temporary failure that
/// sent no effect, so a hard-limit fold retries it like an unanswered model call and a
/// background summary fails without stopping the run.
pub(super) fn summary_timed_out(seconds: u64) -> anyhow::Error {
    crate::provider::typed_failure(
        webagent_models::model_selection::FailureKind::Transient,
        false,
        format!("Context summary timed out after {seconds} s (summary_timeout_seconds)"),
    )
}

/// Leave the compacting phase with a result row; `outcome` holds `summary` or `error`.
fn compaction_result(run: &mut Value, step: &str, mut outcome: Value) {
    run["phase"] = json!("model");
    outcome["type"] = json!("compaction_result");
    compaction_activity(run, format!("{step}:result"), outcome);
}

/// A tool-step result that holds no copy of the run (RUN-SAVE A4).
fn held_none(flow: std::ops::ControlFlow<()>) -> std::ops::ControlFlow<(), Option<super::HeldRun>> {
    match flow {
        std::ops::ControlFlow::Continue(()) => std::ops::ControlFlow::Continue(None),
        std::ops::ControlFlow::Break(()) => std::ops::ControlFlow::Break(()),
    }
}

/// Whether this turn is an administrator's own: an administrator asking in a chat they own.
/// An administrator writing in someone else's chat is not (docs/issue-reporting.md): their
/// agent's reports wait for the chat owner's Send, nothing is filed as friction at once, and
/// the content-free counts go by the agent's owner like anyone's.
fn own_admin_turn(owner: &str, run: &Value, administrator: bool) -> bool {
    administrator && run["requester_user_id"].as_str().unwrap_or(owner) == owner
}

/// Friction detection's settings from step `visibility`: on while the agent's Issue Reporting
/// toggle is on (its manifest default: Operator only); the thresholds take their defaults.
fn improvement_settings(visibility: &Value) -> Value {
    json!({"enabled": ability_on(visibility, "issue_reporting", false)})
}

/// The run's message promotion: the agent's own while the message-visibility gate is selected,
/// none otherwise. A hidden Chat designer run answers only through designer_propose and nobody
/// reads its chat, so it gets none and is offered no publish tool (docs/designer-agent.md).
fn promotion_mode(
    run: &Value,
    gate_selected: bool,
    agent: gate_controls::PromotionMode,
) -> gate_controls::PromotionMode {
    if run["designer_hidden"] == true || !gate_selected {
        gate_controls::PromotionMode::None
    } else {
        agent
    }
}

/// The status of a run that reached a run limit: paused, for someone to continue, except a hidden
/// Chat designer run, which nobody can continue, so it fails and the page stops waiting at once.
fn limit_status(run: &Value) -> &'static str {
    if run["designer_hidden"] == true {
        "failed"
    } else {
        "paused"
    }
}

/// The effort asked of the plan's candidate `index`: the conversation's choice while the model
/// it was chosen for answers, else the agent's default for the candidate. A stand-in for a
/// chosen entry the owner's catalog switch refuses uses its own default, as a backup does.
fn requested_effort(run: &Value, index: usize) -> Option<&str> {
    let plan = &run["selection_plan"];
    let candidate = &plan["candidates"][index];
    let chosen = &plan["custom_entry_id"];
    let own = index == 0 && (chosen.is_null() || *chosen == candidate["entry_id"]);
    own.then(|| run["chat_effort"].as_str())
        .flatten()
        .or_else(|| candidate["default_effort"].as_str())
}

/// Whether ability `id` is on for the agent (its Abilities page toggle): its saved visibility
/// is not `off`; an unsaved one is `unsaved`, as the catalog's own default for that ability.
fn ability_on(visibility: &Value, id: &str, unsaved: bool) -> bool {
    visibility["visibility"][id]
        .as_str()
        .map_or(unsaved, |mode| mode != "off")
}

/// Whether this step leaves the chat's task list out: Task Progress is off, or the list belongs
/// to a part of the chat the person does not see.
fn task_list_off(visibility: &Value, access: &access::authority::LiveAccess) -> bool {
    !ability_on(visibility, "task_progress", true) || !access.sees_whole_chat()
}

/// Whether this turn showed the user a choice or form panel still awaiting an answer: one
/// drawn since the user's last message (an answer arrives as a new user message).
fn open_panel(run: &Value) -> bool {
    since_message(run).iter().any(|item| {
        item["type"] == "function_call"
            && item["name"]
                .as_str()
                .is_some_and(|name| name.ends_with("ask_user_form"))
            && item["arguments"]
                .as_str()
                .and_then(|arguments| serde_json::from_str::<Value>(arguments).ok())
                .is_some_and(|arguments| {
                    matches!(arguments["type"].as_str(), Some("choice" | "form"))
                        && arguments["dismiss"] != true
                })
    })
}

/// The run's input after the newest message.
fn since_message(run: &Value) -> &[Value] {
    let input = run["input"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let start = input
        .iter()
        .rposition(|item| item["role"] == "user")
        .map_or(0, |index| index + 1);
    &input[start..]
}

/// Whether the newest browser call since the last message found the person's app closed
/// (`app_closed`, docs/browser-page-away.md): the work goes on when they are back.
fn app_left(run: &Value) -> bool {
    since_message(run)
        .iter()
        .rev()
        .filter(|item| item["type"] == "function_call_output")
        .filter_map(|item| serde_json::from_str::<Value>(item["output"].as_str()?).ok())
        .find(|result| result["source_kind"] == "untrusted_browser_observation")
        .is_some_and(|result| result["app_closed"] == true)
}

/// What is kept as `closing_pending` when the reply is published: the flag code decided, and
/// whether a closed app ended the run ([`published`]).
fn settled(run: &Value, flag: Option<&str>) -> Value {
    json!({"flag":flag,"app_left":app_left(run)})
}

/// What was settled right before the reply was published: a finished run keeps no input
/// (`finished_record`), so what code reads from it is gone when the status call answers.
fn published(run: &Value) -> &Value {
    static NOTHING: Value = Value::Null;
    if run["status"] == "completed" {
        &run["closing_pending"]
    } else {
        &NOTHING
    }
}

/// Puts the next prompt `Continue` first in the `status` of a run that [`app_left`] ended.
fn offer_continue(run: &Value, status: &mut Value) {
    const CONTINUE: &str = "Continue";
    if !app_left(run) && published(run)["app_left"] != true {
        return;
    }
    let mut prompts = vec![json!(CONTINUE)];
    if let Some(given) = status["suggestions"].as_array() {
        prompts.extend(
            given
                .iter()
                .filter(|text| **text != CONTINUE)
                .take(2)
                .cloned(),
        );
    }
    status["suggestions"] = json!(prompts);
}

/// The text of the reply's message items.
fn reply_text(output: &[Value]) -> String {
    let mut text = String::new();
    for item in output.iter().filter(|item| item["type"] == "message") {
        match &item["content"] {
            Value::String(part) => text.push_str(part),
            Value::Array(parts) => {
                for part in parts {
                    text.push_str(part["text"].as_str().unwrap_or_default());
                    text.push('\n');
                }
            }
            _ => {}
        }
    }
    text
}

/// The reminder for a reply that asks the user without an `ask_user_form` call this turn:
/// it claims a form was shown, lists numbered options to pick from, or (in Plan mode) ends on
/// a question. `None` when the reply looks like none of these.
fn form_hint(reply: &str, plan: bool) -> Option<&'static str> {
    let lower = reply.to_lowercase();
    let claims = [
        "form below",
        "form above",
        "panel below",
        "presented a form",
        "presented the form",
        "form should now show",
        "sent a form",
        "sent you a form",
        "showed a form",
        "shown a form",
        "fill in the form",
        "fill out the form",
    ];
    if claims.iter().any(|claim| lower.contains(claim)) {
        return Some(
            "Your reply says a form was shown, but no ask_user_form call succeeded this turn. \
             Call ask_user_form now, or reword the reply so it does not claim a form.",
        );
    }
    let numbered = lower
        .lines()
        .filter(|line| {
            let line = line.trim_start().trim_start_matches(['*', '-', ' ']);
            let digits = line.chars().take_while(char::is_ascii_digit).count();
            digits > 0 && matches!(line[digits..].chars().next(), Some('.' | ')'))
        })
        .count();
    let picks = ["which", "pick", "choose", "reply with", "prefer", "?"];
    if numbered >= 2 && picks.iter().any(|word| lower.contains(word)) {
        return Some(
            "Your reply lists numbered options for the user to pick from. For a clickable \
             answer, call ask_user_form with those options; if a typed reply is intended, end \
             the turn as it is.",
        );
    }
    let last = lower.lines().rev().find(|line| !line.trim().is_empty());
    if plan && last.is_some_and(|line| line.contains('?')) {
        return Some(
            "Plan mode asks its questions with ask_user_form. Call it now with this question, \
             or end the turn as it is if no decision is needed.",
        );
    }
    None
}

/// Whether a blocker status a reply claims holds against the run: `failed` needs a tool call
/// that failed this run; `needs_input` stays the model's judgement. A `waiting` claim never
/// holds here, since background work still running was settled first. A claim that does not
/// hold gets the reminder.
fn blocker_holds(flag: &str, failures: u64) -> bool {
    match flag {
        "failed" => failures > 0,
        "needs_input" => true,
        _ => false,
    }
}

#[cfg(test)]
mod requested_effort_tests {
    use super::*;

    #[test]
    fn a_chosen_effort_stays_with_the_model_it_was_chosen_for() {
        let run = |custom: Value| {
            json!({"chat_effort":"high","selection_plan":{"custom_entry_id":custom,
                "candidates":[{"entry_id":"mine","default_effort":"low"},
                    {"entry_id":"spare","default_effort":"medium"}]}})
        };
        for (custom, index, effort) in [
            (json!("mine"), 0, "high"),
            // The mode's own model: the composer shows its efforts as "Mode default".
            (Value::Null, 0, "high"),
            // "mine" answers for the refused "cloud".
            (json!("cloud"), 0, "low"),
            (json!("mine"), 1, "medium"),
        ] {
            assert_eq!(requested_effort(&run(custom), index), Some(effort));
        }
    }
}
#[cfg(test)]
mod own_admin_turn_tests {
    use super::own_admin_turn;
    use serde_json::json;

    #[test]
    /// An administrator's turn is their own only in a chat they own.
    fn an_administrator_owns_a_turn_only_in_their_own_chat() {
        assert!(own_admin_turn(
            "admin",
            &json!({"requester_user_id": "admin"}),
            true
        ));
        assert!(own_admin_turn("admin", &json!({}), true));
        assert!(!own_admin_turn(
            "member",
            &json!({"requester_user_id": "admin"}),
            true
        ));
        assert!(!own_admin_turn(
            "member",
            &json!({"requester_user_id": "member"}),
            false
        ));
    }
}

#[cfg(test)]
mod turn_end_tests {
    #[test]
    fn a_claimed_blocker_holds_only_when_the_run_bears_it_out() {
        use super::blocker_holds;
        assert!(blocker_holds("needs_input", 0));
        assert!(blocker_holds("failed", 1));
        assert!(!blocker_holds("failed", 0));
        for flag in ["waiting", "complete", "unverified"] {
            assert!(!blocker_holds(flag, 1), "{flag}");
        }
    }

    #[test]
    fn replies_that_ask_without_a_form_get_a_hint() {
        use super::{form_hint, reply_text};
        use serde_json::json;
        let reply = reply_text(&[json!({"type":"message",
            "content":[{"type":"output_text","text":"I've presented the options in the form below."}]})]);
        assert!(form_hint(&reply, false)
            .unwrap()
            .contains("no ask_user_form call"));
        let menu = "Which one?\n1. Fast\n2. Safe";
        assert!(form_hint(menu, false).unwrap().contains("numbered options"));
        assert!(form_hint("Should I go ahead?", true)
            .unwrap()
            .contains("Plan mode"));
        // No hint for a plain report, steps that ask nothing, or a question outside Plan.
        assert!(form_hint("Done. The check passed.", true).is_none());
        assert!(form_hint("Steps:\n1. Edit\n2. Release", false).is_none());
        assert!(form_hint("Should I go ahead?", false).is_none());
        // #323: presenting results is no form claim; saying a form shows is.
        assert!(form_hint("I presented the results above.", false).is_none());
        assert!(form_hint("The form should now show your options.", false).is_some());
    }

    #[test]
    fn a_run_the_closed_app_stopped_waits_for_the_person() {
        use super::{app_left, offer_continue, published, settled};
        use serde_json::{json, Value};
        let user = json!({"role":"user","content":"go"});
        let out = |result: Value| json!({"type":"function_call_output","call_id":"c","output":result.to_string()});
        let seen = "untrusted_browser_observation";
        let closed = out(json!({"status":"failed","app_closed":true,"source_kind":seen}));
        let other = out(json!({"status":"success","output":"{\"app_closed\":true}"}));
        let read = out(json!({"status":"success","output":{"app_closed":true},"source_kind":seen}));
        let run = |items: Vec<&Value>| json!({"input":items});
        assert!(app_left(&run(vec![&user, &closed, &other])));
        assert!(
            !app_left(&run(vec![&user, &closed, &read])),
            "they came back"
        );
        assert!(!app_left(&run(vec![&closed, &user])), "and wrote");
        assert!(!app_left(&run(vec![&user, &other])) && !app_left(&json!({})));
        let mut status = json!({"suggestions":["Show it","Continue","Stop","More"]});
        offer_continue(&run(vec![&user, &closed]), &mut status);
        assert_eq!(
            status["suggestions"],
            json!(["Continue", "Show it", "Stop"])
        );
        let mut status = json!({"flag":"complete"});
        offer_continue(&run(vec![&user]), &mut status);
        assert!(status["suggestions"].is_null());
        // The status is asked for after publication, when the run has no input any more.
        let mut ended = run(vec![&user, &closed]);
        ended["closing_pending"] = settled(&ended, Some("needs_input"));
        ended["status"] = json!("completed");
        let ended = crate::repository::finished_record(&ended);
        assert!(!app_left(&ended) && published(&ended)["flag"] == "needs_input");
        offer_continue(&ended, &mut status);
        assert_eq!(status["suggestions"], json!(["Continue"]));
        let mut goes_on = run(vec![&user]);
        goes_on["closing_pending"] = ended["closing_pending"].clone();
        goes_on["status"] = json!("running");
        assert!(published(&goes_on).is_null(), "a new message came first");
    }

    #[test]
    fn only_an_unanswered_choice_or_form_panel_is_open() {
        use super::open_panel;
        use serde_json::json;
        let panel = |kind: &str| {
            json!({"type":"function_call","name":"ask_user_form",
                "arguments":json!({"type":kind}).to_string()})
        };
        let user = json!({"role":"user","content":"hi"});
        assert!(open_panel(&json!({"input":[user, panel("form")]})));
        assert!(open_panel(&json!({"input":[user, panel("choice")]})));
        assert!(!open_panel(&json!({"input":[user, panel("status")]})));
        // An answer arrives as a later user message, closing the panel.
        assert!(!open_panel(&json!({"input":[panel("form"), user]})));
        assert!(!open_panel(&json!({"input":[user]})));
    }
}

#[cfg(test)]
mod step_end_tests {
    use super::mark_step_end;
    use serde_json::json;

    /// A nudged reply's assistant message is marked in the run input and the saved output;
    /// earlier history and its other items stay as they were.
    #[test]
    fn a_nudged_reply_is_marked_where_it_was_added() {
        let reply = json!({"type":"message","role":"assistant","content":"done"});
        let reasoning = json!({"type":"reasoning","summary":[]});
        let earlier = json!({"type":"message","role":"assistant","content":"done"});
        let mut run = json!({"input":[earlier.clone(), reasoning.clone(), reply.clone()]});
        let marked = mark_step_end(&mut run, &[reasoning.clone(), reply.clone()]);
        assert_eq!(marked[0], reasoning);
        assert_eq!(marked[1]["step_end"], true);
        assert_eq!(run["input"][0], earlier);
        assert_eq!(run["input"][1], reasoning);
        assert_eq!(run["input"][2], marked[1]);
    }
}

#[cfg(test)]
mod ability_toggle_tests {
    use super::{ability_on, improvement_settings, limit_status, promotion_mode};
    use serde_json::json;

    /// The Issue Reporting toggle alone turns friction detection on.
    #[test]
    fn friction_detection_follows_the_issue_reporting_toggle() {
        let on = json!({"visibility":{"issue_reporting":"on_request"}});
        assert_eq!(improvement_settings(&on)["enabled"], true);
        let off = json!({"visibility":{"issue_reporting":"off"}});
        assert_eq!(improvement_settings(&off)["enabled"], false);
        assert_eq!(improvement_settings(&json!({}))["enabled"], false);
    }

    /// A hidden Chat designer run fails at a run limit; any other run pauses.
    #[test]
    fn a_hidden_designer_run_fails_at_a_run_limit_and_others_pause() {
        assert_eq!(limit_status(&json!({})), "paused");
        assert_eq!(limit_status(&json!({"designer_hidden": true})), "failed");
    }

    /// A hidden Chat designer run gets no promotion, so no publish tool; any other run keeps the
    /// agent's while the gate is selected.
    #[test]
    fn a_hidden_designer_run_gets_no_promotion() {
        use super::gate_controls::PromotionMode;
        let manual = PromotionMode::Manual;
        assert_eq!(promotion_mode(&json!({}), true, manual), manual);
        assert_eq!(
            promotion_mode(&json!({}), false, manual),
            PromotionMode::None
        );
        assert_eq!(
            promotion_mode(&json!({"designer_hidden": true}), true, manual),
            PromotionMode::None
        );
    }

    /// An unsaved toggle takes the ability's own default.
    #[test]
    fn unsaved_toggle_takes_the_default() {
        let saved = json!({"visibility":{"task_progress":"off"}});
        assert!(!ability_on(&saved, "task_progress", true));
        assert!(ability_on(&json!({}), "task_progress", true));
        assert!(!ability_on(&json!({}), "issue_reporting", false));
    }
}

/// Record one tool result in the run: the warn-only repeat warning, workflow, skill selection
/// (`apply_skill_selection`: the policy's selection rule), context assets, tool output, health,
/// improvement events, task counters, the function output and any publish reminder. A plain
/// function so a ledger outside the runtime (the storage core's action recovery) can call it.
pub fn append_tool(
    run: &mut Value,
    result: &Value,
    apply_skill_selection: impl FnOnce(&mut Value, &Value),
) -> Result<()> {
    // A repeat the level's warn-only repeat guard let run carries its warning.
    let warned;
    let result = match run["pending"].get_mut("repeat_warning").map(Value::take) {
        Some(warning) if !warning.is_null() => {
            let mut value = result.clone();
            tools::retry_guard::add_repeat_warning(&mut value, &warning);
            warned = value;
            &warned
        }
        _ => result,
    };
    workflow::record_tool_result(run, result)?;
    // A direct call of an outside agent has no prompt, so it loads nothing for its chat: the
    // guide it asked for is in the result.
    if !super::outside::call(run) {
        let previous_tools = run["selected_tools"].clone();
        let previous_skills = run["loaded_skills"].clone();
        apply_skill_selection(run, result);
        crate::context_assets::record_tool_operation(
            run,
            result,
            &previous_tools,
            &previous_skills,
        )?;
    }
    crate::tool_output::record(run, result)?;
    super::health::record_result(run, result);
    friction_observe(run, result);
    super::build_tasks::note_tool_call(run, result);
    super::auto_plus::observe(run, result);
    // Tool work this run did, for the turn-end task check; the core basics (task list,
    // skills, time, mode) are not work.
    if run["pending"]["name"]
        .as_str()
        .is_some_and(|name| !webagent_abilities::tool_definitions::is_core(name))
    {
        run["task_work_calls"] = json!(run["task_work_calls"].as_u64().unwrap_or(0) + 1);
    }
    // Failed tool calls this run, so a reply's `failed` status is checked against them.
    if matches!(
        result["status"].as_str(),
        Some("rejected" | "failed" | "error" | "denied")
    ) {
        run["task_failures"] = json!(run["task_failures"].as_u64().unwrap_or(0) + 1);
    }
    let call_id = run["pending"]["call_id"].clone();
    // A milestone result (config/chat/agent-output.json publish_hints) is followed by one
    // reminder to publish, unless this step already published. The reminder is its own
    // user message, never part of the output: the journal and the provenance fingerprint
    // keep the tool's exact text, and a bridge client receives it as an appended message.
    // In a parallel batch the message waits for the last result, so the batch's results
    // stay together after their calls.
    let batch_continues = run["batch"].as_array().is_some_and(|batch| {
        batch
            .last()
            .is_some_and(|last| last["pending"]["call_id"] != call_id)
    });
    let publish = match (run["pending"]["name"].as_str(), crate::agent_output::read()) {
        _ if batch_continues => None,
        (Some(name), Ok(config)) => config
            .matching_hint(name, result)
            .filter(|_| !published_this_step(&run["input"], &config.publish_tool.name)),
        _ => None,
    };
    let hint = publish;
    let input = run["input"].as_array_mut().expect("run input is an array");
    input
        .push(json!({"type":"function_call_output","call_id":call_id,"output":result.to_string()}));
    if let Some(hint) = hint {
        input.push(json!({"role":"user","content":hint}));
        // The journal saves the result before this message (repository.rs).
        run["publish_hint_call"] = call_id;
    } else {
        run["publish_hint_call"] = Value::Null;
    }
    run["call_index"] = json!(
        run["call_index"]
            .as_u64()
            .expect("run counters are numbers")
            + 1
    );
    run["pending"] = Value::Null;
    Ok(())
}

/// Note the friction `result` shows for the pending call on `run` (rules in
/// `webagent_improvement_reports::events`) for `improvement_flush`, which compares it with the
/// thresholds and files it in the issue tracker. The agent is not told: detection never changes
/// the tool's result or adds a message.
pub fn friction_observe(run: &mut Value, result: &Value) {
    use webagent_improvement_reports as reports;
    let events = reports::events(run, result);
    if events.is_empty() {
        return;
    }
    if !run["improvement_events"].is_array() {
        run["improvement_events"] = json!([]);
    }
    if let Some(pending) = run["improvement_events"].as_array_mut() {
        pending.extend(events);
    }
}
