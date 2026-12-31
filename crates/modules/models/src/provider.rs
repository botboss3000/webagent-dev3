//! Validated provider identity and selection. Credentials and network I/O remain host-owned.
use anyhow::{anyhow, bail, Result};
use serde_json::Value;

/// Who answers a model's calls. A variant exists only where the app needs its own code for the
/// provider; every other provider is [`ProviderId::Configured`] and described by its settings
/// file alone (`config/models/providers/<id>.json`, see `crate::providers`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProviderId {
    OpenaiSubscription,
    Typesafe,
    /// A linked client (for example a local Claude Code) answers each call; no network endpoint.
    ClaudeBridge,
    /// A linked OpenCode harness answers each call; no network endpoint.
    OpencodeBridge,
    /// A linked Kilo Code CLI answers each call; no network endpoint.
    KiloBridge,
    /// A linked Freebuff CLI answers each call; no network endpoint.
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
    /// An API-key provider whose settings file gives its address and request format.
    Configured(ConfiguredId),
}

/// The id of a configured provider: its settings file's name. Kept inline so that
/// [`ProviderId`] stays `Copy`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ConfiguredId {
    len: u8,
    bytes: [u8; Self::MAX],
}

impl ConfiguredId {
    /// The longest id, in bytes.
    pub const MAX: usize = 32;

    /// A lowercase letter, then lowercase letters, digits and underscores; `None` otherwise.
    #[must_use]
    pub const fn new(id: &str) -> Option<Self> {
        let source = id.as_bytes();
        if source.is_empty() || source.len() > Self::MAX || !source[0].is_ascii_lowercase() {
            return None;
        }
        let mut bytes = [0; Self::MAX];
        let mut at = 0;
        while at < source.len() {
            let byte = source[at];
            if !(byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_') {
                return None;
            }
            bytes[at] = byte;
            at += 1;
        }
        Some(Self {
            len: source.len() as u8,
            bytes,
        })
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        std::str::from_utf8(&self.bytes[..usize::from(self.len)]).unwrap_or_default()
    }
}

impl std::fmt::Debug for ConfiguredId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A configured provider known at compile time.
const fn configured(id: &str) -> ProviderId {
    match ConfiguredId::new(id) {
        Some(id) => ProviderId::Configured(id),
        None => panic!("invalid provider id"),
    }
}

/// The providers with their own code, by the name saved models and settings files use.
const BUILT_IN: [(ProviderId, &str); 13] = [
    (ProviderId::OpenaiSubscription, "openai_subscription"),
    (ProviderId::Typesafe, "typesafe"),
    (ProviderId::ClaudeBridge, "claude_bridge"),
    (ProviderId::OpencodeBridge, "opencode_bridge"),
    (ProviderId::KiloBridge, "kilo_bridge"),
    (ProviderId::FreebuffBridge, "freebuff_bridge"),
    (ProviderId::CodexBridge, "codex_bridge"),
    (ProviderId::AntigravityBridge, "antigravity_bridge"),
    (ProviderId::GeminiBridge, "gemini_bridge"),
    (ProviderId::GrokBridge, "grok_bridge"),
    (ProviderId::CopilotBridge, "copilot_bridge"),
    (ProviderId::Loadtest, "loadtest"),
    (ProviderId::Local, "local"),
];

impl serde::Serialize for ProviderId {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> serde::Deserialize<'de> for ProviderId {
    /// Any well-formed id is read, so a saved model whose provider file is gone stays readable
    /// and only its calls fail.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let name = std::borrow::Cow::<str>::deserialize(deserializer)?;
        Self::named(&name).ok_or_else(|| serde::de::Error::custom("Unsupported provider"))
    }
}

impl ProviderId {
    // Configured providers that code names: image routes, and tests.
    pub const OPENAI_API: Self = configured("openai_api");
    pub const ANTHROPIC_API: Self = configured("anthropic_api");
    pub const OPENROUTER: Self = configured("openrouter");
    pub const GEMINI: Self = configured("gemini");
    pub const DEEPSEEK: Self = configured("deepseek");
    /// A provider one person describes themselves; see `crate::custom`. It has no settings file.
    pub const CUSTOM: Self = configured("custom");

    /// The provider saved as `name`; `None` for a malformed name. A well-formed name needs no
    /// settings file here (see `crate::transport`).
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        BUILT_IN
            .iter()
            .find(|(_, known)| *known == name)
            .map(|(provider, _)| *provider)
            .or_else(|| ConfiguredId::new(name).map(Self::Configured))
    }
    /// The name saved models, settings files and usage records use.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Configured(id) => id.as_str(),
            _ => BUILT_IN
                .iter()
                .find(|(provider, _)| provider == self)
                .map_or("", |(_, name)| name),
        }
    }
    /// Described by its settings file alone: called with an API key at the file's address.
    #[must_use]
    pub fn is_configured(self) -> bool {
        matches!(self, Self::Configured(_))
    }
    /// A connection's transport is its provider: one type under both names.
    #[must_use]
    pub fn provider_id(self) -> Self {
        self
    }
    /// Whether a connection to this provider holds a credential document with an API key (a
    /// bridge's is its link secret).
    #[must_use]
    pub fn uses_api_key(self) -> bool {
        self == Self::Typesafe || self.is_bridge() || self.is_configured()
    }
    /// Whether the input of a reply that is stopped half-way is known: the provider reports it
    /// at the start, or answers in one piece so that nothing is owed yet. The others report it
    /// at the end only, and a stopped call of theirs is counted by an estimate. Owners are
    /// charged by this, so a file's Claude format alone does not claim it.
    #[must_use]
    pub fn counts_stopped_input(self) -> bool {
        matches!(self, Self::ANTHROPIC_API | Self::Typesafe | Self::Local)
    }
    /// A linked client answers these providers' calls through the host's harness bridge queue.
    pub fn is_bridge(self) -> bool {
        matches!(
            self,
            Self::ClaudeBridge
                | Self::OpencodeBridge
                | Self::KiloBridge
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
            Self::ClaudeBridge | Self::OpencodeBridge | Self::KiloBridge | Self::CodexBridge
        )
    }
    /// Bridges whose client keeps checkpoint sessions across folds (Claude Code, OpenCode, Kilo):
    /// after a fold the chat's next harness session forks a checkpoint holding the earlier
    /// summary blocks. Every other bridge starts a fresh harness session after a fold.
    pub fn bridge_checkpoints(self) -> bool {
        matches!(
            self,
            Self::ClaudeBridge | Self::OpencodeBridge | Self::KiloBridge
        )
    }
    /// Bridges whose client continues a fork as a copy of the original chat's harness session
    /// (Claude Code copies its session file, Codex forks the thread), so a fork from the newest
    /// reply keeps the cache. OpenCode and Kilo fork only for summaries; a chat fork starts fresh.
    pub fn bridge_session_copy(self) -> bool {
        matches!(self, Self::ClaudeBridge | Self::CodexBridge)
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
        for provider in [json!("Other"), json!(null), json!(7), json!("")] {
            assert!(ProviderSelection::parse(
                &json!({"provider":provider,"model":"valid"}),
                "default"
            )
            .is_err());
        }
    }
}

#[cfg(test)]
mod id_tests {
    use super::*;
    /// Names are what saved models hold, so each must read back as the provider it was.
    #[test]
    fn ids_keep_their_saved_names() {
        for (provider, name) in BUILT_IN {
            assert_eq!(provider.as_str(), name);
            assert_eq!(ProviderId::named(name), Some(provider));
            assert!(!provider.is_configured());
        }
        for name in ["deepseek", "anthropic_api", "a_provider_added_later"] {
            let provider: ProviderId = serde_json::from_value(serde_json::json!(name)).unwrap();
            assert!(provider.is_configured() && provider.uses_api_key());
            assert_eq!(serde_json::to_value(provider).unwrap(), name);
        }
        assert_eq!(ProviderId::named("deepseek"), Some(ProviderId::DEEPSEEK));
        let long = "a".repeat(ConfiguredId::MAX + 1);
        for name in ["", "../x", "A", "a-b", "a.b", "1a", "_a", long.as_str()] {
            assert_eq!(ProviderId::named(name), None, "{name}");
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

pub(crate) use crate::transport::{bound_key, saved_host};
pub use crate::transport::{
    key_host, keyed, projection_id, typed_failure, CallDraft, Provider, ProviderFailure,
};

#[cfg(test)]
pub use crate::transport::DEFAULT_INSTRUCTIONS;
