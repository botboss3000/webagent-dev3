//! Ephemeral call preparation, not proof of live authorization.
//! No state is persisted or cloneable; callers revalidate authority at dispatch.
use super::meter::text_bytes;
use super::wire::{bound_key, Wire};
use super::{
    projection_id, required, typed_failure, CallMeter, Provider, ProviderId, ProviderSelection,
};
use crate::providers::ApiStyle;
use crate::transport::Projection;
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

pub struct CallDraft<'a> {
    selection: &'a ProviderSelection,
    reasoning_effort: Option<&'a str>,
    output_cap: Option<usize>,
    input: Vec<Value>,
    tools: Vec<Value>,
    session: &'a str,
    instructions: &'a str,
    bridge_fork: bool,
    bridge_closing: bool,
    cache_key: Option<&'a str>,
    history: Value,
    /// A configured provider's format, read once so that one call never mixes two versions of
    /// its settings file. Without a usable file the call is prepared all the same and fails when
    /// it is bound, where a failure moves the run to its backup models.
    wire: Option<Result<Wire>>,
}

pub struct ValidatedCall<'a> {
    request: PreparedRequest<'a>,
}

pub struct ReadyCall<'a> {
    transport: ReadyTransport<'a>,
    response_start_seconds: Option<u64>,
    meter: CallMeter,
}

impl ReadyCall<'_> {
    /// How long the provider may take to start answering, from the run's pinned backup policy;
    /// without it the live app policy applies.
    pub fn with_response_start(mut self, seconds: u64) -> Self {
        self.response_start_seconds = Some(seconds);
        self
    }

    /// A second holder of this call's record, for a caller that may stop the call: the record is
    /// kept back until the receipt is dropped too.
    pub fn receipt(&self) -> CallMeter {
        self.meter.clone()
    }
}

pub(super) struct SubscriptionRequest<'a> {
    pub(super) max_output_tokens: Option<usize>,
    pub(super) reasoning_effort: Option<&'a str>,
    pub(super) model: &'a str,
    pub(super) input: Vec<Value>,
    pub(super) tools: Vec<Value>,
    pub(super) session: &'a str,
    pub(super) cache_key: &'a str,
    pub(super) instructions: &'a str,
}

pub(super) struct SubscriptionCredentials<'a> {
    pub(super) access_token: &'a str,
    pub(super) account_id: Option<&'a str>,
    pub(super) residency: Option<&'a str>,
}

enum PreparedRequest<'a> {
    Subscription(SubscriptionRequest<'a>),
    /// A configured provider without a usable settings file, and the failure that says so.
    Unusable(anyhow::Error),
    /// A configured provider's request, in the format of its file.
    Configured {
        body: Value,
        provider: ProviderId,
        wire: Wire,
    },
    /// A call to a provider one person describes themselves: its format comes with the
    /// credentials, so the request is built when they are bound.
    Custom {
        selection: &'a ProviderSelection,
        messages: Vec<Value>,
        tools: Vec<Value>,
        cap: Option<usize>,
    },
    Bridge {
        body: Value,
        session: &'a str,
        provider: ProviderId,
        fork: bool,
    },
}

enum ReadyTransport<'a> {
    Subscription(SubscriptionRequest<'a>, SubscriptionCredentials<'a>),
    Configured {
        body: Value,
        wire: Wire,
        api_key: &'a str,
    },
    Bridge {
        body: Value,
        session: &'a str,
        provider: ProviderId,
        fork: bool,
        link: &'a str,
        clients: Vec<String>,
        owner_chat: bool,
        route: Option<String>,
        agent_id: String,
    },
}

// Host projection preparation precedes credential binding and network dispatch.
impl<'a> CallDraft<'a> {
    /// Own the ephemeral input/schema vectors while borrowing the host-selected route and instructions.
    pub fn new(
        selection: &'a ProviderSelection,
        input: Vec<Value>,
        tools: Vec<Value>,
        session: &'a str,
        instructions: &'a str,
    ) -> Self {
        Self {
            selection,
            reasoning_effort: None,
            output_cap: None,
            input,
            tools,
            session,
            instructions,
            bridge_fork: false,
            bridge_closing: false,
            cache_key: None,
            history: Value::Null,
            wire: None,
        }
    }

    /// The chat's history identity: a subscription's prompt cache key (a fork shares its
    /// original's; default the session), and for a bridge `{"revision", "fork_of", "fold"}` so
    /// its client starts a fresh harness session after an Undo, can fork the original's, and
    /// keeps its checkpoint sessions for folds (`fold`: the latest compaction segment).
    pub fn with_history(mut self, cache_key: Option<&'a str>, history: Value) -> Self {
        self.cache_key = cache_key;
        self.history = history;
        self
    }

    /// For a call of its own beside the chat (summary, title, media, status, judge): on a bridge each one starts
    /// a fresh harness session. Without it a prompt repeated in the same session (a retry) would
    /// count as nothing new and reach the model empty.
    pub fn with_fresh_history(self) -> Self {
        let revision = uuid::Uuid::new_v4().to_string();
        self.with_history(None, serde_json::json!({"revision": revision, "fold": 0}))
    }

    /// Override the output allowance the provider is asked for. The engine caps it by the
    /// model's published maximum and by the room left after the prompt, so prompt + output
    /// always fits the provider's context window.
    pub fn with_output_cap(mut self, cap: Option<usize>) -> Self {
        self.output_cap = cap;
        self
    }

    pub fn with_reasoning_effort(mut self, effort: Option<&'a str>) -> Self {
        self.reasoning_effort = effort;
        self
    }

    /// Ask a bridge to answer from a fork of the chat's harness session (ignored elsewhere).
    pub fn with_bridge_fork(mut self, fork: bool) -> Self {
        self.bridge_fork = fork;
        self
    }

    /// Mark a run's closing call, whose last message is the private closer kept out of
    /// history, so a bridge does not record that message as part of the conversation.
    pub fn with_bridge_closing(mut self, closing: bool) -> Self {
        self.bridge_closing = closing;
        self
    }

    /// Resolve provider projection before the caller reacquires its dispatch gate.
    /// No credentials reach the component; live authority must still be rechecked.
    pub async fn prepare<P: Projection>(
        mut self,
        projection: &P,
        cancel: &CancellationToken,
    ) -> Result<ValidatedCall<'a>> {
        let request = self.projection_request()?;
        if cancel.is_cancelled() {
            return Err(typed_failure(
                crate::model_selection::FailureKind::Cancelled,
                false,
                "Provider request cancelled",
            ));
        }
        let projection = projection.project(&request, cancel).await.map_err(|_| {
            typed_failure(
                if cancel.is_cancelled() {
                    crate::model_selection::FailureKind::Cancelled
                } else {
                    crate::model_selection::FailureKind::Protocol
                },
                false,
                "Provider projection unavailable or rejected",
            )
        })?;
        self.validate_prepared(request, projection)
    }

    /// Linked fixtures use the same planner and contract; live builds require the registered service.
    pub fn validate_with(
        mut self,
        project: impl FnOnce(
            &webagent_provider_contracts::RequestV1,
        ) -> Result<webagent_provider_contracts::ResultV1>,
    ) -> Result<ValidatedCall<'a>> {
        let request = self.projection_request()?;
        let projection = project(&request).map_err(|_| {
            typed_failure(
                crate::model_selection::FailureKind::MalformedRequest,
                false,
                "Invalid Provider request",
            )
        })?;
        self.validate_prepared(request, projection)
    }
    #[cfg(test)]
    pub fn validate(self) -> Result<ValidatedCall<'a>> {
        self.validate_with(webagent_provider_projection::project)
    }

    /// Normalize host-only metadata and budget inputs before sending private context over the pipe.
    fn projection_request(&mut self) -> Result<webagent_provider_contracts::RequestV1> {
        super::validate_reasoning_effort(
            self.selection.provider,
            &self.selection.model,
            self.reasoning_effort,
        )?;
        let wire = self
            .selection
            .provider
            .is_configured()
            .then(|| Wire::of(self.selection.provider));
        let reasoning_replay = wire
            .as_ref()
            .and_then(|wire| wire.as_ref().ok())
            .is_some_and(|wire| wire.reasoning_replay);
        for item in &mut self.input {
            if let Some(object) = item.as_object_mut() {
                if !reasoning_replay {
                    object.remove("deepseek_reasoning");
                    object.remove("reasoning_content");
                }
                if object.contains_key("role") {
                    for key in [
                        "author_id",
                        "author_name",
                        "run_id",
                        "context_content",
                        "participation_generation",
                        "context_eligible",
                        "queued",
                    ] {
                        object.remove(key);
                    }
                }
            }
        }
        let request = webagent_provider_contracts::RequestV1::Project {
            version: webagent_provider_contracts::CONTRACT_VERSION,
            provider: match &wire {
                Some(_) => super::configured_projection(reasoning_replay),
                None => projection_id(self.selection.provider),
            },
            model: self.selection.model.clone(),
            instructions: self.instructions.to_owned(),
            input: std::mem::take(&mut self.input),
            tools: std::mem::take(&mut self.tools),
        };
        webagent_provider_contracts::validate_request(&request).map_err(|_| {
            typed_failure(
                crate::model_selection::FailureKind::MalformedRequest,
                false,
                "Invalid Provider request",
            )
        })?;
        // Shape errors precede the legacy unsupported-transport error; no service
        // or credential work is attempted for a Decision-only model.
        if self.selection.provider != ProviderId::OpenaiSubscription
            && !self.selection.provider.is_bridge()
            && wire.is_none()
        {
            return Err(anyhow!("Provider does not use API keys"));
        }
        self.wire = wire;
        Ok(request)
    }

    /// Accept references only, reconstruct original content, then add host-owned wire parameters.
    fn validate_prepared(
        self,
        request: webagent_provider_contracts::RequestV1,
        projection: webagent_provider_contracts::ResultV1,
    ) -> Result<ValidatedCall<'a>> {
        match &request {
            webagent_provider_contracts::RequestV1::Project {
                provider,
                model,
                instructions,
                ..
            } if *provider
                == match &self.wire {
                    Some(wire) => super::configured_projection(
                        wire.as_ref().is_ok_and(|wire| wire.reasoning_replay),
                    ),
                    None => projection_id(self.selection.provider),
                }
                && model == &self.selection.model
                && instructions == self.instructions => {}
            _ => {
                return Err(typed_failure(
                    crate::model_selection::FailureKind::Protocol,
                    false,
                    "Provider projection request identity changed",
                ))
            }
        }
        let materialized = webagent_provider_contracts::materialize_owned(request, &projection)
            .map_err(|_| {
                typed_failure(
                    crate::model_selection::FailureKind::Protocol,
                    false,
                    "Invalid Provider projection",
                )
            })?;
        let request = match materialized {
            webagent_provider_contracts::MaterializedV1::Responses {
                instructions,
                input,
                tools,
            } => {
                if self.selection.provider != ProviderId::OpenaiSubscription
                    || instructions != self.instructions
                {
                    return Err(typed_failure(
                        crate::model_selection::FailureKind::Protocol,
                        false,
                        "Invalid Provider projection",
                    ));
                }
                PreparedRequest::Subscription(SubscriptionRequest {
                    reasoning_effort: self.reasoning_effort,
                    max_output_tokens: self.output_cap.or_else(|| output_cap(self.selection)),
                    model: &self.selection.model,
                    input,
                    tools,
                    session: self.session,
                    cache_key: self.cache_key.unwrap_or(self.session),
                    instructions: self.instructions,
                })
            }
            webagent_provider_contracts::MaterializedV1::ChatCompletions { messages, tools }
                if self.selection.provider.is_bridge() =>
            {
                let mut body = compatible_body(
                    self.selection,
                    messages,
                    tools,
                    self.output_cap.or_else(|| output_cap(self.selection)),
                    "max_tokens",
                );
                if let Some(effort) = self.reasoning_effort {
                    body["reasoning_effort"] = json!(effort);
                }
                if self.bridge_closing {
                    body["webagent_closing"] = json!(true);
                }
                if !self.history.is_null() {
                    body["webagent_history"] = self.history;
                }
                PreparedRequest::Bridge {
                    body,
                    session: self.session,
                    provider: self.selection.provider,
                    fork: self.bridge_fork,
                }
            }
            webagent_provider_contracts::MaterializedV1::ChatCompletions { messages, tools }
                if self.selection.provider == ProviderId::CUSTOM =>
            {
                PreparedRequest::Custom {
                    selection: self.selection,
                    messages,
                    tools,
                    cap: self.output_cap,
                }
            }
            webagent_provider_contracts::MaterializedV1::ChatCompletions { messages, tools } => {
                let wire = match self
                    .wire
                    .ok_or_else(|| anyhow!("Provider does not use API keys"))?
                {
                    Ok(wire) => wire,
                    Err(error) => {
                        return Ok(ValidatedCall {
                            request: PreparedRequest::Unusable(error),
                        })
                    }
                };
                let cap = self.output_cap.or_else(|| output_cap(self.selection));
                let body = configured_body(
                    &wire,
                    self.selection,
                    messages,
                    tools,
                    cap,
                    self.reasoning_effort,
                )?;
                PreparedRequest::Configured {
                    body,
                    provider: self.selection.provider,
                    wire,
                }
            }
        };
        Ok(ValidatedCall { request })
    }
}

/// The output cap for every transport: the model's published maximum in the live provider
/// catalog. Without one no cap is sent and the provider applies its own.
pub(super) fn output_cap(selection: &ProviderSelection) -> Option<usize> {
    crate::providers::max_output(selection.provider, &selection.model)
}

/// A configured provider's request, in the format `wire` gives.
fn configured_body(
    wire: &Wire,
    selection: &ProviderSelection,
    messages: Vec<Value>,
    tools: Vec<Value>,
    cap: Option<usize>,
    effort: Option<&str>,
) -> Result<Value> {
    match wire.style {
        ApiStyle::Anthropic => super::anthropic::messages_body(
            &selection.model,
            messages,
            tools,
            cap,
            effort,
            wire.adaptive_thinking,
        )
        .map_err(|_| {
            typed_failure(
                crate::model_selection::FailureKind::MalformedRequest,
                false,
                "Invalid Provider request",
            )
        }),
        ApiStyle::Openai => {
            let mut body = compatible_body(selection, messages, tools, cap, wire.limit_field);
            if let Some(effort) = effort {
                wire.set_effort(&mut body, effort);
            }
            Ok(body)
        }
    }
}

/// Host-owned network framing; the projection component never chooses limits,
/// tool choice, endpoints, streaming options, cache keys or credentials.
/// `limit_field` names the output cap: OpenAI's chat API renamed it.
pub(super) fn compatible_body(
    selection: &ProviderSelection,
    messages: Vec<Value>,
    tools: Vec<Value>,
    cap: Option<usize>,
    limit_field: &str,
) -> Value {
    let mut body = json!({"model":selection.model,"messages":messages,"stream":true,
        "stream_options":{"include_usage":true}});
    if !tools.is_empty() {
        body["tools"] = json!(tools);
        body["tool_choice"] = json!("auto");
    }
    if let Some(cap) = cap {
        body[limit_field] = json!(cap);
    }
    body
}

impl<'a> ValidatedCall<'a> {
    /// Bind only the selected transport's credentials after the caller rechecks live authority.
    /// This synchronous step preserves cancellation/credential error precedence; it starts no network request.
    pub fn bind_credentials(
        self,
        tokens: &'a Value,
        cancel: &CancellationToken,
    ) -> Result<ReadyCall<'a>> {
        let transport = match self.request {
            PreparedRequest::Subscription(request) => {
                // Preserve subscription cancellation-before-credentials precedence.
                if cancel.is_cancelled() {
                    return Err(typed_failure(
                        crate::model_selection::FailureKind::Cancelled,
                        false,
                        "Provider request cancelled",
                    ));
                }
                let credentials = SubscriptionCredentials {
                    access_token: required(tokens, "access_token")?,
                    account_id: tokens["account_id"].as_str().filter(|s| !s.is_empty()),
                    residency: tokens["residency"].as_str().filter(|s| !s.is_empty()),
                };
                ReadyTransport::Subscription(request, credentials)
            }
            PreparedRequest::Unusable(error) => return Err(error),
            PreparedRequest::Configured {
                body,
                provider,
                wire,
            } => ReadyTransport::Configured {
                body,
                api_key: bound_key(tokens, provider, &wire.host)?,
                wire,
            },
            PreparedRequest::Custom {
                selection,
                messages,
                tools,
                cap,
            } => {
                let wire = Wire::with(selection.provider, tokens)?;
                ReadyTransport::Configured {
                    api_key: bound_key(tokens, selection.provider, &wire.host)?,
                    body: configured_body(&wire, selection, messages, tools, cap, None)?,
                    wire,
                }
            }
            PreparedRequest::Bridge {
                body,
                session,
                provider,
                fork,
            } => ReadyTransport::Bridge {
                body,
                session,
                provider,
                fork,
                link: required(tokens, "api_key")?,
                clients: tokens["bridge_clients"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|id| id.as_str().map(str::to_owned))
                    .collect(),
                // Set by `tokens_for` only when the requester owns the link; fails closed.
                owner_chat: tokens["bridge_owner_chat"] == true,
                route: tokens["bridge_route"].as_str().map(str::to_owned),
                agent_id: tokens["bridge_agent"].as_str().unwrap_or("").to_owned(),
            },
        };
        Ok(ReadyCall {
            transport,
            response_start_seconds: None,
            meter: CallMeter::of(tokens)?,
        })
    }
}

impl ReadyTransport<'_> {
    /// Whether only the host's bridge queue can send this call.
    fn needs_queue(&self) -> bool {
        matches!(self, Self::Bridge { provider, .. } if *provider != ProviderId::Loadtest)
    }

    /// The size of the request's text, for a call whose provider reports no usage.
    fn text_bytes(&self) -> u64 {
        match self {
            Self::Subscription(request, _) => {
                request.instructions.len() as u64
                    + request.input.iter().map(text_bytes).sum::<u64>()
                    + request.tools.iter().map(text_bytes).sum::<u64>()
            }
            Self::Configured { body, .. } | Self::Bridge { body, .. } => text_bytes(body),
        }
    }
}

fn cancelled() -> anyhow::Error {
    typed_failure(
        crate::model_selection::FailureKind::Cancelled,
        false,
        "Provider request cancelled",
    )
}

fn no_queue() -> anyhow::Error {
    typed_failure(
        crate::model_selection::FailureKind::ModelUnavailable,
        false,
        "Bridge is unavailable here",
    )
}

impl Provider {
    /// Consumes one locally prepared call. Live authority remains with the caller.
    pub async fn dispatch(
        &self,
        call: ReadyCall<'_>,
        delta: mpsc::Sender<String>,
        cancel: CancellationToken,
    ) -> Result<Value> {
        let start =
            Duration::from_secs(call.response_start_seconds.unwrap_or_else(|| {
                crate::backup_policy::BackupPolicy::live().response_start_seconds
            }));
        let (transport, meter) = (call.transport, call.meter);
        // Neither of these sends anything, so neither leaves a record.
        if cancel.is_cancelled() {
            return Err(cancelled());
        }
        if self.bridge.is_none() && transport.needs_queue() {
            return Err(no_queue());
        }
        let sending = meter.sent(self.recorder.as_ref(), || transport.text_bytes())?;
        let result = self.send(transport, start, delta, cancel, &meter).await;
        sending.ended(&result);
        result
    }

    /// The request of [`Self::dispatch`], measured by `meter`.
    async fn send(
        &self,
        transport: ReadyTransport<'_>,
        start: Duration,
        delta: mpsc::Sender<String>,
        cancel: CancellationToken,
        meter: &CallMeter,
    ) -> Result<Value> {
        match transport {
            ReadyTransport::Subscription(request, credentials) => {
                self.send_subscription(request, credentials, start, delta, cancel, meter)
                    .await
            }
            ReadyTransport::Configured {
                body,
                wire,
                api_key,
            } => {
                let wire = &wire;
                match wire.style {
                    ApiStyle::Openai => {
                        self.send_compatible(body, wire, api_key, start, delta, cancel, meter)
                            .await
                    }
                    ApiStyle::Anthropic => {
                        self.send_messages(body, wire, api_key, start, delta, cancel, meter)
                            .await
                    }
                }
            }
            ReadyTransport::Bridge {
                body,
                session,
                provider,
                fork,
                link,
                clients,
                owner_chat,
                route,
                agent_id,
            } => {
                if provider == ProviderId::Loadtest {
                    let (message, wait) = super::loadtest::reply(&body);
                    tokio::select! {
                        () = cancel.cancelled() => return Err(cancelled()),
                        () = tokio::time::sleep(wait) => {}
                    }
                    let size = serde_json::to_vec(&body).map_or(0, |bytes| bytes.len());
                    let reply = json!({"message":message,
                        "usage":{"input_tokens":size / 4,"output_tokens":5}});
                    return super::deepseek::bridge_result(&reply, meter);
                }
                let queue = self.bridge.as_ref().ok_or_else(no_queue)?;
                let reply = queue
                    .exchange(super::BridgeCall {
                        link: link.to_owned(),
                        clients,
                        session: session.to_owned(),
                        provider,
                        body,
                        fork,
                        owner_chat,
                        route,
                        agent_id,
                        cancel,
                        late: Some(delta),
                    })
                    .await?;
                super::deepseek::bridge_result(&reply, meter)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model_selection::FailureKind;
    use crate::transport::ProviderFailure;

    /// Extract the classified failure expected by preparation and dispatch-boundary fixtures.
    fn kind(error: &anyhow::Error) -> FailureKind {
        error.downcast_ref::<ProviderFailure>().unwrap().kind
    }

    /// A malformed component result is rejected before credentials or network preparation.
    #[test]
    fn projection_cannot_forge_transport_or_history_references() {
        let selection = ProviderSelection {
            provider: ProviderId::OpenaiSubscription,
            model: "fixture".into(),
        };
        let mut draft = CallDraft::new(
            &selection,
            vec![json!({"role":"user","content":"original"})],
            vec![],
            "s",
            "core",
        );
        let request = draft.projection_request().unwrap();
        let projection = webagent_provider_contracts::ResultV1::Projected {
            version: 1,
            projection: webagent_provider_contracts::ProjectionV1 {
                provider: webagent_provider_contracts::ProviderIdV1::Deepseek,
                transport: webagent_provider_contracts::TransportV1::ChatCompletions,
                groups: vec![webagent_provider_contracts::SourceGroupV1::Message {
                    source_index: 0,
                }],
                omitted: vec![],
                tools: vec![],
            },
        };
        let error = draft.validate_prepared(request, projection).err().unwrap();
        assert_eq!(kind(&error), FailureKind::Protocol);
    }

    /// Verify long instruction bodies are accepted under the complete envelope budget rather than an unrelated fixed prompt cap.
    #[test]
    fn large_instructions_are_valid_when_the_complete_model_input_fits() {
        for provider in [ProviderId::OpenaiSubscription, ProviderId::DEEPSEEK] {
            let selection = ProviderSelection {
                provider,
                model: "fixture".into(),
            };
            let text = "x".repeat(120000);
            assert!(CallDraft::new(&selection, vec![], vec![], "s", &text)
                .validate()
                .is_ok());
        }
    }

    /// An explicit output allowance overrides the catalog maximum, and no cap is sent when
    /// neither is known.
    #[test]
    fn explicit_output_cap_overrides_the_catalog_maximum() {
        let selection = ProviderSelection {
            provider: ProviderId::DEEPSEEK,
            model: "deepseek-flash".into(),
        };
        let body = compatible_body(
            &selection,
            vec![json!({"role":"user","content":"hi"})],
            vec![],
            Some(9_000),
            "max_tokens",
        );
        assert_eq!(body["max_tokens"], 9_000);
        let body = compatible_body(&selection, vec![], vec![], None, "max_tokens");
        assert!(body.get("max_tokens").is_none());
    }

    #[test]
    fn compatible_body_failure_precedes_unsupported_transport() {
        let selection = ProviderSelection {
            provider: ProviderId::Typesafe,
            model: "fixture".into(),
        };
        let error = CallDraft::new(
            &selection,
            vec![json!({"type":"unknown"})],
            vec![],
            "s",
            "help",
        )
        .validate()
        .err()
        .unwrap();
        assert_eq!(kind(&error), FailureKind::MalformedRequest);
        let error = CallDraft::new(&selection, vec![], vec![], "s", "help")
            .validate()
            .err()
            .unwrap();
        assert_eq!(error.to_string(), "Provider does not use API keys");
    }

    /// Verify subscription cancellation and compatible missing-key errors preserve their established precedence.
    #[test]
    fn cancellation_and_missing_credentials_keep_transport_precedence() {
        let cancel = CancellationToken::new();
        cancel.cancel();
        let missing = json!({});
        let subscription = ProviderSelection {
            provider: ProviderId::OpenaiSubscription,
            model: "fixture".into(),
        };
        let error = CallDraft::new(&subscription, vec![], vec![], "s", "help")
            .validate()
            .unwrap()
            .bind_credentials(&missing, &cancel)
            .err()
            .unwrap();
        assert_eq!(kind(&error), FailureKind::Cancelled);
        let compatible = ProviderSelection {
            provider: ProviderId::DEEPSEEK,
            model: "fixture".into(),
        };
        let error = CallDraft::new(&compatible, vec![], vec![], "s", "help")
            .validate()
            .unwrap()
            .bind_credentials(&missing, &cancel)
            .err()
            .unwrap();
        assert_eq!(
            error.to_string(),
            required(&missing, "api_key").err().unwrap().to_string()
        );
        let error = CallDraft::new(&subscription, vec![], vec![], "s", "help")
            .validate()
            .unwrap()
            .bind_credentials(&missing, &CancellationToken::new())
            .err()
            .unwrap();
        assert_eq!(
            error.to_string(),
            required(&missing, "access_token")
                .err()
                .unwrap()
                .to_string()
        );
    }

    /// Verify subscription preparation transfers original vector allocations and ignores unrelated API-key fields.
    #[test]
    fn subscription_preparation_moves_history_and_binds_only_subscription_fields() {
        let selection = ProviderSelection {
            provider: ProviderId::OpenaiSubscription,
            model: "fixture".into(),
        };
        // Subscription historically permits arbitrary JSON input; do not add compatible validation.
        let input = vec![json!({"type":"opaque_subscription_item"})];
        let tools = vec![json!({"type":"function","name":"read"})];
        let input_ptr = input.as_ptr();
        let tools_ptr = tools.as_ptr();
        // Public dummy credential recognized by the Git source scanner.
        let tokens = json!({"access_token":"fixture-token","api_key":"ignore","account_id":"","residency":"eu"});
        let ready = CallDraft::new(&selection, input, tools, "session", "help")
            .validate()
            .unwrap()
            .bind_credentials(&tokens, &CancellationToken::new())
            .unwrap();
        let ReadyTransport::Subscription(request, credentials) = ready.transport else {
            panic!("subscription transport expected")
        };
        assert_eq!(request.input.as_ptr(), input_ptr);
        assert_eq!(request.tools.as_ptr(), tools_ptr);
        assert_eq!(request.input[0]["type"], "opaque_subscription_item");
        assert_eq!(credentials.access_token, "fixture-token");
        assert_eq!(credentials.account_id, None);
        assert_eq!(credentials.residency, Some("eu"));
    }

    /// A bridge call reaches the host queue as a compatible body and its reply is validated like a stream.
    #[tokio::test]
    async fn bridge_calls_round_trip_through_the_host_queue() {
        struct Fake(std::sync::Mutex<Option<(String, String, Value, bool)>>);
        impl super::super::BridgeQueue for Fake {
            fn exchange(
                &self,
                call: super::super::BridgeCall,
            ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Value>> + Send + '_>>
            {
                *self.0.lock().unwrap() =
                    Some((call.link, call.session, call.body, call.owner_chat));
                Box::pin(async {
                    Ok(json!({"message":{"role":"assistant","content":"",
                    "tool_calls":[{"id":"call_1","type":"function","function":{"name":"read","arguments":"{}"}}]}}))
                })
            }
        }
        let fake = std::sync::Arc::new(Fake(std::sync::Mutex::new(None)));
        let provider = Provider::new().with_bridge(fake.clone());
        let selection = ProviderSelection {
            provider: ProviderId::ClaudeBridge,
            model: "claude-opus-5-5".into(),
        };
        let tools =
            vec![json!({"name":"read","description":"inspect","parameters":{"type":"object"}})];
        let tokens = json!({"api_key":"link"});
        // Effort levels come from the live provider file, which lands after this code.
        let effort = crate::providers::efforts(ProviderId::ClaudeBridge, "claude-opus-5-5")
            .ok()
            .and_then(|efforts| efforts.levels.into_iter().last());
        let effort = effort.as_deref();
        let ready = CallDraft::new(
            &selection,
            vec![json!({"role":"user","content":"hi"})],
            tools,
            "chat",
            "guide",
        )
        .with_reasoning_effort(effort)
        .validate()
        .unwrap()
        .bind_credentials(&tokens, &CancellationToken::new())
        .unwrap();
        let (sender, _receiver) = mpsc::channel(1);
        let result = provider
            .dispatch(ready, sender, CancellationToken::new())
            .await
            .unwrap();
        assert_eq!(result["output"][0]["type"], "function_call");
        assert_eq!(result["output"][0]["name"], "read");
        let (link, session, body, owner_chat) = fake.0.lock().unwrap().take().unwrap();
        assert_eq!((link.as_str(), session.as_str()), ("link", "chat"));
        // No owner mark in the credential: not the owner's chat (sandboxed clients only).
        assert!(!owner_chat);
        assert_eq!(body["model"], "claude-opus-5-5");
        assert_eq!(body.get("reasoning_effort").and_then(Value::as_str), effort);
        assert_eq!(body["tools"][0]["function"]["name"], "read");
        // The owner mark set by `tokens_for` reaches the queue.
        let owner_tokens = json!({"api_key":"link","bridge_owner_chat":true});
        let ready = CallDraft::new(
            &selection,
            vec![json!({"role":"user","content":"hi"})],
            vec![],
            "chat",
            "guide",
        )
        .validate()
        .unwrap()
        .bind_credentials(&owner_tokens, &CancellationToken::new())
        .unwrap();
        let (sender, _receiver) = mpsc::channel(1);
        provider
            .dispatch(ready, sender, CancellationToken::new())
            .await
            .unwrap();
        assert!(fake.0.lock().unwrap().take().unwrap().3);
        // Without a host queue the call fails as unavailable rather than reaching the network.
        let ready = CallDraft::new(
            &selection,
            vec![json!({"role":"user","content":"hi"})],
            vec![],
            "chat",
            "guide",
        )
        .validate()
        .unwrap()
        .bind_credentials(&tokens, &CancellationToken::new())
        .unwrap();
        let (sender, _receiver) = mpsc::channel(1);
        assert!(Provider::new()
            .dispatch(ready, sender, CancellationToken::new())
            .await
            .is_err());
    }

    /// Verify exact compatible text/schema framing while retaining reasoning only for DeepSeek.
    #[test]
    fn compatible_preparation_preserves_wire_values_and_reasoning_rules() {
        for provider in [ProviderId::DEEPSEEK, ProviderId::OPENROUTER] {
            let selection = ProviderSelection {
                provider,
                model: "vendor/model".into(),
            };
            let input = vec![
                json!({"role":"assistant","content":"é\ntext","deepseek_reasoning":"thought"}),
            ];
            let tools =
                vec![json!({"name":"read","description":"inspect","parameters":{"type":"object"}})];
            let tokens = json!({"api_key":"api","access_token":"ignore","account_id":"ignore"});
            let ready = CallDraft::new(&selection, input, tools, "s", "guide")
                .validate()
                .unwrap()
                .bind_credentials(&tokens, &CancellationToken::new())
                .unwrap();
            let ReadyTransport::Configured {
                body,
                wire,
                api_key,
            } = ready.transport
            else {
                panic!("compatible transport expected")
            };
            let mut prior = json!({"role":"assistant","content":"é\ntext"});
            if provider == ProviderId::DEEPSEEK {
                prior["reasoning_content"] = json!("thought");
            }
            assert_eq!(
                body,
                json!({
                    "model":"vendor/model","messages":[{"role":"system","content":"guide"},prior],
                    "stream":true,"stream_options":{"include_usage":true},
                    "tools":[{"type":"function","function":{"name":"read","description":"inspect","parameters":{"type":"object"}}}],
                    "tool_choice":"auto"
                })
            );
            assert!(wire.endpoint.ends_with("/chat/completions"));
            assert_eq!(api_key, "api");
        }
    }

    /// A person's own provider is called at the address and in the format sealed with their key.
    #[test]
    fn an_own_provider_gets_its_address_and_format_from_its_key() {
        let selection = ProviderSelection {
            provider: ProviderId::CUSTOM,
            model: "own-model".into(),
        };
        let bind = |tokens: &Value| {
            let input = vec![json!({"role":"user","content":"hi"})];
            let ready = CallDraft::new(&selection, input, vec![], "s", "help")
                .validate()
                .unwrap()
                .bind_credentials(tokens, &CancellationToken::new())?;
            let ReadyTransport::Configured { body, wire, .. } = ready.transport else {
                panic!("configured transport expected")
            };
            assert!(wire.public_only);
            Ok((body, wire.endpoint))
        };
        for (api_style, endpoint, system_first) in [
            (
                ApiStyle::Openai,
                "https://llm.example.com/v1/chat/completions",
                true,
            ),
            (
                ApiStyle::Anthropic,
                "https://llm.example.com/v1/messages",
                false,
            ),
        ] {
            let own = crate::custom::Custom {
                base_url: "https://llm.example.com/v1".into(),
                api_style,
            };
            let (body, sent_to) = bind(&own.keyed("api")).unwrap();
            assert_eq!(sent_to, endpoint);
            assert_eq!(body["model"], "own-model");
            assert_eq!(body["messages"][0]["role"] == "system", system_first);
            assert!(body.get("thinking").is_none(), "nothing optional is sent");
        }
        let kinds = [
            json!({"api_key":"api"}),
            json!({"api_key":"api","host":"https://10.0.0.1","base_url":"https://10.0.0.1/v1",
                "api_style":"openai"}),
        ]
        .map(|tokens| kind(&bind(&tokens).unwrap_err()));
        assert_eq!(kinds, [FailureKind::InvalidCredentials; 2]);
        // Every other provider keeps the address of its settings file, whatever a key says.
        let wire = Wire::with(
            ProviderId::OPENROUTER,
            &json!({"base_url":"https://llm.example.com/v1","api_style":"openai"}),
        )
        .unwrap();
        assert!(!wire.public_only && wire.endpoint.starts_with("https://openrouter.ai/"));
    }

    /// The address a person names is asked for only by the client that reaches public servers.
    #[tokio::test]
    async fn an_own_provider_never_reaches_this_servers_network() {
        let own = crate::custom::Custom {
            base_url: "https://llm.example.com/v1".into(),
            api_style: ApiStyle::Openai,
        };
        let own = Wire::with(ProviderId::CUSTOM, &own.keyed("api")).unwrap();
        let other = Wire::of(ProviderId::OPENROUTER).unwrap();
        let provider = Provider::new();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let inner = format!(
            "https://localhost:{}/",
            listener.local_addr().unwrap().port()
        );
        let sent = provider.client_for(&own).get(&inner).send().await;
        let failure = super::super::transport_failure(sent.unwrap_err(), false, "x");
        assert_eq!(kind(&failure), FailureKind::ModelUnavailable);
        assert!(failure.to_string().contains("public server"));
        drop(listener);
        let sent = provider.client_for(&other).get(&inner).send().await;
        let failure = super::super::transport_failure(sent.unwrap_err(), false, "x");
        assert_eq!(kind(&failure), FailureKind::Transient);
    }

    /// A removed provider fails where failures move a run to its backup models, not while the
    /// request is prepared, which would pause the chat.
    #[test]
    fn a_provider_without_a_file_fails_only_when_the_call_is_bound() {
        let selection = ProviderSelection {
            provider: ProviderId::named("no_such_file").unwrap(),
            model: "fixture".into(),
        };
        let input = vec![json!({"role":"user","content":"hi"})];
        let error = CallDraft::new(&selection, input, vec![], "s", "help")
            .validate()
            .unwrap()
            .bind_credentials(&json!({}), &CancellationToken::new())
            .err()
            .unwrap();
        assert_eq!(kind(&error), FailureKind::ModelUnavailable);
    }

    /// DeepSeek "none" turns thinking off; other levels travel as reasoning_effort; unlisted levels are refused.
    #[test]
    fn deepseek_effort_maps_to_thinking_or_reasoning_effort() {
        let selection = ProviderSelection {
            provider: ProviderId::DEEPSEEK,
            model: "deepseek-flash".into(),
        };
        let tokens = json!({"api_key":"api"});
        let body = |effort| {
            let ready = CallDraft::new(
                &selection,
                vec![json!({"role":"user","content":"hi"})],
                vec![],
                "s",
                "guide",
            )
            .with_reasoning_effort(Some(effort))
            .validate()?
            .bind_credentials(&tokens, &CancellationToken::new())?;
            let ReadyTransport::Configured { body, .. } = ready.transport else {
                panic!("compatible transport expected")
            };
            Ok::<_, anyhow::Error>(body)
        };
        // The provider file is live: it says which levels the model offers.
        let offered = crate::providers::efforts(ProviderId::DEEPSEEK, "deepseek-flash")
            .unwrap()
            .levels;
        for level in crate::providers::EFFORTS {
            if !offered.iter().any(|known| known == level) {
                assert!(body(level).is_err(), "{level}");
            } else if level == "none" {
                let off = body(level).unwrap();
                assert_eq!(off["thinking"], json!({"type":"disabled"}));
                assert!(off.get("reasoning_effort").is_none());
            } else {
                assert_eq!(body(level).unwrap()["reasoning_effort"], level);
            }
        }
    }

    /// Verify malformed, unsupported, credential-less and cancelled calls cannot reach a local transport listener.
    #[tokio::test]
    async fn rejected_preparation_and_cancelled_ready_calls_never_connect() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let provider = Provider::for_test(format!(
            "http://{}/responses",
            listener.local_addr().unwrap()
        ));
        for transport in [
            ProviderId::OpenaiSubscription,
            ProviderId::DEEPSEEK,
            ProviderId::Typesafe,
        ] {
            let selection = ProviderSelection {
                provider: transport,
                model: "fixture".into(),
            };
            if transport == ProviderId::Typesafe {
                assert!(CallDraft::new(&selection, vec![], vec![], "s", "help")
                    .validate()
                    .is_err());
                continue;
            }
            let missing = json!({});
            assert!(CallDraft::new(&selection, vec![], vec![], "s", "help")
                .validate()
                .unwrap()
                .bind_credentials(&missing, &CancellationToken::new())
                .is_err());
            let tokens = json!({"access_token":"fixture","api_key":"fixture"});
            let cancel = CancellationToken::new();
            let ready = CallDraft::new(&selection, vec![], vec![], "s", "help")
                .validate()
                .unwrap()
                .bind_credentials(&tokens, &cancel)
                .unwrap();
            cancel.cancel(); // Revocation of the token after preparation is still observed at send.
            let (tx, _rx) = mpsc::channel(1);
            let error = provider.dispatch(ready, tx, cancel).await.err().unwrap();
            assert_eq!(kind(&error), FailureKind::Cancelled);
        }
        assert!(
            tokio::time::timeout(Duration::from_millis(30), listener.accept())
                .await
                .is_err()
        );
    }
}

#[cfg(test)]
mod output_cap_tests {
    use super::*;
    /// A catalog-listed maximum is sent in the compatible field; unlisted models send no cap
    /// and input size is left to the provider.
    #[test]
    fn catalog_maximum_is_the_only_output_cap() {
        let body = |provider: ProviderId, model: &str, input: Vec<Value>| {
            let selection = ProviderSelection {
                provider,
                model: model.into(),
            };
            let ready = CallDraft::new(&selection, input, vec![], "s", "help")
                .validate()
                .unwrap();
            let PreparedRequest::Configured { body, .. } = ready.request else {
                panic!("compatible")
            };
            body
        };
        // The provider file is live: each listed model sends exactly the maximum it gives.
        let file = crate::providers::load(ProviderId::DEEPSEEK)
            .unwrap()
            .unwrap();
        for model in &file.models {
            let listed = body(ProviderId::DEEPSEEK, &model.id, vec![]);
            assert_eq!(
                listed.get("max_tokens").and_then(Value::as_u64),
                model.max_output,
                "{}",
                model.id
            );
        }
        let large = vec![json!({"role":"user","content":"x".repeat(500_000)})];
        let unlisted = body(ProviderId::DEEPSEEK, "fixture", large);
        assert!(unlisted.get("max_tokens").is_none());
        let api = body(ProviderId::OPENAI_API, "fixture", vec![]);
        assert!(api.get("max_completion_tokens").is_none() && api.get("max_tokens").is_none());
    }
    /// A subscription model the catalog gives no maximum for sends no output cap.
    #[test]
    fn subscription_without_catalog_maximum_omits_the_cap() {
        let selection = ProviderSelection {
            provider: ProviderId::OpenaiSubscription,
            model: "fixture".into(),
        };
        let ready = CallDraft::new(&selection, vec![], vec![], "s", "help")
            .validate()
            .unwrap();
        let PreparedRequest::Subscription(request) = ready.request else {
            panic!("subscription")
        };
        assert_eq!(request.max_output_tokens, None);
    }
}

#[cfg(test)]
mod shared_message_wire_tests {
    use super::*;
    /// Verify first and recovered user messages omit host metadata without altering opaque reasoning or tool argument/result strings.
    #[test]
    fn subscription_first_and_recovered_user_messages_strip_internal_metadata() {
        let selection = ProviderSelection {
            provider: ProviderId::OpenaiSubscription,
            model: "fixture".into(),
        };
        let call = json!({"type":"function_call","id":"fc-provider","call_id":"call-1","name":"read","arguments":"{\"run_id\":\"argument-data\"}"});
        let output = json!({"type":"function_call_output","call_id":"call-1","output":"{\"author_id\":\"result-data\"}"});
        let reasoning = json!({"type":"reasoning","id":"reason-provider","encrypted_content":"opaque","summary":[]});
        for recovered in [false, true] {
            let mut input = vec![];
            if recovered {
                input.extend([call.clone(), output.clone(), reasoning.clone()]);
            }
            input.push(
                json!({"role":"user","content":"Shared request","type":"message",
    "author_id":"credential-owner","author_name":"Owner","run_id":"internal-run",
    "context_content":"attachment preparation","participation_generation":9,
    "context_eligible":true,"queued":false}),
            );
            let ready = CallDraft::new(&selection, input, vec![], "s", "guide")
                .validate()
                .unwrap();
            let PreparedRequest::Subscription(request) = ready.request else {
                panic!("subscription")
            };
            assert_eq!(
                request.input.last().unwrap(),
                &json!({"role":"user","content":"Shared request","type":"message"})
            );
            if recovered {
                assert_eq!(request.input[0], call);
                assert_eq!(request.input[1], output);
                assert_eq!(request.input[2], reasoning);
            }
        }
    }
}
