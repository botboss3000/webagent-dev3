//! Validated provider identity and selection. Credentials and network I/O remain host-owned.
use anyhow::{anyhow, bail, Result};
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderId {
    OpenaiSubscription,
    Deepseek,
    OpenaiApi,
    AnthropicApi,
    Openrouter,
    Abacus,
    Gemini,
    Groq,
    Together,
    Mistral,
    Fireworks,
    Xai,
    Perplexity,
    Deepinfra,
    Typesafe,
    /// A linked client (for example a local Claude Code) answers each call; no network endpoint.
    ClaudeBridge,
    /// A linked OpenCode harness answers each call; no network endpoint.
    OpencodeBridge,
    /// A linked Muse harness answers each call; no network endpoint.
    MuseBridge,
    /// A linked Freebuff desktop agent answers each call; no network endpoint.
    FreebuffBridge,
    /// A linked ChatGPT Codex CLI answers each call; no network endpoint.
    CodexBridge,
    /// A linked Antigravity CLI answers each call; no network endpoint.
    AntigravityBridge,
    /// A linked Gemini CLI answers each call; no network endpoint.
    GeminiBridge,
    /// A linked Grok Build CLI (formerly Cursor) answers each call; no network endpoint.
    GrokBridge,
    /// A linked GitHub Copilot CLI answers each call; no network endpoint.
    CopilotBridge,
    /// Capacity tests: the server itself answers from the user message's script (`TOOL` and
    /// `REPLY` lines). No network, no cost; only an administrator can create its connections.
    Loadtest,
    /// Self-hosted decision models on the private network, reached through the host's local
    /// models relay socket; no key in the app and no network endpoint of its own.
    Local,
}

impl ProviderId {
    /// A linked client answers these providers' calls through the host's harness bridge queue.
    pub fn is_bridge(self) -> bool {
        matches!(
            self,
            Self::ClaudeBridge
                | Self::OpencodeBridge
                | Self::MuseBridge
                | Self::FreebuffBridge
                | Self::CodexBridge
                | Self::AntigravityBridge
                | Self::GeminiBridge
                | Self::GrokBridge
                | Self::CopilotBridge
                | Self::Loadtest
        )
    }
    /// Bridges whose harness can fork a chat's session, so a summary reuses its cached prefix.
    /// A call still reaches only clients that report fork support for the provider.
    pub fn bridge_forks(self) -> bool {
        matches!(
            self,
            Self::ClaudeBridge | Self::OpencodeBridge | Self::CodexBridge
        )
    }
    /// Bridges whose client keeps checkpoint sessions across folds (Claude Code, OpenCode):
    /// after a fold the chat's next harness session forks a checkpoint holding the earlier
    /// summary blocks. Every other bridge starts a fresh harness session after a fold.
    pub fn bridge_checkpoints(self) -> bool {
        matches!(self, Self::ClaudeBridge | Self::OpencodeBridge)
    }
    /// Bridges whose client continues a fork as a copy of the original chat's harness session
    /// (Claude Code copies its session file, Codex forks the thread), so a fork from the newest
    /// reply keeps the cache. OpenCode forks only for summaries; a chat fork starts fresh.
    pub fn bridge_session_copy(self) -> bool {
        matches!(self, Self::ClaudeBridge | Self::CodexBridge)
    }
    /// Installation-owned endpoints only. Client catalog payloads cannot override these.
    pub fn chat_endpoint(self) -> Option<&'static str> {
        match self {
            Self::OpenaiSubscription
            | Self::Typesafe
            | Self::ClaudeBridge
            | Self::OpencodeBridge
            | Self::MuseBridge
            | Self::FreebuffBridge
            | Self::CodexBridge
            | Self::AntigravityBridge
            | Self::GeminiBridge
            | Self::GrokBridge
            | Self::CopilotBridge
            | Self::Loadtest
            | Self::Local => None,
            Self::Deepseek => Some("https://api.deepseek.com/chat/completions"),
            Self::OpenaiApi => Some("https://api.openai.com/v1/chat/completions"),
            // Marks Claude API as key-based; calls go to the native Messages endpoint
            // (`transport::anthropic`), which carries effort and prompt caching.
            Self::AnthropicApi => Some("https://api.anthropic.com/v1/chat/completions"),
            Self::Openrouter => Some("https://openrouter.ai/api/v1/chat/completions"),
            Self::Abacus => Some("https://routellm.abacus.ai/v1/chat/completions"),
            Self::Gemini => {
                Some("https://generativelanguage.googleapis.com/v1beta/openai/chat/completions")
            }
            Self::Groq => Some("https://api.groq.com/openai/v1/chat/completions"),
            Self::Together => Some("https://api.together.xyz/v1/chat/completions"),
            Self::Mistral => Some("https://api.mistral.ai/v1/chat/completions"),
            Self::Fireworks => Some("https://api.fireworks.ai/inference/v1/chat/completions"),
            Self::Xai => Some("https://api.x.ai/v1/chat/completions"),
            Self::Perplexity => Some("https://api.perplexity.ai/chat/completions"),
            Self::Deepinfra => Some("https://api.deepinfra.com/v1/openai/chat/completions"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
/// Saved selections may still carry the retired `limits` key; it is ignored.
pub struct ProviderSelection {
    pub provider: ProviderId,
    pub model: String,
}

impl ProviderSelection {
    /// Model-only legacy settings select the original subscription adapter.
    /// Explicit invalid provider values must never silently select a transport.
    pub fn parse(value: &Value, default_model: &str) -> Result<Self> {
        if !value.is_object() {
            bail!("Invalid provider selection");
        }
        let provider = match value.get("provider") {
            None => ProviderId::OpenaiSubscription,
            Some(value) => serde_json::from_value(value.clone())
                .map_err(|_| anyhow!("Unsupported provider identifier"))?,
        };
        let model = match value.get("model") {
            None => default_model,
            Some(value) => value.as_str().ok_or_else(|| anyhow!("Invalid model"))?,
        };
        if !crate::valid_model(model) {
            bail!("Invalid model");
        }
        Ok(Self {
            provider,
            model: model.to_owned(),
        })
    }

    /// Compaction budget in the four-byte estimate: the provider catalog's context window
    /// less an 8,192-token output reserve. `None` for a provider without a file.
    /// This sizes compaction only; calls are not rejected by it (the provider decides).
    pub fn input_budget_bytes(&self) -> Result<Option<usize>> {
        self.input_budget_bytes_with(8_192)
    }

    /// Compaction budget with an explicit output reserve in tokens: the room a prompt may
    /// use once the provider counts the requested output against the same context window.
    pub fn input_budget_bytes_with(&self, output_reserve_tokens: usize) -> Result<Option<usize>> {
        // The full limit: a model's ceiling may be set above the bridge margin.
        crate::providers::context_limit(self.provider, &self.model)
            .map(|limit| limit.full.unwrap_or(limit.tokens))
            .map(|context| {
                context
                    .saturating_sub(output_reserve_tokens)
                    .checked_mul(4)
                    .ok_or_else(|| anyhow!("Model input budget overflow"))
            })
            .transpose()
    }

    /// Serialize the pinned provider/model identity for durable selection plans.
    pub fn value(&self) -> Value {
        serde_json::to_value(self).expect("Provider selection serialization")
    }
}

#[cfg(test)]
mod selection_tests {
    use super::*;
    use serde_json::json;
    /// Verify only an omitted provider selects subscription compatibility; explicit unsupported values fail.
    #[test]
    fn legacy_selection_defaults_only_missing_provider() {
        let selection =
            ProviderSelection::parse(&json!({"model":"legacy-model"}), "default").unwrap();
        assert_eq!(selection.provider, ProviderId::OpenaiSubscription);
        assert_eq!(
            selection.value(),
            json!({"provider":"openai_subscription","model":"legacy-model"})
        );
        assert_eq!(
            ProviderSelection::parse(&json!({}), "default")
                .unwrap()
                .model,
            "default"
        );
        // Selections saved before per-agent limits were retired still load.
        let saved: ProviderSelection = serde_json::from_value(
            json!({"provider":"deepseek","model":"m","limits":{"input_tokens":1,"output_tokens":1}}),
        )
        .unwrap();
        assert_eq!(saved.value(), json!({"provider":"deepseek","model":"m"}));
        let parsed =
            ProviderSelection::parse(&json!({"model":"m","limits":null}), "default").unwrap();
        assert_eq!(parsed.model, "m");
        // The compaction budget follows the catalog context window, less the output reserve.
        let luna = ProviderSelection::parse(&json!({"model":"gpt-6-luna"}), "default").unwrap();
        let window = crate::providers::context_limit(luna.provider, &luna.model)
            .map(|limit| limit.full.unwrap_or(limit.tokens))
            .unwrap();
        assert_eq!(
            luna.input_budget_bytes().unwrap(),
            Some((window - 8_192) * 4)
        );
        assert_eq!(
            luna.input_budget_bytes_with(64_000).unwrap(),
            Some((window - 64_000) * 4)
        );
        // A model no source knows gets the cautious default window.
        assert_eq!(
            parsed.input_budget_bytes().unwrap(),
            Some((200_000 - 8_192) * 4)
        );
        for provider in [json!("other"), json!(null), json!(7), json!("")] {
            assert!(ProviderSelection::parse(
                &json!({"provider":provider,"model":"valid"}),
                "default"
            )
            .is_err());
        }
    }
}

#[cfg(test)]
mod upstream_id_tests {
    /// Accept vendor/model identifiers while rejecting whitespace, control characters and URL query syntax.
    #[test]
    fn selection_accepts_namespaced_models_without_accepting_controls() {
        use super::ProviderSelection;
        use serde_json::json;
        assert!(ProviderSelection::parse(
            &json!({"provider":"deepseek","model":"organization/model-name"}),
            "default"
        )
        .is_ok());
        for model in ["model\n", "model name", "model?token=x"] {
            assert!(ProviderSelection::parse(
                &json!({"provider":"deepseek","model":model}),
                "default"
            )
            .is_err());
        }
    }
}

pub use crate::transport::{projection_id, typed_failure, CallDraft, Provider, ProviderFailure};

#[cfg(test)]
pub use crate::transport::DEFAULT_INSTRUCTIONS;
