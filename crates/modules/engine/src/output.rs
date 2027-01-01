//! Interpret normalized provider output without authorizing or publishing it.
use serde_json::{json, Value};

pub fn tool_calls(output: &[Value], control_name: &str) -> Vec<Value> {
    output
        .iter()
        .filter(|item| item["type"] == "function_call" && item["name"] != control_name)
        .cloned()
        .collect()
}

/// The `build_work` actions each agent-facing build tool offers.
pub const BUILD_TOOLS: [(&str, &[&str]); 3] = [
    (
        "build_edit",
        &[
            "begin",
            "review",
            "reservations",
            "reserve",
            "rebase",
            "heartbeat",
            "take_over",
            "recover",
            "suspend",
            "note",
            "note_remove",
            "ui_waivers",
        ],
    ),
    (
        "build_release",
        &[
            "check",
            "check_release_cancel",
            "finish",
            "reopen",
            "abandon",
            "decide",
            "wait",
            "cancel",
            "pause",
            "resume",
            "priority",
            "accept_ui_failure",
            "evidence",
            "dispute",
            "reconcile",
            "rebuild_checkout",
            "retry_verified_failed_release",
            "retry_packaging_release",
            "prepare_dependency_cache",
            "production_request",
            "lesson_flag",
            "lesson_answer",
            "stack_alone",
            "withdraw",
            "build_settings",
        ],
    ),
    (
        "build_status",
        &[
            "status",
            "lessons",
            "notes",
            "receipt",
            "preflight",
            "dependency_cache_status",
            "production_status",
            "production_list",
            "maintenance",
            "takeover_preview",
        ],
    ),
];

/// Rename each build_edit, build_release or build_status call whose action that tool offers
/// to build_work, so the engine, repeat guard and permissions see the one internal tool. A
/// call naming another action keeps its name and its own schema refuses it.
pub fn canonical_build_calls(output: &mut [Value]) {
    for item in output
        .iter_mut()
        .filter(|item| item["type"] == "function_call")
    {
        let Some((_, actions)) = BUILD_TOOLS.iter().find(|(name, _)| item["name"] == *name) else {
            continue;
        };
        let args = match &item["arguments"] {
            Value::String(text) => serde_json::from_str(text).unwrap_or(Value::Null),
            other => other.clone(),
        };
        if args["action"]
            .as_str()
            .is_some_and(|action| actions.contains(&action))
        {
            item["name"] = json!("build_work");
        }
    }
}

/// Mask secrets in a model reply's message text (`output[].content[].text`) and in the `text`
/// argument of a `publish_main_message` call, which is published to the chat as an assistant
/// message, with the secret guard's `[hidden secret]`. Every other tool call's arguments, and
/// arguments that do not parse, are left as they are.
pub fn mask_secrets(reply: &mut Value) {
    use std::borrow::Cow;
    use webagent_access::secret_guard::mask;
    let Some(output) = reply["output"].as_array_mut() else {
        return;
    };
    for item in output.iter_mut() {
        if item["type"] == "message" {
            for part in item["content"].as_array_mut().into_iter().flatten() {
                if let Some(text) = part["text"].as_str() {
                    if let Cow::Owned(masked) = mask(text) {
                        part["text"] = json!(masked);
                    }
                }
            }
        } else if item["type"] == "function_call" && item["name"] == "publish_main_message" {
            let Some(mut arguments) = item["arguments"]
                .as_str()
                .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
            else {
                continue;
            };
            let Some(Cow::Owned(masked)) = arguments["text"].as_str().map(mask) else {
                continue;
            };
            arguments["text"] = json!(masked);
            item["arguments"] = json!(arguments.to_string());
        }
    }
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

/// True when a reply has items but carries no text and no call: an empty assistant message,
/// with or without reasoning (session 40953d49, 12-07). Like a reasoning-only reply, it is
/// retried before the run fails.
pub fn empty_reply(output: &[Value]) -> bool {
    !output.is_empty()
        && text(output).trim().is_empty()
        && output
            .iter()
            .all(|item| item["type"] == "message" || item["type"] == "reasoning")
}

/// The operator detail for a run that failed because the model gave no reply: which model
/// call it was, what the reply held, the tool calls just before it, any background work still
/// open, and what resuming risks. `input` is the run's input; `open_work` names unfinished
/// background tasks.
pub fn no_reply_detail(
    output: &[Value],
    input: &[Value],
    turn: u64,
    model: &str,
    retries: u64,
    open_work: &[String],
) -> String {
    let held = if output.is_empty() {
        "nothing".to_owned()
    } else {
        let mut kinds = std::collections::BTreeMap::<&str, usize>::new();
        for item in output {
            *kinds
                .entry(item["type"].as_str().unwrap_or("unknown"))
                .or_default() += 1;
        }
        kinds
            .iter()
            .map(|(kind, count)| format!("{count} empty {kind}"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    // The batch of tool calls answered just before this model call: the calls after the
    // last assistant message in the input, with whether each has a result.
    let start = input
        .iter()
        .rposition(|item| item["type"] == "message" && item["role"] == "assistant")
        .map_or(0, |at| at + 1);
    let recent = &input[start..];
    let tools = recent
        .iter()
        .filter(|item| item["type"] == "function_call")
        .rev()
        .take(5)
        .map(|call| {
            let name = call["name"].as_str().unwrap_or("unknown");
            let answered = recent.iter().any(|item| {
                item["type"] == "function_call_output" && item["call_id"] == call["call_id"]
            });
            format!(
                "{name} ({})",
                if answered {
                    "result saved"
                } else {
                    "no result"
                }
            )
        })
        .collect::<Vec<_>>();
    let tools = if tools.is_empty() {
        "none".to_owned()
    } else {
        tools.into_iter().rev().collect::<Vec<_>>().join(", ")
    };
    let work = if open_work.is_empty() {
        "none".to_owned()
    } else {
        open_work.join(", ")
    };
    format!(
        "Model call {turn} ({model}) returned {held}: no text and no tool call, after {retries} \
         retries. Tool calls just before it: {tools}. Background work still open: {work}. \
         Resume risk: the run stopped at a model call, not a tool call, so resuming repeats no \
         tool call; check that open background work is not started again."
    )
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
    fn build_tool_calls_run_as_build_work_only_for_their_own_actions() {
        let call = |name: &str, action: &str| {
            json!({"type":"function_call","call_id":"c","name":name,
                "arguments":json!({"action":action}).to_string()})
        };
        let mut output = vec![
            call("build_release", "finish"),
            call("build_status", "status"),
            call("build_edit", "begin"),
            call("build_status", "finish"),
            call("file_read", "status"),
            call("build_release", "dispute"),
            call("build_status", "dispute"),
            call("build_release", "lesson_flag"),
            call("build_status", "lessons"),
        ];
        canonical_build_calls(&mut output);
        let names: Vec<_> = output.iter().map(|item| item["name"].clone()).collect();
        assert_eq!(
            names,
            [
                "build_work",
                "build_work",
                "build_work",
                "build_status",
                "file_read",
                "build_work",
                "build_status",
                "build_work",
                "build_work"
            ]
        );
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
    fn empty_reply_is_an_item_list_without_text_or_calls() {
        let empty = json!({"type":"message","content":[{"text":"  "}]});
        assert!(empty_reply(&[empty.clone()]));
        assert!(empty_reply(&[json!({"type":"reasoning"}), empty]));
        assert!(!empty_reply(&[]));
        assert!(!empty_reply(&[
            json!({"type":"message","content":[{"text":"hi"}]})
        ]));
        assert!(!empty_reply(&[json!({"type":"function_call","name":"x"})]));
    }

    #[test]
    fn no_reply_detail_names_the_call_tools_work_and_risk() {
        let input = vec![
            json!({"type":"message","role":"assistant","content":[{"text":"old"}]}),
            json!({"type":"function_call","call_id":"a","name":"build_work"}),
            json!({"type":"function_call_output","call_id":"a","output":"ok"}),
            json!({"type":"function_call","call_id":"b","name":"file_read"}),
        ];
        let detail = no_reply_detail(
            &[json!({"type":"message","content":[]})],
            &input,
            6,
            "gpt-x",
            2,
            &["build_work (running)".to_owned()],
        );
        assert!(detail.starts_with("Model call 6 (gpt-x) returned 1 empty message"));
        assert!(detail.contains("build_work (result saved), file_read (no result)"));
        assert!(detail.contains("Background work still open: build_work (running)"));
        assert!(detail.contains("resuming repeats no tool call"));
        assert!(no_reply_detail(&[], &[], 1, "m", 0, &[]).contains("returned nothing"));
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
    public_shares(&run["compaction_usage"])
}

/// [`public_compaction_usage`] for the run's Run status calls (`status_usage`).
pub fn public_status_usage(run: &Value) -> Value {
    public_shares(&run["status_usage"])
}

fn public_shares(shares: &Value) -> Value {
    let Some(rows) = shares.as_object() else {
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

#[cfg(test)]
mod mask_tests {
    use super::*;

    /// A secret the model writes into the text of a main-chat update is masked like a reply;
    /// another tool's arguments are left alone.
    #[test]
    fn a_published_update_text_is_masked() {
        let key = format!("{}{}", "sk-proj-", "a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6");
        let publish = json!({"text": format!("the key is {key}")}).to_string();
        let other = json!({"query": format!("{key}")}).to_string();
        let mut reply = json!({"output": [
            {"type": "function_call", "name": "publish_main_message", "arguments": publish},
            {"type": "function_call", "name": "web_search", "arguments": other},
            {"type": "function_call", "name": "publish_main_message", "arguments": "not json"},
        ]});
        mask_secrets(&mut reply);
        let published = reply["output"][0]["arguments"].as_str().unwrap();
        assert!(!published.contains(&key), "{published}");
        assert!(published.contains("[hidden secret]"));
        assert_eq!(reply["output"][1]["arguments"], json!(other));
        assert_eq!(reply["output"][2]["arguments"], json!("not json"));
    }
}
