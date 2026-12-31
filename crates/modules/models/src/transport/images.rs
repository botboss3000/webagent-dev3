//! Fixed image-output transports. Provider-selected remote URLs are never fetched.
use super::wire::bound_key;
use super::{call, response_failure, CallMeter, Provider, ProviderId, ProviderSelection};
use anyhow::{anyhow, bail, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use futures_util::StreamExt;
use serde_json::{json, Value};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
pub struct GeneratedImage {
    pub media_type: String,
    pub data: String,
}
pub fn image_transport(provider: ProviderId) -> bool {
    matches!(
        provider,
        ProviderId::OpenaiSubscription
            | ProviderId::OPENAI_API
            | ProviderId::OPENROUTER
            | ProviderId::GEMINI
    )
}
fn image(data: &str, declared: Option<&str>) -> Result<GeneratedImage> {
    if data.len() > 24 * 1024 * 1024 {
        bail!("Generated image exceeded response limit");
    }
    let bytes = STANDARD
        .decode(data)
        .map_err(|_| anyhow!("Invalid generated image encoding"))?;
    let media = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        "image/png"
    } else if bytes.starts_with(&[255, 216, 255]) {
        "image/jpeg"
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        "image/gif"
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        "image/webp"
    } else {
        bail!("Provider returned unsupported image bytes");
    };
    if declared.is_some_and(|v| v != media) {
        bail!("Generated image type does not match its bytes");
    }
    Ok(GeneratedImage {
        media_type: media.into(),
        data: STANDARD.encode(bytes),
    })
}
pub fn image_output(provider: ProviderId, value: &Value) -> Result<GeneratedImage> {
    match provider {
        ProviderId::OPENAI_API | ProviderId::OPENROUTER => image(
            value["data"][0]["b64_json"]
                .as_str()
                .ok_or_else(|| anyhow!("Image output missing"))?,
            value["data"][0]["media_type"].as_str(),
        ),
        ProviderId::GEMINI => {
            let part = value["candidates"][0]["content"]["parts"]
                .as_array()
                .and_then(|parts| parts.iter().find(|v| v["inlineData"].is_object()))
                .ok_or_else(|| anyhow!("Image output missing"))?;
            image(
                part["inlineData"]["data"]
                    .as_str()
                    .ok_or_else(|| anyhow!("Image output missing"))?,
                part["inlineData"]["mimeType"].as_str(),
            )
        }
        ProviderId::OpenaiSubscription => {
            let item = value["output"]
                .as_array()
                .and_then(|items| items.iter().find(|v| v["type"] == "image_generation_call"))
                .ok_or_else(|| anyhow!("Subscription returned no generated image"))?;
            image(
                item["result"]
                    .as_str()
                    .ok_or_else(|| anyhow!("Image output missing"))?,
                None,
            )
        }
        _ => bail!("Assigned Image transport does not support image generation"),
    }
}
/// How closely a compact picture follows the original (WebP, 0-100).
const COMPACT_QUALITY: u32 = 82;

/// Whether `model` takes `output_format: "webp"`: OpenAI's GPT image models, directly or through OpenRouter.
fn makes_webp(model: &str) -> bool {
    model
        .strip_prefix("openai/")
        .unwrap_or(model)
        .starts_with("gpt-image")
}

/// The body for the providers that take a plain images request. `compact` asks for WebP, which keeps transparency at
/// a fraction of a PNG's size, where the model has it; other models keep their usual format.
fn images_body(provider: ProviderId, model: &str, prompt: &str, compact: bool) -> Value {
    let mut body = json!({"model":model,"prompt":prompt,"n":1});
    if provider == ProviderId::OPENROUTER {
        body["output_format"] = json!("png");
    } else if !model.starts_with("gpt-image") {
        body["response_format"] = json!("b64_json");
    }
    if compact && makes_webp(model) {
        body["output_format"] = json!("webp");
        body["output_compression"] = json!(COMPACT_QUALITY);
    }
    body
}

/// The subscription's image tool; `compact` as in [`images_body`].
fn image_tool(compact: bool) -> Value {
    if compact {
        json!({"type":"image_generation","output_format":"webp"})
    } else {
        json!({"type":"image_generation"})
    }
}

/// A picture request ready to send: over the subscription's stream, or as one plain request.
enum ImageRequest<'a> {
    Subscription(
        call::SubscriptionRequest<'a>,
        call::SubscriptionCredentials<'a>,
    ),
    Direct(reqwest::RequestBuilder),
}

impl Provider {
    /// One picture for `prompt`; `compact` asks for a small file (WebP) where the model can make one.
    #[allow(clippy::too_many_arguments)]
    pub async fn generate_image(
        &self,
        selection: &ProviderSelection,
        tokens: &Value,
        prompt: &str,
        compact: bool,
        sid: &str,
        cancel: CancellationToken,
    ) -> Result<GeneratedImage> {
        if prompt.trim().is_empty() || prompt.len() > 16384 || !image_transport(selection.provider)
        {
            bail!("Invalid image request or unsupported assigned Image transport");
        }
        let meter = CallMeter::of(tokens)?;
        let request = if selection.provider == ProviderId::OpenaiSubscription {
            ImageRequest::Subscription(
                call::SubscriptionRequest {
                    max_output_tokens: call::output_cap(selection),
                    reasoning_effort: None,
                    model: &selection.model,
                    input: vec![
                        json!({"role":"user","content":[{"type":"input_text","text":prompt}]}),
                    ],
                    tools: vec![image_tool(compact)],
                    session: sid,
                    cache_key: sid,
                    instructions: "Generate the image requested by the user.",
                },
                call::SubscriptionCredentials {
                    access_token: tokens["access_token"]
                        .as_str()
                        .filter(|v| !v.is_empty())
                        .ok_or_else(|| anyhow!("Image connection unavailable"))?,
                    account_id: tokens["account_id"].as_str(),
                    residency: tokens["residency"].as_str(),
                },
            )
        } else {
            ImageRequest::Direct(self.image_request(selection, tokens, prompt, compact)?)
        };
        // Nothing was sent, so there is nothing to record.
        if cancel.is_cancelled() {
            bail!("Image request cancelled");
        }
        let sending = meter.sent(self.recorder.as_ref(), || prompt.len() as u64)?;
        let picture = async {
            let value = self.send_image(request, &cancel, &meter).await?;
            image_output(selection.provider, &value)
        }
        .await;
        sending.ended(&picture);
        picture
    }

    /// The request for a provider with a plain images route.
    fn image_request(
        &self,
        selection: &ProviderSelection,
        tokens: &Value,
        prompt: &str,
        compact: bool,
    ) -> Result<reqwest::RequestBuilder> {
        let (endpoint, body) = match selection.provider {
            ProviderId::OPENAI_API => (
                "https://api.openai.com/v1/images/generations".to_owned(),
                images_body(selection.provider, &selection.model, prompt, compact),
            ),
            ProviderId::OPENROUTER => (
                "https://openrouter.ai/api/v1/images".to_owned(),
                images_body(selection.provider, &selection.model, prompt, compact),
            ),
            ProviderId::GEMINI => {
                let mut url = reqwest::Url::parse(
                    "https://generativelanguage.googleapis.com/v1beta/models/",
                )?;
                url.path_segments_mut()
                    .map_err(|_| anyhow!("Invalid image route"))?
                    .pop_if_empty()
                    .push(&format!("{}:generateContent", selection.model));
                (
                    url.to_string(),
                    json!({"contents":[{"parts":[{"text":prompt}]}],"generationConfig":{"responseModalities":["TEXT","IMAGE"]}}),
                )
            }
            _ => bail!("Unsupported image transport"),
        };
        // These routes are fixed, so a provider file that names another address gets no picture.
        let host = reqwest::Url::parse(&endpoint)?
            .origin()
            .ascii_serialization();
        let api_key = bound_key(tokens, selection.provider, &host)?;
        #[cfg(not(any(test, feature = "test-support")))]
        let endpoint = endpoint.as_str();
        #[cfg(any(test, feature = "test-support"))]
        let endpoint = self.responses_endpoint.as_deref().unwrap_or(&endpoint);
        let request = self.client.post(endpoint).json(&body);
        Ok(if selection.provider == ProviderId::GEMINI {
            request.header("x-goog-api-key", api_key)
        } else {
            request.bearer_auth(api_key)
        })
    }

    /// Send `request` and return the provider's whole answer, its usage told to `meter`.
    async fn send_image(
        &self,
        request: ImageRequest<'_>,
        cancel: &CancellationToken,
        meter: &CallMeter,
    ) -> Result<Value> {
        let request = match request {
            ImageRequest::Direct(request) => request,
            ImageRequest::Subscription(request, credentials) => {
                let (tx, mut rx) = mpsc::channel(16);
                let drain = tokio::spawn(async move { while rx.recv().await.is_some() {} });
                let start = Duration::from_secs(
                    crate::backup_policy::BackupPolicy::live().response_start_seconds,
                );
                let result = self
                    .send_subscription(request, credentials, start, tx, cancel.clone(), meter)
                    .await;
                drain.abort();
                return result;
            }
        };
        let response = tokio::select! {biased;_=cancel.cancelled()=>bail!("Image request cancelled"),
        response=tokio::time::timeout(Duration::from_secs(180),request.send())=>response.map_err(|_|anyhow!("Image request timed out"))?.map_err(|_|anyhow!("Image connection failed"))?};
        if !response.status().is_success() {
            return Err(response_failure(response, cancel).await);
        }
        let mut stream = response.bytes_stream();
        let mut bytes = Vec::new();
        loop {
            let chunk = tokio::select! {biased;_=cancel.cancelled()=>bail!("Image request cancelled"),
            chunk=tokio::time::timeout(Duration::from_secs(30),stream.next())=>chunk.map_err(|_|anyhow!("Image response timed out"))?};
            let Some(chunk) = chunk else { break };
            let chunk = chunk.map_err(|_| anyhow!("Image response interrupted"))?;
            if bytes.len() + chunk.len() > 32 * 1024 * 1024 {
                bail!("Image response exceeded limit");
            }
            bytes.extend_from_slice(&chunk);
        }
        let value: Value =
            serde_json::from_slice(&bytes).map_err(|_| anyhow!("Invalid image response"))?;
        meter.usage(&value);
        Ok(value)
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_compact_request_to_a_model_that_makes_webp_asks_for_it() {
        let ask = |provider, model, compact| images_body(provider, model, "a cat", compact);
        let (api, router) = (ProviderId::OPENAI_API, ProviderId::OPENROUTER);
        for (provider, model) in [(api, "gpt-image-2"), (router, "openai/gpt-image-2")] {
            let body = ask(provider, model, true);
            assert_eq!(body["output_format"], "webp", "{body}");
            assert_eq!(body["output_compression"], 82, "{body}");
        }
        // Ordinary chats, and models without WebP, send what they always sent.
        assert_eq!(
            ask(api, "gpt-image-2", false),
            json!({"model":"gpt-image-2","prompt":"a cat","n":1})
        );
        for compact in [false, true] {
            assert_eq!(
                ask(api, "dall-e-3", compact),
                json!({"model":"dall-e-3","prompt":"a cat","n":1,"response_format":"b64_json"})
            );
            assert_eq!(
                ask(router, "other/painter", compact),
                json!({"model":"other/painter","prompt":"a cat","n":1,"output_format":"png"})
            );
        }
        assert_eq!(image_tool(false), json!({"type":"image_generation"}));
        assert_eq!(image_tool(true)["output_format"], "webp");
    }

    #[test]
    fn output_is_inline_typed_and_bounded() {
        let png = STANDARD.encode(b"\x89PNG\r\n\x1a\nfixture");
        let value = json!({"data":[{"b64_json":png}]});
        assert_eq!(
            image_output(ProviderId::OPENAI_API, &value)
                .unwrap()
                .media_type,
            "image/png"
        );
        let remote = json!({"choices":[{"message":{"images":[{"image_url":{"url":"https://example.invalid/image.png"}}]}}]});
        assert!(image_output(ProviderId::OPENROUTER, &remote).is_err());
        assert!(image("aGVsbG8=", None).is_err());
        assert!(image(&png, Some("image/jpeg")).is_err());
        assert!(!image_transport(ProviderId::DEEPSEEK));
    }
}
