//! The public projection of a run record (root split run presentation): pure JSON allowlists
//! over engine and usage projections. Nothing private (context, credentials, arguments of
//! settled calls, provider extras) reaches a reader through these. Its own crate where the
//! engine and usage meet, so neither base crate depends on the other.
use serde_json::{json, Value};

// CONTEXT-PUBLIC-SUMMARY: publish measured numeric totals only, never arbitrary
// persisted report fields, overlays, schema descriptions or transcript content.
pub fn public_context_summary(run: &Value) -> Value {
    let report = &run["context_assembly_report"];
    if report["version"] != 1 || report["scope"] != "logical_call_envelope" {
        return Value::Null;
    }
    let fields = [
        "envelope_bytes",
        "max_bytes",
        "history_json_bytes",
        "instruction_json_bytes",
        "schemas_json_bytes",
        "turn",
        "call",
    ];
    let mut summary = serde_json::Map::new();
    for field in fields {
        let Some(value) = report[field].as_u64() else {
            return Value::Null;
        };
        summary.insert(field.into(), json!(value));
    }
    summary.insert(
        "accounting".into(),
        json!("serialized_json_bytes_not_provider_tokens"),
    );
    Value::Object(summary)
}
// Project existing public run fields and fixed host component-pause metadata without private context.
/// Parallel calls awaiting recovery review: what ran, with which arguments, and the IDs
/// needed to diagnose it and to resolve each call separately.
pub fn uncertain_calls(run: &Value) -> Value {
    let calls = run["batch"].as_array().map_or_else(Vec::new, |items| {
        items
            .iter()
            // A call a restart left executing in a run under review is unresolved too.
            .filter(|item| {
                item["state"] == "uncertain"
                    || (item["state"] == "executing" && run["status"] == "recovery")
            })
            .map(|item| {
                let pending = &item["pending"];
                json!({"call_id":pending["call_id"],"name":pending["name"],
                    "arguments":pending["arguments"],"interaction_id":pending["id"],
                    "transport_request_id":pending["failure"]["transport_request_id"]})
            })
            .collect()
    });
    json!(calls)
}
/// [`public_run_with_cost`] as everybody may read it: without what catalog models cost.
pub fn public_run(run: &Value) -> Value {
    let mut view = public_run_with_cost(run);
    webagent_usage::hide_catalog_cost(&mut view["usage"]);
    view
}
// `error` is the chat user's wording; the full cause reaches operators through the notice.
/// Every cost in it, for a reader whose own rights then decide what stays
/// (`webagent_chat::controls::Held::strip_run`).
pub fn public_run_with_cost(run: &Value) -> Value {
    let mut view = json!({"id":run["id"],"session_id":run["session_id"],"status":run["status"],
        "error":run["error"].as_str().map(webagent_engine::runtime::failure::public_error),
        "component_pause":if run["status"]=="paused"&&run["component_pause"]["version"]==1&&run["component_pause"]["component"].as_str().is_some_and(webagent_engine::components::working_component) {json!({"version":1,"component":run["component_pause"]["component"],"reason":"component_unavailable"})}else{Value::Null},
        "pending":run["pending"],"uncertain":run["uncertain"],"turns":run["turns"],
        "parked":run["parked"] == true,
        "phase":known_phase(&run["phase"]),
        "uncertain_calls":uncertain_calls(run),
        "tool_failure":webagent_engine::tools::failure::project(&run["latest_tool_failure"]),
        "attachments":run["attachments"].as_array().cloned().unwrap_or_default(),
        "model":webagent_engine::output::public_run_model(run),
        "usage":webagent_usage::public(&run["usage"]),
        "compactions":run["compactions"].as_u64().unwrap_or(0),
        "context_controls":{"trigger_tokens":run["context_controls"]["trigger_tokens"].as_u64(),"tail_tokens":run["context_controls"]["tail_tokens"].as_u64(),"tail_percent":run["context_controls"]["tail_percent"].as_u64(),"tail_floor_tokens":run["context_controls"]["tail_floor_tokens"].as_u64(),"characters_per_token":run["context_controls"]["characters_per_token"].as_u64(),"bytes_per_token":run["context_controls"]["bytes_per_token"].as_f64(),"ceiling_tokens":run["context_controls"]["ceiling_tokens"].as_u64(),"merge_tokens":run["context_controls"]["merge_tokens"].as_u64(),"merge_floor_tokens":run["context_controls"]["merge_floor_tokens"].as_u64(),"merge_percent":run["context_controls"]["merge_percent"].as_u64(),"min_fold_tokens":run["context_controls"]["min_fold_tokens"].as_u64(),"summary_tokens":run["context_controls"]["summary_tokens"].as_u64(),"summarizer":run["context_controls"]["summarizer"].as_str(),"output_reserve_tokens":run["context_controls"]["output_reserve_tokens"].as_u64(),"context_tokens":run["context_controls"]["context_tokens"].as_u64()},
        "mode":run["dispatch_mode"],
        "chat_model_revision":run["chat_model_revision"].as_u64(),
        "created_at":run["created_at"].as_i64(),
        "suggestions":public_suggestions(run),
        "context_summary":public_context_summary(run)});
    // Whether the run goes on by itself (a component it waits for, a scheduled provider retry or
    // resume, an app update), so a page need not read that from the error's wording. A finished
    // run never does, whatever a field left from before says.
    let status = run["status"].as_str().unwrap_or("");
    view["resumes"] = json!(match status {
        "completed" | "failed" | "cancelled" | "stopped" | "interrupted" => false,
        // A paused run waits by itself only for a component, or up to a day for its payer's
        // balance; an app update earlier in the run
        // leaves `restart_interruption` behind, which never resumes a pause that needs a person.
        "paused" => {
            !view["component_pause"].is_null()
                || webagent_engine::balance_wait::continues(run, webagent_engine::now())
        }
        "queued" => run["provider_retry_at"].is_number() || run["restart_interruption"].is_object(),
        _ => run["restart_interruption"].is_object(),
    });
    // Who asked, never the connection. The name is what the outside agent calls itself.
    if webagent_engine::runtime::outside::started(run) {
        view["outside"] = json!({
            "client_name":webagent_engine::runtime::outside::client_name(run),
            "client_host":run["outside"]["client_host"].as_str(),
        });
    }
    view
}
/// A finished run's next-prompt suggestions, from its view or, for a full run record, its saved
/// status: at most [`MAX_SUGGESTIONS`] short strings.
fn public_suggestions(run: &Value) -> Vec<&str> {
    let list = run["suggestions"]
        .as_array()
        .or_else(|| run["closing"]["suggestions"].as_array());
    list.into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|text| !text.trim().is_empty() && text.chars().count() <= 200)
        .take(MAX_SUGGESTIONS)
        .collect()
}
/// The most suggestions a reader is sent (the closing gate's own bound is lower or equal).
const MAX_SUGGESTIONS: usize = 5;
/// The run phase a public view may show: one of a fixed set, never stored text.
pub fn known_phase(value: &Value) -> Option<&str> {
    match value.as_str()? {
        "model" => Some("model"),
        "tools" => Some("tools"),
        "compacting" => Some("compacting"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // CONTEXT-SUMMARY-REGRESSION: neither private fields nor malformed counts escape.
    #[test]
    fn summary_is_numeric_and_allowlisted() {
        let mut run = json!({"context_assembly_report":{"version":1,"scope":"logical_call_envelope","envelope_bytes":100,"max_bytes":200,"history_json_bytes":50,"instruction_json_bytes":30,"schemas_json_bytes":20,"turn":1,"call":2,"private":"SECRET"}});
        assert!(!public_context_summary(&run).to_string().contains("SECRET"));
        assert_eq!(public_context_summary(&run)["envelope_bytes"], 100);
        run["context_assembly_report"]["call"] = json!("SECRET");
        assert!(public_context_summary(&run).is_null());
    }

    /// The answers to run actions and the stored events go out as they are.
    #[test]
    fn public_run_leaves_out_what_a_catalog_model_cost() {
        let run = json!({"id":"r","usage":{"known_cost_usd":0.875,"reported_calls":1,
            "latest":{"input_tokens":4,"output_tokens":1,"cost_usd":0.875}}});
        assert!(!public_run(&run).to_string().contains("0.875"));
        assert_eq!(public_run_with_cost(&run)["usage"]["known_cost_usd"], 0.875);
    }

    #[test]
    fn public_run_shows_only_allowlisted_fields() {
        let run = json!({"id":"r","session_id":"s","status":"running","phase":"secret phase",
            "input":[{"content":"PRIVATE"}],"credential":"PRIVATE",
            "batch":[{"state":"uncertain","pending":{"call_id":"c","name":"shell",
                "arguments":{"command":"ls"},"id":"i"}},
                {"state":"done","pending":{"call_id":"d","name":"shell","arguments":{"x":"PRIVATE"}}}]});
        let public = public_run(&run);
        assert!(!public.to_string().contains("PRIVATE"));
        assert!(public["phase"].is_null());
        assert_eq!(public["uncertain_calls"].as_array().map(Vec::len), Some(1));
        assert_eq!(public["uncertain_calls"][0]["call_id"], "c");
        assert_eq!(public_run(&json!({"phase":"tools"}))["phase"], "tools");
    }

    #[test]
    fn public_run_says_whether_it_goes_on_by_itself() {
        assert_eq!(public_run(&json!({"status":"failed"}))["resumes"], false);
        assert_eq!(
            public_run(&json!({"status":"queued","provider_retry_at":1_800_000_000}))["resumes"],
            true
        );
        let restarted =
            json!({"status":"running","restart_interruption":{"kind":"runtime_restart"}});
        assert_eq!(public_run(&restarted)["resumes"], true);
        // Fields left from before never make a finished run look like it goes on.
        for status in ["completed", "failed", "cancelled", "stopped"] {
            let left = json!({"status":status,"provider_retry_at":1_800_000_000,
                "restart_interruption":{"kind":"runtime_restart"}});
            assert_eq!(public_run(&left)["resumes"], false, "{status}");
        }
        let limit = json!({"status":"paused","provider_retry_at":1_800_000_000});
        assert_eq!(public_run(&limit)["resumes"], false);
        let updated_earlier =
            json!({"status":"paused","restart_interruption":{"kind":"runtime_restart"}});
        assert_eq!(public_run(&updated_earlier)["resumes"], false);
        let waiting = json!({"status":"paused",
            "component_pause":{"version":1,"component":webagent_engine::components::ASSETS}});
        assert_eq!(public_run(&waiting)["resumes"], true);
    }

    #[test]
    fn a_run_of_an_outside_agent_names_it_without_its_connection() {
        let run = json!({"outside":{"kind":"call","connection_id":"PRIVATE","line_id":"PRIVATE",
            "client_name":"Claude","client_host":"claude.ai"}});
        assert_eq!(
            public_run(&run)["outside"],
            json!({"client_name":"Claude","client_host":"claude.ai"})
        );
        assert!(public_run(&json!({})).get("outside").is_none());
    }

    #[test]
    fn suggestions_come_from_the_view_or_the_saved_status() {
        let view = json!({"suggestions":["Add tests","",7,"x".repeat(201),"Ship it"]});
        assert_eq!(
            public_run(&view)["suggestions"],
            json!(["Add tests", "Ship it"])
        );
        let full = json!({"closing":{"flag":"complete","suggestions":["Add tests"]}});
        assert_eq!(public_run(&full)["suggestions"], json!(["Add tests"]));
        assert_eq!(public_run(&json!({}))["suggestions"], json!([]));
    }
}
