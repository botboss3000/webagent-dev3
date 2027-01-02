//! Native Anthropic Messages transport for the Claude API and every provider file with
//! `"api_style": "anthropic"`.
//! Anthropic's OpenAI-compatible route ignores effort and prompt caching, so calls use
//! `/v1/messages`: adaptive thinking, `output_config.effort`, and two cache breakpoints: on the
//! system prompt (covering tools before it) and on the last block of the shared history before
//! the per-step message, which is not saved between calls.
use super::{
    required, response_failure, transport_failure, typed_failure, CallMeter, Frames, Provider,
    ANSWER_ENDED, ANSWER_REFUSED,
};
use crate::model_selection::FailureKind;
use anyhow::{anyhow, bail, Result};
use futures_util::StreamExt;
use serde_json::{json, Map, Value};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

/// Output allowance when the model file names none; streaming keeps large caps safe.
const DEFAULT_MAX_TOKENS: usize = 64_000;

/// Translate the materialized chat-completions request into one Messages API body.
pub(super) fn messages_body(
    model: &str,
    messages: Vec<Value>,
    tools: Vec<Value>,
    cap: Option<usize>,
    effort: Option<&str>,
    adaptive_thinking: bool,
) -> Result<Value> {
    let mut system = Vec::new();
    let mut turns: Vec<Value> = Vec::new();
    // The system/developer messages after the history are temporary per-step text that is never
    // saved. A breakpoint on the newest block would miss on the next call, so the history marker
    // goes on the last block before them.
    let trail_start = messages
        .iter()
        .rposition(|m| !matches!(m["role"].as_str(), Some("system" | "developer")))
        .map_or(0, |last_history| last_history + 1);
    let mut history_blocks = None;
    for (index, message) in messages.into_iter().enumerate() {
        if index == trail_start {
            history_blocks = Some(
                turns
                    .iter()
                    .map(|t| t["content"].as_array().map_or(0, Vec::len))
                    .sum::<usize>(),
            );
        }
        let role = message["role"].as_str().unwrap_or("");
        let (role, blocks) = match role {
            // Leading instructions become the cached system prompt; later system text stays in
            // place as a user block so the cached prefix is not rewritten.
            "system" | "developer" if turns.is_empty() => {
                system.extend(content_blocks(&message["content"])?);
                continue;
            }
            "system" | "developer" | "user" => ("user", content_blocks(&message["content"])?),
            "assistant" => ("assistant", assistant_blocks(&message)?),
            "tool" => (
                "user",
                vec![json!({"type":"tool_result",
                    "tool_use_id":required(&message,"tool_call_id")?,
                    "content":tool_result_content(&message["content"])?})],
            ),
            _ => bail!("Invalid provider message role"),
        };
        if blocks.is_empty() {
            continue;
        }
        match turns.last_mut() {
            Some(last) if last["role"] == role => {
                let content = last["content"]
                    .as_array_mut()
                    .expect("turn content is an array");
                // Tool results lead their user turn, as the API requires.
                if role == "user" && blocks[0]["type"] == "tool_result" {
                    let at = content
                        .iter()
                        .take_while(|b| b["type"] == "tool_result")
                        .count();
                    content.splice(at..at, blocks);
                } else {
                    content.extend(blocks);
                }
            }
            _ => turns.push(json!({"role":role,"content":blocks})),
        }
    }
    if let Some(last) = system.last_mut() {
        last["cache_control"] = json!({"type":"ephemeral"});
    }
    // Mark the last history block: the one before the trailing temporary messages, or the last
    // block of the request when there is no trailing message.
    let total = turns
        .iter()
        .map(|t| t["content"].as_array().map_or(0, Vec::len))
        .sum::<usize>();
    let mut remaining = history_blocks.map_or(total, |blocks| blocks.min(total));
    if remaining > 0 {
        for turn in &mut turns {
            let content = turn["content"]
                .as_array_mut()
                .expect("turn content is an array");
            if remaining <= content.len() {
                content[remaining - 1]["cache_control"] = json!({"type":"ephemeral"});
                break;
            }
            remaining -= content.len();
        }
    }
    let mut body = json!({"model":model,"max_tokens":cap.unwrap_or(DEFAULT_MAX_TOKENS),
        "stream":true,"messages":turns});
    if adaptive_thinking {
        body["thinking"] = json!({"type":"adaptive"});
    }
    if !system.is_empty() {
        body["system"] = json!(system);
    }
    if !tools.is_empty() {
        body["tools"] = json!(tools.iter().map(tool).collect::<Result<Vec<_>>>()?);
        body["tool_choice"] = json!({"type":"auto"});
    }
    if let Some(effort) = effort {
        body["output_config"] = json!({"effort":effort});
    }
    Ok(body)
}

fn tool(tool: &Value) -> Result<Value> {
    let function = &tool["function"];
    let mut out = json!({"name":required(function,"name")?,
        "input_schema":if function["parameters"].is_object() {function["parameters"].clone()}
            else {json!({"type":"object","properties":{}})}});
    if let Some(description) = function["description"].as_str() {
        out["description"] = json!(description);
    }
    Ok(out)
}

/// Text and image parts; data URLs become base64 image sources.
fn content_blocks(content: &Value) -> Result<Vec<Value>> {
    if let Some(text) = content.as_str() {
        return Ok(if text.is_empty() {
            vec![]
        } else {
            vec![json!({"type":"text","text":text})]
        });
    }
    let Some(parts) = content.as_array() else {
        return Ok(vec![]);
    };
    let mut blocks = Vec::new();
    for part in parts {
        match part["type"].as_str() {
            Some("text" | "input_text" | "output_text") => {
                if let Some(text) = part["text"].as_str().filter(|t| !t.is_empty()) {
                    blocks.push(json!({"type":"text","text":text}));
                }
            }
            Some("image_url") => {
                let url = part["image_url"]["url"]
                    .as_str()
                    .or_else(|| part["image_url"].as_str())
                    .ok_or_else(|| anyhow!("Unsupported provider media part"))?;
                blocks.push(image(url)?);
            }
            _ => bail!("Unsupported provider media part"),
        }
    }
    Ok(blocks)
}

fn image(url: &str) -> Result<Value> {
    if let Some(rest) = url.strip_prefix("data:") {
        let (media_type, data) = rest
            .split_once(";base64,")
            .ok_or_else(|| anyhow!("Unsupported provider media part"))?;
        return Ok(
            json!({"type":"image","source":{"type":"base64","media_type":media_type,"data":data}}),
        );
    }
    Ok(json!({"type":"image","source":{"type":"url","url":url}}))
}

fn tool_result_content(content: &Value) -> Result<Value> {
    let blocks = content_blocks(content)?;
    Ok(if blocks.is_empty() {
        json!("")
    } else {
        json!(blocks)
    })
}

fn assistant_blocks(message: &Value) -> Result<Vec<Value>> {
    let mut blocks = content_blocks(&message["content"])?;
    for call in message["tool_calls"].as_array().into_iter().flatten() {
        let arguments = call["function"]["arguments"].as_str().unwrap_or("");
        let input: Value = if arguments.trim().is_empty() {
            json!({})
        } else {
            serde_json::from_str(arguments)
                .map_err(|_| anyhow!("Invalid Provider tool arguments"))?
        };
        blocks.push(json!({"type":"tool_use","id":required(call,"id")?,
            "name":required(&call["function"],"name")?,"input":input}));
    }
    Ok(blocks)
}

/// The failure for an answer with a stop reason the app does not know, naming the reason when it
/// is one plain word.
fn ended_as(reason: &str) -> String {
    let word = !reason.is_empty()
        && reason.len() <= 40
        && reason.bytes().all(|b| b.is_ascii_lowercase() || b == b'_');
    if word {
        format!("{ANSWER_ENDED}: it stopped with {reason}")
    } else {
        ANSWER_ENDED.to_owned()
    }
}

/// The typed failure for a stream event [`Reply::push`] refused. A refusal by the model is no
/// fault of the provider's protocol.
fn reply_failure(error: &anyhow::Error, started: bool) -> anyhow::Error {
    let detail = error.to_string();
    let kind = if detail == ANSWER_REFUSED {
        FailureKind::PolicyRejected
    } else {
        FailureKind::Protocol
    };
    typed_failure(kind, started, detail)
}

#[derive(Default)]
struct Reply {
    text: String,
    /// Open content blocks by stream index: tool calls collect their JSON arguments.
    calls: Vec<(u64, Value)>,
    usage: Map<String, Value>,
    finished: bool,
}

impl Reply {
    /// Fold one Messages stream event; returns visible text to forward.
    fn push(&mut self, event: &Value) -> Result<String> {
        match event["type"].as_str() {
            Some("message_start") => {
                if let Some(usage) = event["message"]["usage"].as_object() {
                    self.usage.extend(usage.clone());
                }
            }
            Some("content_block_start") => {
                let block = &event["content_block"];
                if block["type"] == "tool_use" {
                    let index = event["index"]
                        .as_u64()
                        .ok_or_else(|| anyhow!("Invalid Provider tool index"))?;
                    if self.calls.len() >= 128 {
                        bail!("Provider tool-call limit exceeded");
                    }
                    self.calls.push((
                        index,
                        json!({"type":"function_call",
                        "call_id":block["id"],"name":block["name"],"arguments":""}),
                    ));
                }
            }
            Some("content_block_delta") => {
                let delta = &event["delta"];
                match delta["type"].as_str() {
                    Some("text_delta") => {
                        let text = delta["text"].as_str().unwrap_or("").to_owned();
                        self.text.push_str(&text);
                        self.check_size()?;
                        return Ok(text);
                    }
                    Some("input_json_delta") => {
                        let index = event["index"].as_u64();
                        if let Some((_, call)) =
                            self.calls.iter_mut().find(|(i, _)| Some(*i) == index)
                        {
                            let joined = format!(
                                "{}{}",
                                call["arguments"].as_str().unwrap_or(""),
                                delta["partial_json"].as_str().unwrap_or("")
                            );
                            call["arguments"] = json!(joined);
                        }
                        self.check_size()?;
                    }
                    _ => {}
                }
            }
            Some("message_delta") => {
                if let Some(usage) = event["usage"].as_object() {
                    self.usage.extend(usage.clone());
                }
                match event["delta"]["stop_reason"].as_str() {
                    None => {}
                    Some("end_turn" | "tool_use" | "stop_sequence") => self.finished = true,
                    Some("max_tokens") => bail!("Provider response reached token limit"),
                    Some("refusal") => bail!(ANSWER_REFUSED),
                    Some(other) => bail!("{}", ended_as(other)),
                }
            }
            Some("error") => bail!("Provider stream reported an error"),
            _ => {}
        }
        Ok(String::new())
    }

    fn check_size(&self) -> Result<()> {
        let calls: usize = self.calls.iter().map(|(_, c)| c.to_string().len()).sum();
        if self.text.len() + calls > super::MAX_FRAME {
            bail!("Provider completion exceeded limit");
        }
        Ok(())
    }

    /// The usage so far in the form the app reads: `input_tokens` is the whole input, although
    /// Anthropic reports new, cached and cache-write tokens apart.
    fn usage(&self) -> Value {
        let n = |k: &str| self.usage.get(k).and_then(Value::as_u64).unwrap_or(0);
        let (read, written) = (
            n("cache_read_input_tokens"),
            n("cache_creation_input_tokens"),
        );
        json!({"input_tokens":n("input_tokens") + read + written,
            "output_tokens":n("output_tokens"),
            "input_tokens_details":{"cached_tokens":read,"cache_write_tokens":written}})
    }

    /// Tell `meter` what `event`, already folded in, added. Usage counts only once Anthropic
    /// reported the input: the zeros of [`Self::usage`] would look like a report.
    fn measure(&self, event: &Value, meter: &CallMeter) {
        match event["type"].as_str() {
            Some("message_start" | "message_delta") if self.usage.contains_key("input_tokens") => {
                meter.usage(&json!({"usage":self.usage()}));
            }
            Some("content_block_delta") => {
                let delta = &event["delta"];
                let field = match delta["type"].as_str() {
                    Some("text_delta") => "text",
                    Some("input_json_delta") => "partial_json",
                    Some("thinking_delta") => "thinking",
                    _ => return,
                };
                meter.received(delta[field].as_str().map_or(0, str::len));
            }
            _ => {}
        }
    }

    /// Responses-shaped output with usage the app reads (cached reads as `cached_tokens`).
    fn result(self) -> Result<Value> {
        let usage = self.usage();
        let mut output = Vec::new();
        if !self.text.is_empty() || self.calls.is_empty() {
            output.push(json!({"type":"message","role":"assistant",
                "content":[{"type":"output_text","text":self.text}]}));
        }
        for (_, mut call) in self.calls {
            if call["arguments"] == "" {
                call["arguments"] = json!("{}");
            }
            required(&call, "call_id")?;
            required(&call, "name")?;
            serde_json::from_str::<Value>(required(&call, "arguments")?)
                .map_err(|_| anyhow!("Invalid Provider tool arguments"))?;
            output.push(call);
        }
        Ok(json!({"status":"completed","output":output,"usage":usage}))
    }
}

impl Provider {
    /// Send to the provider file's Messages endpoint with the selected key only; bounded SSE with cancellation.
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn send_messages(
        &self,
        body: Value,
        wire: &super::wire::Wire,
        api_key: &str,
        response_start: Duration,
        delta: mpsc::Sender<String>,
        cancel: CancellationToken,
        meter: &CallMeter,
    ) -> Result<Value> {
        #[cfg(not(any(test, feature = "test-support")))]
        let endpoint = wire.endpoint.as_str();
        #[cfg(any(test, feature = "test-support"))]
        let endpoint = self.responses_endpoint.as_deref().unwrap_or(&wire.endpoint);
        let request = self
            .client_for(wire)
            .post(endpoint)
            .header("x-api-key", api_key)
            .header("anthropic-version", "2023-06-01")
            .header("Accept", "text/event-stream")
            .json(&body);
        let streaming = crate::settings::Settings::live().streaming;
        let response = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(typed_failure(FailureKind::Cancelled,false,"Provider request cancelled")),
            result = tokio::time::timeout(response_start, request.send()) => result
                .map_err(|_|typed_failure(FailureKind::Transient,false,"Provider connection timed out"))?
                .map_err(|e|transport_failure(e,false,"Provider connection failed"))?
        };
        if !response.status().is_success() {
            return Err(response_failure(response, &cancel).await);
        }
        let mut stream = response.bytes_stream();
        let mut frames = Frames::default();
        let mut reply = Reply::default();
        let mut started = false;
        loop {
            let chunk = tokio::select! {
                biased;
                _ = cancel.cancelled() => return Err(typed_failure(FailureKind::Cancelled,started,"Provider request cancelled")),
                result = tokio::time::timeout(Duration::from_secs(streaming.stall_seconds), stream.next()) => result.map_err(|_|typed_failure(FailureKind::Transient,started,"Provider stream stalled"))?
            };
            let Some(chunk) = chunk else {
                if reply.finished {
                    return reply
                        .result()
                        .map_err(|e| typed_failure(FailureKind::Protocol, started, e.to_string()));
                }
                return Err(typed_failure(
                    FailureKind::Transient,
                    started,
                    "Provider stream ended before completion",
                ));
            };
            let chunk =
                chunk.map_err(|e| transport_failure(e, started, "Provider stream interrupted"))?;
            for event in frames.push(&chunk).map_err(|_| {
                typed_failure(
                    FailureKind::Protocol,
                    started,
                    "Invalid Provider stream event",
                )
            })? {
                started |= event["type"] == "content_block_start";
                if event["type"] == "message_stop" && reply.finished {
                    return reply
                        .result()
                        .map_err(|e| typed_failure(FailureKind::Protocol, started, e.to_string()));
                }
                let pushed = reply.push(&event);
                // Also when it fails: a refusal and the output limit come with their usage.
                reply.measure(&event, meter);
                let text = pushed.map_err(|e| reply_failure(&e, started))?;
                if !text.is_empty() {
                    tokio::select! {
                        biased;
                        _ = cancel.cancelled() => return Err(typed_failure(FailureKind::Cancelled,started,"Provider request cancelled")),
                        sent = delta.send(text) => sent.map_err(|_|typed_failure(FailureKind::Protocol,started,"Stream consumer disconnected"))?
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translates_history_tools_and_caching() {
        let messages = vec![
            json!({"role":"system","content":"rules"}),
            json!({"role":"user","content":"hi"}),
            json!({"role":"assistant","content":"looking","tool_calls":[
                {"id":"c1","type":"function","function":{"name":"read","arguments":"{\"p\":1}"}},
                {"id":"c2","type":"function","function":{"name":"list","arguments":""}}]}),
            json!({"role":"tool","tool_call_id":"c1","content":"one"}),
            json!({"role":"tool","tool_call_id":"c2","content":"two"}),
            json!({"role":"system","content":"later"}),
        ];
        let tools = vec![
            json!({"type":"function","function":{"name":"read","description":"d",
            "parameters":{"type":"object"}}}),
        ];
        let body =
            messages_body("claude-opus-5-5", messages, tools, None, Some("high"), true).unwrap();
        assert_eq!(body["system"][0]["cache_control"]["type"], "ephemeral");
        assert!(body.get("cache_control").is_none());
        assert_eq!(body["output_config"]["effort"], "high");
        assert_eq!(body["thinking"]["type"], "adaptive");
        assert_eq!(body["tools"][0]["input_schema"]["type"], "object");
        let turns = body["messages"].as_array().unwrap();
        assert_eq!(turns.len(), 3);
        assert_eq!(turns[1]["content"][1]["input"]["p"], 1);
        assert_eq!(turns[1]["content"][2]["input"], json!({}));
        let results = turns[2]["content"].as_array().unwrap();
        assert_eq!(results[0]["tool_use_id"], "c1");
        assert_eq!(results[1]["tool_use_id"], "c2");
        assert_eq!(results[2]["text"], "later");
        // The marker sits on the last history block, before the temporary trailing message.
        assert_eq!(results[1]["cache_control"]["type"], "ephemeral");
        assert!(results[2].get("cache_control").is_none());
    }

    fn flat_blocks(body: &Value) -> Vec<Value> {
        body["messages"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|turn| turn["content"].as_array().unwrap().iter().cloned())
            .collect()
    }

    #[test]
    fn consecutive_steps_mark_the_same_shared_block() {
        let history = vec![
            json!({"role":"system","content":"rules"}),
            json!({"role":"user","content":"go"}),
            json!({"role":"assistant","content":"looking","tool_calls":[
                {"id":"c1","type":"function","function":{"name":"read","arguments":"{}"}}]}),
            json!({"role":"tool","tool_call_id":"c1","content":"one"}),
        ];
        let step = |note: &str| {
            let mut messages = history.clone();
            messages.push(json!({"role":"system","content":note}));
            messages_body("claude-opus-5-5", messages, vec![], None, None, true).unwrap()
        };
        let first = step("step one");
        let second = step("step two");
        let marked = |body: &Value| -> Vec<(usize, Value)> {
            flat_blocks(body)
                .into_iter()
                .enumerate()
                .filter(|(_, block)| block.get("cache_control").is_some())
                .collect()
        };
        let first_marks = marked(&first);
        let second_marks = marked(&second);
        assert_eq!(first_marks.len(), 1);
        assert_eq!(first_marks, second_marks);
        let first_blocks = flat_blocks(&first);
        let second_blocks = flat_blocks(&second);
        let temp_first = first_blocks.last().unwrap();
        assert_eq!(temp_first["text"], "step one");
        assert!(temp_first.get("cache_control").is_none());
        let temp_second = second_blocks.last().unwrap();
        assert_eq!(temp_second["text"], "step two");
        assert!(temp_second.get("cache_control").is_none());
    }

    #[test]
    fn request_without_trailing_message_marks_the_last_block() {
        let messages = vec![
            json!({"role":"system","content":"rules"}),
            json!({"role":"user","content":"go"}),
            json!({"role":"assistant","content":"done"}),
        ];
        let body = messages_body("claude-opus-5-5", messages, vec![], None, None, true).unwrap();
        assert!(body.get("cache_control").is_none());
        let blocks = flat_blocks(&body);
        let last = blocks.last().unwrap();
        assert_eq!(last["text"], "done");
        assert_eq!(last["cache_control"]["type"], "ephemeral");
        assert_eq!(body["thinking"]["type"], "adaptive");
        let turns = vec![json!({"role":"user","content":"go"})];
        let plain = messages_body("other-model", turns, vec![], None, None, false).unwrap();
        assert!(plain.get("thinking").is_none());
        let marks = blocks
            .iter()
            .filter(|b| b.get("cache_control").is_some())
            .count();
        assert_eq!(marks, 1);
    }

    #[test]
    fn stream_collects_text_tools_and_cache_usage() {
        let mut reply = Reply::default();
        for event in [
            json!({"type":"message_start","message":{"usage":{"input_tokens":10,
                "cache_read_input_tokens":900,"cache_creation_input_tokens":50}}}),
            json!({"type":"content_block_start","index":0,"content_block":{"type":"thinking"}}),
            json!({"type":"content_block_start","index":1,"content_block":{"type":"text"}}),
            json!({"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"ok"}}),
            json!({"type":"content_block_start","index":2,"content_block":{"type":"tool_use","id":"t1","name":"read"}}),
            json!({"type":"content_block_delta","index":2,"delta":{"type":"input_json_delta","partial_json":"{\"a\":"}}),
            json!({"type":"content_block_delta","index":2,"delta":{"type":"input_json_delta","partial_json":"2}"}}),
            json!({"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":7}}),
        ] {
            reply.push(&event).unwrap();
        }
        let out = reply.result().unwrap();
        assert_eq!(out["output"][0]["content"][0]["text"], "ok");
        assert_eq!(out["output"][1]["arguments"], "{\"a\":2}");
        assert_eq!(out["usage"]["input_tokens"], 960);
        assert_eq!(out["usage"]["input_tokens_details"]["cached_tokens"], 900);
        assert_eq!(out["usage"]["output_tokens"], 7);
    }

    #[test]
    fn token_limit_and_refusal_fail() {
        let mut reply = Reply::default();
        assert!(reply
            .push(&json!({"type":"message_delta","delta":{"stop_reason":"max_tokens"}}))
            .is_err());
        let mut ends = |reason: &str| {
            let error = reply
                .push(&json!({"type":"message_delta","delta":{"stop_reason":reason}}))
                .unwrap_err();
            let failure = reply_failure(&error, true);
            let failure = failure
                .downcast_ref::<crate::provider::ProviderFailure>()
                .unwrap();
            (failure.kind, failure.to_string())
        };
        assert_eq!(
            ends("refusal"),
            (FailureKind::PolicyRejected, ANSWER_REFUSED.to_owned())
        );
        // #795: an unknown reason is named, and only when it is a plain word.
        assert_eq!(
            ends("pause_turn"),
            (
                FailureKind::Protocol,
                format!("{ANSWER_ENDED}: it stopped with pause_turn")
            )
        );
        assert_eq!(ends("See <b>https://x").1, ANSWER_ENDED);
    }

    /// Dispatch sends only the API key as `x-api-key` to the Messages route and parses its stream.
    #[tokio::test]
    async fn dispatch_uses_messages_route_with_isolated_key() {
        use axum::{extract::State, http::HeaderMap, routing::post, Json, Router};
        use std::sync::Arc;
        use tokio::sync::Mutex;
        let captured = Arc::new(Mutex::new(None::<(HeaderMap, Value)>));
        let stream = concat!(
            "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":3}}}\n\n",
            "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"ok\"}}\n\n",
            "event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":1}}\n\n",
            "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n"
        );
        let app = Router::new()
            .route(
                "/messages",
                post(
                    move |State(state): State<Arc<Mutex<Option<(HeaderMap, Value)>>>>,
                          headers: HeaderMap,
                          Json(body): Json<Value>| async move {
                        *state.lock().await = Some((headers, body));
                        ([("content-type", "text/event-stream")], stream)
                    },
                ),
            )
            .with_state(captured.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let provider = Provider::for_test(format!("http://{addr}/messages"));
        let selection = crate::provider::ProviderSelection {
            provider: crate::provider::ProviderId::ANTHROPIC_API,
            model: "claude-opus-5-5".into(),
        };
        // The provider file is live: "high" is sent while the model offers it.
        let effort =
            crate::providers::supported(selection.provider, &selection.model, Some("high"));
        let tokens = json!({"api_key":"isolated-key","access_token":"never-forward"});
        let cancel = CancellationToken::new();
        let ready = crate::provider::CallDraft::new(
            &selection,
            vec![json!({"role":"user","content":"hi"})],
            vec![],
            "session",
            "help",
        )
        .with_reasoning_effort(effort.as_deref())
        .validate()
        .unwrap()
        .bind_credentials(&tokens, &cancel)
        .unwrap();
        let (sender, _receiver) = mpsc::channel(8);
        let result = provider.dispatch(ready, sender, cancel).await.unwrap();
        assert_eq!(result["output"][0]["content"][0]["text"], "ok");
        let capture = captured.lock().await;
        let (headers, body) = capture.as_ref().unwrap();
        assert_eq!(headers["x-api-key"], "isolated-key");
        assert!(!headers.contains_key("authorization"));
        assert_eq!(body["output_config"]["effort"], json!(effort));
        assert_eq!(body["system"][0]["text"], "help");
        assert!(!body.to_string().contains("never-forward"));
        server.abort();
    }
}
