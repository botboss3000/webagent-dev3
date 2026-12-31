//! Shared OpenAI-compatible transport, and model discovery, for the providers whose settings
//! file gives their address.
use super::wire::{bound_key, Wire};
use super::{
    required, response_failure, transport_failure, typed_failure, CallMeter, Frames, Provider,
    ProviderId, MAX_FRAME,
};
use crate::model_selection::FailureKind;
use crate::providers::ApiStyle;
use anyhow::{anyhow, bail, Result};
use futures_util::StreamExt;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

// Linked compatibility fixture delegates projection to the same planner and materializer as the registered service; the host retains compatible transport execution.
/// Compatibility fixture for the linked planner; production translation is a registered component.
/// Calls provider-projection::project, shared materialize_owned and host compatible_body; starts no network request.
#[cfg(test)]
pub(super) fn request_body(
    model: &str,
    input: Vec<Value>,
    tools: Vec<Value>,
    instructions: &str,
) -> Result<Value> {
    let request = webagent_provider_contracts::RequestV1::Project {
        version: webagent_provider_contracts::CONTRACT_VERSION,
        provider: webagent_provider_contracts::ProviderIdV1::Deepseek,
        model: model.to_owned(),
        instructions: instructions.to_owned(),
        input,
        tools,
    };
    let projection = webagent_provider_projection::project(&request)?;
    let webagent_provider_contracts::MaterializedV1::ChatCompletions { messages, tools } =
        webagent_provider_contracts::materialize_owned(request, &projection)?
    else {
        bail!("Compatible provider fixture expected");
    };
    let selection = crate::provider::ProviderSelection {
        provider: ProviderId::DEEPSEEK,
        model: model.to_owned(),
    };
    Ok(super::call::compatible_body(
        &selection,
        messages,
        tools,
        super::call::output_cap(&selection),
        "max_tokens",
    ))
}

#[derive(Default)]
struct Completion {
    content: String,
    reasoning: String,
    calls: BTreeMap<u64, Value>,
    usage: Value,
    finished: bool,
}
impl Completion {
    /// Accumulate bounded compatible text, reasoning and indexed tool fragments; retain trailing usage and reject unsuccessful finish reasons.
    fn push(&mut self, event: &Value) -> Result<(String, bool)> {
        if event["usage"].is_object() {
            self.usage = event["usage"].clone();
        }
        if event.get("error").is_some() {
            bail!("Provider stream reported an error");
        }
        let Some(choice) = event["choices"].as_array().and_then(|v| v.first()) else {
            return Ok((String::new(), false));
        };
        let delta = &choice["delta"];
        let content = delta["content"].as_str().unwrap_or("").to_owned();
        self.content.push_str(&content);
        self.reasoning
            .push_str(delta["reasoning_content"].as_str().unwrap_or(""));
        if let Some(calls) = delta["tool_calls"].as_array() {
            for part in calls {
                let index = part["index"]
                    .as_u64()
                    .ok_or_else(|| anyhow!("Invalid Provider tool index"))?;
                if index > 127 {
                    bail!("Provider tool-call limit exceeded");
                }
                let call = self.calls.entry(index).or_insert_with(
                    || json!({"type":"function_call","call_id":"","name":"","arguments":""}),
                );
                for (target, source) in [
                    ("call_id", &part["id"]),
                    ("name", &part["function"]["name"]),
                    ("arguments", &part["function"]["arguments"]),
                ] {
                    if let Some(s) = source.as_str() {
                        call[target] = json!(format!("{}{s}", call[target].as_str().unwrap_or("")));
                    }
                }
            }
        }
        if self.content.len()
            + self.reasoning.len()
            + self
                .calls
                .values()
                .map(|c| c.to_string().len())
                .sum::<usize>()
            > MAX_FRAME
        {
            bail!("Provider completion exceeded limit");
        }
        let finished = match choice["finish_reason"].as_str() {
            None => false,
            Some("stop" | "tool_calls") => true,
            Some("length") => bail!("Provider response reached token limit"),
            Some(_) => bail!("Provider completion was not successful"),
        };
        self.finished |= finished;
        Ok((content, finished))
    }
    /// Package validated tool arguments and collected reasoning into Responses-shaped output; the transport enforces successful stream completion.
    fn result(self) -> Result<Value> {
        let mut output = Vec::new();
        // Keep text on the tool-call assistant message, not a second message
        // between its calls and tool results. Reasoner needs reasoning on continuations.
        let has_calls = !self.calls.is_empty();
        if !self.content.is_empty() || !has_calls {
            output.push(json!({"type":"message","role":"assistant","content":[{"type":"output_text","text":self.content}],"deepseek_reasoning":self.reasoning}));
        }
        for mut call in self.calls.into_values() {
            required(&call, "call_id")?;
            required(&call, "name")?;
            serde_json::from_str::<Value>(required(&call, "arguments")?)
                .map_err(|_| anyhow!("Invalid Provider tool arguments"))?;
            call["deepseek_reasoning"] = json!(self.reasoning);
            output.push(call);
        }
        Ok(json!({"status":"completed","output":output,"usage":self.usage}))
    }
}
/// Tell `meter` the usage and the size of the text, thinking and tool arguments of one event.
fn measure(event: &Value, meter: &CallMeter) {
    meter.usage(event);
    let delta = &event["choices"][0]["delta"];
    let size = |text: &Value| text.as_str().map_or(0, str::len);
    let thinking = match size(&delta["reasoning_content"]) {
        0 => size(&delta["reasoning"]),
        bytes => bytes,
    };
    let arguments: usize = delta["tool_calls"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|call| size(&call["function"]["arguments"]))
        .sum();
    meter.received(size(&delta["content"]) + thinking + arguments);
}
/// Validate one whole bridge reply exactly as a finished compatible stream.
pub(super) fn bridge_result(reply: &Value, meter: &CallMeter) -> Result<Value> {
    let message = &reply["message"];
    let calls: Vec<Value> = message["tool_calls"]
        .as_array()
        .map(|calls| {
            calls
                .iter()
                .enumerate()
                .map(|(index, call)| {
                    let mut call = call.clone();
                    call["index"] = json!(index);
                    call
                })
                .collect()
        })
        .unwrap_or_default();
    let finish = if calls.is_empty() {
        "stop"
    } else {
        "tool_calls"
    };
    let mut completion = Completion::default();
    let event = json!({"choices":[{"delta":{"content":message["content"],"tool_calls":calls},"finish_reason":finish}],"usage":reply["usage"]});
    measure(&event, meter);
    completion
        .push(&event)
        .map_err(|e| typed_failure(FailureKind::Protocol, true, e.to_string()))?;
    completion
        .result()
        .map_err(|e| typed_failure(FailureKind::Protocol, true, e.to_string()))
}
impl Provider {
    /// The provider file's address, bounded bytes/time, and no secrets in query strings.
    /// `discovery` normalizes the fetched listing; it receives no credential.
    pub async fn discover_models(
        &self,
        provider: ProviderId,
        tokens: &Value,
        cancel: CancellationToken,
        discovery: &impl crate::discovery::ModelDiscovery,
    ) -> Result<Value> {
        // Jev is a decision model, not an OpenAI-compatible chat transport.
        if provider == ProviderId::Typesafe {
            if cancel.is_cancelled() {
                return Err(typed_failure(
                    FailureKind::Cancelled,
                    false,
                    "Provider discovery cancelled",
                ));
            }
            required(tokens, "api_key")?;
            return Ok(
                json!({"models":[{"id":"jev-latest","name":"Jev","display_name":"Jev","text_capable":false,"decision_capable":true,"vision_capable":false,"image_capable":false,"voice_capable":false,"video_capable":false}],"provider_acceptance_verified":false}),
            );
        }
        // The bridge has no listing endpoint: its models are the provider file's. WebAgent's
        // host discovery replaces them with the ids paired clients report when any exist.
        if provider.is_bridge() {
            required(tokens, "api_key")?;
            return Ok(
                json!({"models":crate::providers::bridge_models(provider, &[])?,
                "provider_acceptance_verified":false}),
            );
        }
        if !provider.is_configured() {
            bail!("Subscription discovery is unavailable");
        }
        let wire = Wire::with(provider, tokens)?;
        let api_key = bound_key(tokens, provider, &wire.host)?;
        #[cfg(not(any(test, feature = "test-support")))]
        let endpoint = wire.models.as_str();
        #[cfg(any(test, feature = "test-support"))]
        let endpoint = self.responses_endpoint.as_deref().unwrap_or(&wire.models);
        let read = async {
            let request = self.client_for(&wire).get(endpoint);
            let response = match wire.style {
                ApiStyle::Openai => request.bearer_auth(api_key),
                ApiStyle::Anthropic => request
                    .header("x-api-key", api_key)
                    .header("anthropic-version", "2023-06-01"),
            }
            .header("Accept", "application/json")
            .send()
            .await
            .map_err(|error| {
                transport_failure(error, false, "Provider discovery connection failed")
            })?;
            // A provider without a listing offers the models its settings file names.
            if response.status() == reqwest::StatusCode::NOT_FOUND {
                let models = crate::providers::file_models(provider);
                if !models.is_empty() {
                    return Ok(
                        json!({"models":models,"provider_acceptance_verified":false,"from_file":true}),
                    );
                }
            }
            if !response.status().is_success() {
                return Err(response_failure(response, &cancel).await);
            }
            let mut stream = response.bytes_stream();
            let mut bytes = Vec::new();
            while let Some(chunk) = stream.next().await {
                let chunk = chunk.map_err(|_| {
                    typed_failure(
                        FailureKind::Transient,
                        false,
                        "Provider discovery interrupted",
                    )
                })?;
                // OpenRouter's full listing is about 1 MB and growing.
                if bytes.len() + chunk.len() > 4 * 1024 * 1024 {
                    return Err(typed_failure(
                        FailureKind::Protocol,
                        false,
                        "Provider discovery exceeded limit",
                    ));
                }
                bytes.extend_from_slice(&chunk);
            }
            let data: Value = serde_json::from_slice(&bytes).map_err(|_| {
                typed_failure(
                    FailureKind::Protocol,
                    false,
                    "Invalid provider discovery response",
                )
            })?;
            // Together answers with the bare list.
            let rows = data["data"].as_array().or(data.as_array()).ok_or_else(|| {
                typed_failure(
                    FailureKind::Protocol,
                    false,
                    "Provider discovery listing unavailable",
                )
            })?;
            let (models_dev, openrouter) = super::capabilities::metadata(&self.client).await;
            crate::facts::save_public(&models_dev);
            let models = discovery
                .provider_models(
                    &wire.models_dev,
                    &wire.listed(rows),
                    &models_dev,
                    &openrouter,
                )
                .await
                .map_err(|_| {
                    typed_failure(
                        FailureKind::Protocol,
                        false,
                        "Provider discovery normalization unavailable",
                    )
                })?;
            // The saved listing is everyone's; one person's own provider stays out of it.
            if provider != ProviderId::CUSTOM {
                crate::facts::save_listing(provider, &models);
            }
            Ok(json!({"models":models,"provider_acceptance_verified":false}))
        };
        tokio::select! {
            biased;
            _=cancel.cancelled()=>Err(typed_failure(FailureKind::Cancelled,false,"Provider discovery cancelled")),
            result=tokio::time::timeout(Duration::from_secs(60),read)=>result.map_err(|_|typed_failure(FailureKind::Transient,false,"Provider discovery timed out"))?
        }
    }
    /// Send to the provider file's endpoint only the selected API key, then consume bounded SSE with cancellation and trailing-usage retention.
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn send_compatible(
        &self,
        body: Value,
        wire: &Wire,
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
            .bearer_auth(api_key)
            .header("Accept", "text/event-stream")
            .json(&body);
        // Live stall limit (`models-runtime.json`), fixed for this call.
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
        let mut completion = Completion::default();
        let mut started = false;
        loop {
            let chunk = tokio::select! {
                biased;
                _ = cancel.cancelled() => return Err(typed_failure(FailureKind::Cancelled,started,"Provider request cancelled")),
                result = tokio::time::timeout(Duration::from_secs(streaming.stall_seconds), stream.next()) => result.map_err(|_|typed_failure(FailureKind::Transient,started,"Provider stream stalled"))?
            };
            // Usage is often a final empty-choice frame after finish_reason.
            // Preserve providers which close a finished stream without [DONE].
            if chunk.is_none() && completion.finished {
                return completion
                    .result()
                    .map_err(|e| typed_failure(FailureKind::Protocol, started, e.to_string()));
            }
            let chunk = chunk
                .ok_or_else(|| {
                    typed_failure(
                        FailureKind::Transient,
                        started,
                        "Provider stream ended before completion",
                    )
                })?
                .map_err(|e| transport_failure(e, started, "Provider stream interrupted"))?;
            for event in frames.push(&chunk).map_err(|_| {
                typed_failure(
                    FailureKind::Protocol,
                    started,
                    "Invalid Provider stream event",
                )
            })? {
                // Any choice means generation began, even if only reasoning arrived.
                started |= event["choices"].as_array().is_some_and(|v| !v.is_empty());
                // Before `push`, which fails at the output limit and on a provider's error.
                measure(&event, meter);
                let (content, finished) = completion
                    .push(&event)
                    .map_err(|e| typed_failure(FailureKind::Protocol, started, e.to_string()))?;
                if !content.is_empty() {
                    tokio::select! {
                        biased;
                        _ = cancel.cancelled() => return Err(typed_failure(FailureKind::Cancelled,started,"Provider request cancelled")),
                        sent = delta.send(content) => sent.map_err(|_|typed_failure(FailureKind::Protocol,started,"Stream consumer disconnected"))?
                    }
                }
                let _ = finished;
            }
            if frames.done && completion.finished {
                return completion
                    .result()
                    .map_err(|e| typed_failure(FailureKind::Protocol, started, e.to_string()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::ProviderSelection;
    /// Capture a local compatible call and verify text deltas use its API key without forwarding subscription account headers.
    #[tokio::test]
    async fn streams_text_with_the_deepseek_key_not_subscription_headers() {
        use axum::{extract::State, http::HeaderMap, routing::post, Json, Router};
        use std::sync::Arc;
        use tokio::sync::Mutex;
        let captured = Arc::new(Mutex::new(None::<(HeaderMap, Value)>));
        let app=Router::new().route("/chat",post(|State(state):State<Arc<Mutex<Option<(HeaderMap,Value)>>>>,headers:HeaderMap,Json(body):Json<Value>| async move {
            *state.lock().await=Some((headers,body));
            ([("content-type","text/event-stream")], "data: {\"choices\":[{\"delta\":{\"content\":\"Hello\"}}]}\n\ndata: {\"choices\":[{\"delta\":{\"content\":\" world\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n")
        })).with_state(captured.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let provider = Provider::for_test(format!("http://{addr}/chat"));
        let (sender, mut receiver) = mpsc::channel(8);
        let selection = ProviderSelection::parse(
            &json!({"provider":"deepseek","model":"deepseek-chat"}),
            "unused",
        )
        .unwrap();
        let result=async {
            let selection = &selection;
            let tokens =
                &json!({"api_key":"test-key","access_token":"do-not-use","account_id":"do-not-send"});
            let cancel = CancellationToken::new();
            let ready = crate::provider::CallDraft::new(
                selection,
                vec![json!({"role":"user","content":"hi"})],
                vec![],
                "session",
                "help",
            )
            .validate()?
            .bind_credentials(tokens, &cancel)?;
            provider.dispatch(ready, sender, cancel).await
        }.await.unwrap();
        assert_eq!(result["output"][0]["content"][0]["text"], "Hello world");
        assert_eq!(receiver.recv().await.unwrap(), "Hello");
        assert_eq!(receiver.recv().await.unwrap(), " world");
        let captured = captured.lock().await;
        let (headers, body) = captured.as_ref().unwrap();
        assert_eq!(headers["authorization"], "Bearer test-key");
        assert!(!headers.contains_key("chatgpt-account-id"));
        assert_eq!(body["model"], "deepseek-chat");
        server.abort();
    }
    /// Verify empty-choice usage frames after finish_reason remain attached to the completed response.
    #[tokio::test]
    async fn usage_after_finish_reason_is_retained() {
        use axum::{routing::post, Router};
        let app=Router::new().route("/chat",post(||async{
            ([("content-type","text/event-stream")],r#"data: {"choices":[{"delta":{"content":"ok"},"finish_reason":"stop"}]}

data: {"choices":[],"usage":{"prompt_tokens":42,"completion_tokens":3,"prompt_tokens_details":{"cached_tokens":10}}}

data: [DONE]

"#)
        }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let provider = Provider::for_test(format!("http://{addr}/chat"));
        let (tx, _rx) = mpsc::channel(8);
        let selection = ProviderSelection {
            provider: ProviderId::DEEPSEEK,
            model: "fixture".into(),
        };
        let result = async {
            let selection = &selection;
            let tokens = &json!({"api_key":"fixture"});
            let cancel = CancellationToken::new();
            let ready = crate::provider::CallDraft::new(selection, vec![], vec![], "s", "help")
                .validate()?
                .bind_credentials(tokens, &cancel)?;
            provider.dispatch(ready, tx, cancel).await
        }
        .await
        .unwrap();
        assert_eq!(result["usage"]["prompt_tokens"], 42);
        assert_eq!(result["usage"]["completion_tokens"], 3);
        server.abort();
    }
    /// Echo listing rows so transport tests see exactly what the discovery service would receive.
    struct Rows;
    impl crate::discovery::ModelDiscovery for Rows {
        async fn provider_models(
            &self,
            _: &str,
            rows: &[Value],
            _: &Value,
            _: &Value,
        ) -> Result<Vec<Value>> {
            Ok(rows.to_vec())
        }
        async fn subscription_models(&self, catalog: &Value) -> Result<Value> {
            Ok(catalog.clone())
        }
    }
    /// Verify discovery hands the bounded listing rows, not the key, to normalization and keeps credentials out of query strings.
    /// Deduplication, id validation and field projection are covered in `webagent-model-discovery`.
    #[tokio::test]
    async fn discovery_forwards_listing_rows_and_never_sends_keys_in_urls() {
        use axum::{routing::get, Router};
        let app=Router::new().route("/models",get(|headers:axum::http::HeaderMap,uri:axum::http::Uri|async move {
            assert_eq!(headers["authorization"],"Bearer discovery-key");assert!(uri.query().is_none());
            axum::Json(json!({"data":[{"id":"vendor/model","api_key":"must-not-project"},{"id":"vendor/model"},{"id":"bad\nmodel"},{"id":"valid"}]}))
        }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let provider = Provider::for_test(format!("http://{addr}/models"));
        let result = provider
            .discover_models(
                ProviderId::OPENROUTER,
                &json!({"api_key":"discovery-key"}),
                CancellationToken::new(),
                &Rows,
            )
            .await
            .unwrap();
        assert_eq!(result["models"].as_array().unwrap().len(), 4);
        assert_eq!(result["models"][0]["id"], "vendor/model");
        assert!(!result.to_string().contains("discovery-key"));
        assert_eq!(result["provider_acceptance_verified"], false);
        let cancel = CancellationToken::new();
        cancel.cancel();
        assert!(provider
            .discover_models(
                ProviderId::OPENROUTER,
                &json!({"api_key":"discovery-key"}),
                cancel,
                &Rows
            )
            .await
            .is_err());
        server.abort();
    }
    /// Exercise the four-MiB compatible discovery body limit through a real local response.
    #[tokio::test]
    async fn discovery_rejects_oversized_response() {
        use axum::{routing::get, Router};
        let app = Router::new().route("/models", get(|| async { "x".repeat(4 * 1024 * 1024 + 1) }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let provider = Provider::for_test(format!("http://{addr}/models"));
        let error = provider
            .discover_models(
                ProviderId::OPENROUTER,
                &json!({"api_key":"discovery-key"}),
                CancellationToken::new(),
                &Rows,
            )
            .await
            .unwrap_err();
        assert!(error.to_string().contains("exceeded limit"));
        server.abort();
    }
    /// Verify every fixed compatible route uses only its API key and excludes subscription identity and foreign reasoning.
    #[tokio::test]
    async fn fixed_providers_execute_with_isolated_api_credentials() {
        use axum::{extract::State, http::HeaderMap, routing::post, Json, Router};
        use std::sync::Arc;
        use tokio::sync::Mutex;
        let captured = Arc::new(Mutex::new(None::<(HeaderMap, Value)>));
        let app=Router::new().route("/chat",post(|State(state):State<Arc<Mutex<Option<(HeaderMap,Value)>>>>,headers:HeaderMap,Json(body):Json<Value>| async move {
            *state.lock().await=Some((headers,body));
            ([("content-type","text/event-stream")], "data: {\"choices\":[{\"delta\":{\"content\":\"ok\"},\"finish_reason\":\"stop\"}]}\n\n")
        })).with_state(captured.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let provider = Provider::for_test(format!("http://{addr}/chat"));
        // Claude-style providers use the native Messages transport (`anthropic.rs` tests); one
        // that gets its reasoning back is covered below.
        let compatible: Vec<ProviderId> = crate::providers::load_all()
            .unwrap()
            .into_iter()
            .filter(|file| file.api_style == Some(ApiStyle::Openai) && !file.reasoning_replay)
            .map(|file| file.provider)
            .collect();
        assert!(compatible.contains(&ProviderId::OPENROUTER));
        for id in compatible {
            let selection = ProviderSelection {
                provider: id,
                model: "vendor/model".into(),
            };
            let (sender, _receiver) = mpsc::channel(8);
            let result=async {
                let selection = &selection;
                let mut tokens = crate::provider::keyed(id, "isolated-key")?;
                tokens["access_token"] = json!("never-forward");
                tokens["account_id"] = json!("never-forward");
                let tokens = &tokens;
                let cancel = CancellationToken::new();
                let ready = crate::provider::CallDraft::new(
                        selection, vec![json!({"role":"assistant","content":"prior","deepseek_reasoning":"private reasoning"})], vec![], "session", "help",
                    ).validate()?.bind_credentials(tokens, &cancel)?;
                provider.dispatch(ready, sender, cancel).await
            }.await.unwrap();
            assert_eq!(result["output"][0]["content"][0]["text"], "ok");
            let capture = captured.lock().await;
            let (headers, body) = capture.as_ref().unwrap();
            assert_eq!(headers["authorization"], "Bearer isolated-key");
            assert!(!headers.contains_key("chatgpt-account-id"));
            assert_eq!(body["model"], "vendor/model");
            assert!(body["messages"][1].get("reasoning_content").is_none());
            assert!(!body.to_string().contains("never-forward"));
        }
        server.abort();
    }
    /// Verify redirect-disabled compatible requests cannot forward credentials to a returned location or expose it in errors.
    #[tokio::test]
    async fn fixed_provider_redirect_cannot_forward_key() {
        use axum::{routing::post, Router};
        let app = Router::new().route(
            "/chat",
            post(|| async {
                (
                    axum::http::StatusCode::TEMPORARY_REDIRECT,
                    [("location", "http://127.0.0.1:1/private")],
                )
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let provider = Provider::for_test(format!("http://{addr}/chat"));
        let (sender, _receiver) = mpsc::channel(8);
        let error = async {
            let selection = &ProviderSelection {
                provider: ProviderId::OPENROUTER,
                model: "vendor/model".into(),
            };
            let tokens = &json!({"api_key":"never-leak-key"});
            let cancel = CancellationToken::new();
            let ready =
                crate::provider::CallDraft::new(selection, vec![], vec![], "session", "help")
                    .validate()?
                    .bind_credentials(tokens, &cancel)?;
            provider.dispatch(ready, sender, cancel).await
        }
        .await
        .unwrap_err();
        assert!(!error.to_string().contains("never-leak-key"));
        assert!(!error.to_string().contains("private"));
        server.abort();
    }
    /// Round-trip text plus tool calls without inserting a second assistant message before the tool result.
    #[test]
    fn text_and_tool_calls_share_one_assistant_message() {
        let mut c = Completion::default();
        c.push(&json!({"choices":[{"delta":{"content":"checking","reasoning_content":"thinking","tool_calls":[{"index":0,"id":"call1","function":{"name":"test","arguments":"{}"}}]},"finish_reason":"tool_calls"}]})).unwrap();
        let result = c.result().unwrap();
        let mut input = result["output"].as_array().unwrap().clone();
        input.push(json!({"type":"function_call_output","call_id":"call1","output":"done"}));
        let body = request_body("deepseek-reasoner", input, vec![], "help").unwrap();
        assert_eq!(body["messages"].as_array().unwrap().len(), 3);
        assert_eq!(body["messages"][1]["content"], "checking");
        assert_eq!(body["messages"][1]["tool_calls"][0]["id"], "call1");
        assert_eq!(body["messages"][2]["role"], "tool");
    }
    /// Verify linked compatible translation preserves call IDs, DeepSeek reasoning and native tool schema/result fields.
    #[test]
    fn translates_tools_and_results() {
        let body=request_body("deepseek-chat",vec![json!({"role":"user","content":"hi"}),
            json!({"type":"function_call","call_id":"call1","name":"test","arguments":"{}","deepseek_reasoning":"thinking"}),
            json!({"type":"function_call_output","call_id":"call1","output":"ok"})],
            vec![json!({"type":"function","name":"test","description":"test","parameters":{"type":"object"}})],"help").unwrap();
        assert_eq!(body["messages"][2]["tool_calls"][0]["id"], "call1");
        assert_eq!(body["messages"][2]["reasoning_content"], "thinking");
        assert_eq!(body["messages"][3]["role"], "tool");
        assert_eq!(body["tools"][0]["function"]["name"], "test");
    }
    /// Verify streamed function-argument fragments and reasoning become one validated final call.
    #[test]
    fn assembles_fragmented_tool_calls() {
        let mut c = Completion::default();
        c.push(&json!({"choices":[{"delta":{"reasoning_content":"think","tool_calls":[{"index":0,"id":"call1","function":{"name":"test","arguments":"{"}}]}}]})).unwrap();
        let (_,done)=c.push(&json!({"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"}"}}]},"finish_reason":"tool_calls"}]})).unwrap();
        assert!(done);
        let output = c.result().unwrap();
        assert_eq!(output["output"][0]["arguments"], "{}");
        assert_eq!(output["output"][0]["deepseek_reasoning"], "think");
    }
}
