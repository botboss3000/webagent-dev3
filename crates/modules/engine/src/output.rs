//! Interpret normalized provider output without authorizing or publishing it.
use serde_json::{json, Value};

pub fn tool_calls(output: &[Value], control_name: &str) -> Vec<Value> {
    output
        .iter()
        .filter(|item| item["type"] == "function_call" && item["name"] != control_name)
        .cloned()
        .collect()
}

pub fn text(output: &[Value]) -> String {
    output
        .iter()
        .filter(|item| item["type"] == "message")
        .flat_map(|item| item["content"].as_array().into_iter().flatten())
        .filter_map(|part| part["text"].as_str())
        .collect::<Vec<_>>()
        .join("")
}

/// The reply's assistant text before the `call_id` call, with each message's ordinal in that
/// reply (its `model:<turn>:<ordinal>` step). The reply runs back to the previous tool result
/// or input item, so its first item is ordinal 0.
pub fn preceding_message(input: &[Value], call_id: &str) -> (String, Vec<usize>) {
    let Some(end) = input
        .iter()
        .position(|item| item["type"] == "function_call" && item["call_id"] == call_id)
    else {
        return (String::new(), Vec::new());
    };
    let start = input[..end]
        .iter()
        .rposition(|item| {
            item["type"] == "function_call_output"
                || item["type"].as_str().is_none()
                || item["role"]
                    .as_str()
                    .is_some_and(|role| role != "assistant")
        })
        .map_or(0, |index| index + 1);
    let reply = &input[start..end];
    let ordinals = reply
        .iter()
        .enumerate()
        .filter(|(_, item)| item["type"] == "message")
        .map(|(ordinal, _)| ordinal)
        .collect();
    (text(reply), ordinals)
}

/// When a publish call without `text` would publish a short message while an earlier, longer
/// assistant message of the same turn (after the last user input and the last publish call)
/// lies outside its reply, return the start of that earlier message: the caller refuses and
/// asks for `text`, since the model most likely meant that one.
pub fn skipped_longer_message(
    input: &[Value],
    call_id: &str,
    publish_tool: &str,
) -> Option<String> {
    let end = input
        .iter()
        .position(|item| item["type"] == "function_call" && item["call_id"] == call_id)?;
    let preceding = preceding_message(input, call_id).0;
    let turn = input[..end]
        .iter()
        .rposition(|item| {
            item["role"] == "user"
                || (item["type"] == "function_call" && item["name"] == publish_tool)
        })
        .map_or(0, |index| index + 1);
    let reply = input[..end]
        .iter()
        .rposition(|item| item["type"] == "function_call_output")
        .unwrap_or(0);
    input[turn..reply.max(turn)]
        .iter()
        .filter(|item| item["type"] == "message" && item["role"] == "assistant")
        .map(|item| text(std::slice::from_ref(item)))
        .filter(|earlier| earlier.trim().len() > preceding.trim().len())
        .last()
}

/// Mark each earlier assistant message in the model's copy of the history as private or
/// published. A reply's messages are published when the reply made no tool call (a final
/// reply) or when a later call in it publishes them (`publish_tool` without `text`); every
/// other message stayed private. Only the copy sent to the model is changed, never storage.
/// Returns the JSON bytes the labels added, so context accounting can count them.
pub fn label_history(
    input: &mut [Value],
    publish_tool: &str,
    private: &str,
    published: &str,
) -> usize {
    // A label's bytes inside a JSON string, plus the space after it.
    let json_len = |label: &str| serde_json::to_string(label).map_or(0, |s| s.len() - 2) + 1;
    let mut added = 0;
    let mut start = 0;
    while start < input.len() {
        let assistant = |item: &Value| {
            item["type"] == "function_call"
                || item["type"] == "reasoning"
                || (item["type"] == "message" && item["role"] == "assistant")
        };
        if !assistant(&input[start]) {
            start += 1;
            continue;
        }
        let end = input[start..]
            .iter()
            .position(|item| !assistant(item))
            .map_or(input.len(), |offset| start + offset);
        let calls = input[start..end]
            .iter()
            .any(|item| item["type"] == "function_call");
        for index in start..end {
            if input[index]["type"] != "message" {
                continue;
            }
            let shown = !calls
                || input[index + 1..end].iter().any(|item| {
                    item["type"] == "function_call"
                        && item["name"] == publish_tool
                        && item["arguments"]
                            .as_str()
                            .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
                            .is_none_or(|args| args.get("text").is_none())
                });
            let label = if shown { published } else { private };
            if let Some(text) = input[index]["content"][0]["text"].as_str() {
                let labelled = format!("{label} {text}");
                input[index]["content"][0]["text"] = Value::String(labelled);
                added += json_len(label);
            }
        }
        start = end;
    }
    added
}

pub fn continuation(output: &[Value], control_name: &str) -> bool {
    (!output.is_empty() && output.iter().all(|item| item["type"] == "reasoning"))
        || output.iter().any(|item| item["name"] == control_name)
}

pub fn message_exceeds(output: &[Value], max_bytes: usize) -> bool {
    output
        .iter()
        .filter(|item| item["type"] == "message")
        .any(|item| {
            item["content"]
                .as_array()
                .map(|parts| {
                    parts
                        .iter()
                        .filter_map(|part| part["text"].as_str())
                        .map(str::len)
                        .sum::<usize>()
                        > max_bytes
                })
                .unwrap_or(false)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn said(text: &str) -> Value {
        json!({"type":"message","role":"assistant","content":[{"type":"output_text","text":text}]})
    }

    #[test]
    fn publishing_without_text_refuses_when_a_longer_message_came_before_a_tool_call() {
        let call = |name: &str, id: &str| json!({"type":"function_call","name":name,"call_id":id,"arguments":"{}"});
        let output = |id: &str| json!({"type":"function_call_output","call_id":id,"output":"ok"});
        let poem = "Roses lean on the fence at dusk and the long light folds them in";
        let input = vec![
            json!({"role":"user","content":"write a poem"}),
            said(poem),
            call("read", "a"),
            output("a"),
            said("Poem 1 is posted below."),
            call("publish_main_message", "p"),
        ];
        assert_eq!(
            skipped_longer_message(&input, "p", "publish_main_message").as_deref(),
            Some(poem)
        );
        // The long message in the call's own reply is what gets published: no refusal.
        let input = vec![
            json!({"role":"user","content":"write a poem"}),
            said("Poem 1 is posted below."),
            call("read", "a"),
            output("a"),
            said(poem),
            call("publish_main_message", "p"),
        ];
        assert_eq!(
            skipped_longer_message(&input, "p", "publish_main_message"),
            None
        );
        // A message an earlier publish call already covered does not count.
        let input = vec![
            json!({"role":"user","content":"go"}),
            said(poem),
            call("publish_main_message", "q"),
            output("q"),
            said("Done."),
            call("publish_main_message", "p"),
        ];
        assert_eq!(
            skipped_longer_message(&input, "p", "publish_main_message"),
            None
        );
    }

    #[test]
    fn history_labels_mark_published_and_private_agent_messages() {
        let mut input = vec![
            json!({"role":"user","content":"go"}),
            said("working"),
            json!({"type":"function_call","name":"read","call_id":"a","arguments":"{}"}),
            json!({"type":"function_call_output","call_id":"a","output":"x"}),
            said("milestone"),
            json!({"type":"function_call","name":"publish_main_message","call_id":"b","arguments":"{}"}),
            json!({"type":"function_call_output","call_id":"b","output":"ok"}),
            said("retyped"),
            json!({"type":"function_call","name":"publish_main_message","call_id":"c","arguments":"{\"text\":\"other\"}"}),
            json!({"type":"function_call_output","call_id":"c","output":"ok"}),
            said("final"),
        ];
        let before = serde_json::to_vec(&input).unwrap().len();
        let added = label_history(&mut input, "publish_main_message", "(p)", "(P)");
        assert_eq!(serde_json::to_vec(&input).unwrap().len(), before + added);
        let text = |i: usize| input[i]["content"][0]["text"].as_str().unwrap().to_owned();
        assert_eq!(text(1), "(p) working");
        assert_eq!(text(4), "(P) milestone");
        assert_eq!(text(7), "(p) retyped");
        assert_eq!(text(10), "(P) final");
        assert_eq!(input[0]["content"], "go");
    }

    #[test]
    fn tool_calls_preserve_order_and_exclude_private_controls() {
        let output = vec![
            json!({"type":"function_call","name":"read","call_id":"a"}),
            json!({"type":"function_call","name":"context_assets"}),
            json!({"type":"message","name":"read"}),
            json!({"type":"function_call","name":"write","call_id":"b"}),
        ];
        assert_eq!(
            tool_calls(&output, "context_assets"),
            vec![output[0].clone(), output[3].clone()]
        );
    }

    #[test]
    fn text_joins_message_parts_and_ignores_nontext_content() {
        let output = vec![
            json!({"type":"reasoning","content":[{"text":"private"}]}),
            json!({"type":"message","content":[{"text":"Hello "},{"image":"x"},{"text":"world"},{"text":3}]}),
            json!({"type":"message","content":null}),
            json!({"type":"message","content":[{"text":"!"}]}),
        ];
        assert_eq!(text(&output), "Hello world!");
        assert_eq!(text(&[]), "");
    }

    #[test]
    fn preceding_message_is_the_same_reply_before_the_call() {
        let msg = |role: &str, text: &str| json!({"type":"message","role":role,"content":[{"text":text}]});
        let call = |id: &str| json!({"type":"function_call","call_id":id,"name":"x"});
        let input = vec![
            msg("user", "ask"),
            msg("assistant", "old note"),
            call("a"),
            json!({"type":"function_call_output","call_id":"a"}),
            json!({"type":"reasoning"}),
            msg("assistant", "Plan: "),
            msg("assistant", "do X"),
            call("b"),
            call("publish"),
        ];
        assert_eq!(
            preceding_message(&input, "publish"),
            ("Plan: do X".to_owned(), vec![1, 2])
        );
        assert_eq!(
            preceding_message(&input, "a"),
            ("old note".to_owned(), vec![0])
        );
        assert_eq!(
            preceding_message(&[msg("user", "ask"), call("c")], "c"),
            (String::new(), vec![])
        );
        assert_eq!(
            preceding_message(&input, "missing"),
            (String::new(), vec![])
        );
    }

    #[test]
    fn continuation_preserves_reasoning_and_control_rules() {
        assert!(!continuation(&[], "context_assets"));
        assert!(continuation(
            &[json!({"type":"reasoning"})],
            "context_assets"
        ));
        assert!(!continuation(
            &[json!({"type":"reasoning"}), json!({"type":"message"})],
            "context_assets"
        ));
        assert!(continuation(
            &[json!({"type":"function_call","name":"context_assets"})],
            "context_assets"
        ));
        assert!(continuation(
            &[json!({"type":"unknown","name":"context_assets"})],
            "context_assets"
        ));
        assert!(!continuation(
            &[json!({"type":"function_call","name":"read"})],
            "context_assets"
        ));
    }

    #[test]
    fn message_limit_counts_utf8_bytes_and_combines_parts_per_message() {
        let output = vec![json!({"type":"message","content":[{"text":"é"},{"text":"ab"}]})];
        assert!(!message_exceeds(&output, 4));
        assert!(message_exceeds(&output, 3));
        let boundary = vec![
            json!({"type":"message","content":[{"text":"a".repeat(8192)},{"text":"b".repeat(8192)}]}),
        ];
        assert!(!message_exceeds(&boundary, 16384));
        assert!(message_exceeds(&boundary, 16383));
    }

    #[test]
    fn message_limit_does_not_combine_messages_or_nonmessage_text() {
        let output = vec![
            json!({"type":"message","content":[{"text":"abcd"}]}),
            json!({"type":"message","content":[{"text":"efgh"}]}),
            json!({"type":"reasoning","content":[{"text":"private-long-text"}]}),
            json!({"type":"message","content":false}),
        ];
        assert!(!message_exceeds(&output, 4));
        assert!(!message_exceeds(&[], 0));
    }
}

/// Project only safe model identity fields for public run views.
/// Each model's share of the run's usage that its compaction calls used (`compaction_usage`,
/// keyed by roster entry), limited to numbers and the model's entry id and name, at most 16.
pub fn public_compaction_usage(run: &Value) -> Value {
    let Some(rows) = run["compaction_usage"].as_object() else {
        return Value::Null;
    };
    let text =
        |value: &Value| -> String { value.as_str().unwrap_or("").chars().take(128).collect() };
    let mut result = serde_json::Map::new();
    for (key, row) in rows.iter().take(16) {
        let mut public = json!({"entry_id":text(&row["entry_id"]),"model":text(&row["model"]),
            "calls":row["calls"].as_u64().unwrap_or(0),
            "known_cost_usd":row["known_cost_usd"].as_f64().filter(|v| v.is_finite() && *v >= 0.0)});
        for field in [
            "input_tokens",
            "output_tokens",
            "cached_input_tokens",
            "cache_write_tokens",
        ] {
            public[field] = json!(row[field].as_u64().unwrap_or(0));
        }
        result.insert(key.chars().take(128).collect(), public);
    }
    Value::Object(result)
}

pub fn public_run_model(run: &Value) -> Value {
    if run["model"].is_object() {
        return json!({"entry_id":run["model"]["entry_id"],"model":run["model"]["model"]});
    }
    let index = run["failover_state"]["candidate_index"]
        .as_u64()
        .unwrap_or(0) as usize;
    let candidate = run["selection_plan"]["candidates"]
        .as_array()
        .and_then(|items| items.get(index));
    match candidate {
        Some(value) => json!({"entry_id":value["entry_id"],"model":value["upstream_model"]}),
        None => json!({"entry_id":null,"model":run["provider_selection"]["model"]}),
    }
}
