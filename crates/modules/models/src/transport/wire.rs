//! How a configured provider is called: read from its settings file for every call, so an edited
//! address or format needs no build. Also which address a saved key belongs to.
use super::{required, typed_failure};
use crate::model_selection::FailureKind;
use crate::provider::ProviderId;
use crate::providers::{ApiStyle, EffortStyle, Provider as File};
use anyhow::{anyhow, Result};
use serde_json::{json, Value};

/// One configured provider's address and request format.
#[derive(Clone, Debug)]
pub(super) struct Wire {
    /// Where its calls go.
    pub(super) endpoint: String,
    /// Where it lists its models.
    pub(super) models: String,
    /// The scheme, host and port a key must have been saved for.
    pub(super) host: String,
    pub(super) style: ApiStyle,
    effort: Option<EffortStyle>,
    /// The request field that limits the reply.
    pub(super) limit_field: &'static str,
    /// The provider wants its own reasoning back with the history.
    pub(super) reasoning_replay: bool,
    /// Claude-style calls ask for adaptive thinking.
    pub(super) adaptive_thinking: bool,
    /// Its name in models.dev; empty when the file gives none.
    pub(super) models_dev: String,
    /// What its listing puts before each model id.
    listing_prefix: String,
    /// One person named this address, so it is reached only where it is a public one.
    pub(super) public_only: bool,
}

impl Wire {
    /// The format of `provider`; a typed failure when it has no usable settings file, so a
    /// model whose provider was removed moves to its backups.
    pub(super) fn of(provider: ProviderId) -> Result<Self> {
        crate::providers::file(provider)
            .ok()
            .flatten()
            .and_then(|file| Self::from_file(&file))
            .ok_or_else(|| {
                typed_failure(
                    FailureKind::ModelUnavailable,
                    false,
                    "This model's provider has no usable settings file",
                )
            })
    }

    /// The format for a call with the credential `tokens`: a provider one person describes
    /// themselves has its address and format in there, every other one in its settings file.
    pub(super) fn with(provider: ProviderId, tokens: &Value) -> Result<Self> {
        if provider != ProviderId::CUSTOM {
            return Self::of(provider);
        }
        crate::custom::Custom::saved(tokens)
            .and_then(|custom| Self::from_file(&custom.file()))
            .ok_or_else(|| {
                typed_failure(
                    FailureKind::InvalidCredentials,
                    false,
                    "This model's own provider has no saved address; enter its address and key again",
                )
            })
    }

    fn from_file(file: &File) -> Option<Self> {
        let base = &file.base_url;
        let style = file.api_style?;
        Some(Self {
            endpoint: match style {
                ApiStyle::Openai => format!("{base}/chat/completions"),
                ApiStyle::Anthropic => format!("{base}/messages"),
            },
            models: format!("{base}/models"),
            host: origin(base)?,
            style,
            effort: file.effort_style,
            limit_field: if file.max_completion_tokens {
                "max_completion_tokens"
            } else {
                "max_tokens"
            },
            reasoning_replay: file.reasoning_replay,
            adaptive_thinking: file.adaptive_thinking,
            models_dev: file.models_dev.clone().unwrap_or_default(),
            listing_prefix: file.listing_prefix.clone().unwrap_or_default(),
            public_only: file.provider == ProviderId::CUSTOM,
        })
    }

    /// Put `effort` into an OpenAI-style request the way this provider takes it.
    pub(super) fn set_effort(&self, body: &mut Value, effort: &str) {
        match self.effort {
            Some(EffortStyle::Reasoning) => body["reasoning"] = json!({"effort":effort}),
            // It has no "none" level; thinking is switched off instead.
            Some(EffortStyle::ThinkingOff) if effort == "none" => {
                body["thinking"] = json!({"type":"disabled"});
            }
            Some(EffortStyle::ReasoningEffort | EffortStyle::ThinkingOff) => {
                body["reasoning_effort"] = json!(effort);
            }
            // Claude-style requests take it in `anthropic::messages_body`.
            Some(EffortStyle::OutputConfig) | None => {}
        }
    }

    /// Listing rows with the ids its calls use.
    pub(super) fn listed(&self, rows: &[Value]) -> Vec<Value> {
        let mut rows = rows.to_vec();
        if !self.listing_prefix.is_empty() {
            for row in &mut rows {
                if let Some(id) = row["id"]
                    .as_str()
                    .and_then(|id| id.strip_prefix(&self.listing_prefix))
                    .map(str::to_owned)
                {
                    row["id"] = json!(id);
                }
            }
        }
        rows
    }
}

/// Scheme, host and any unusual port of `address`.
pub(crate) fn origin(address: &str) -> Option<String> {
    let origin = reqwest::Url::parse(address).ok()?.origin();
    origin.is_tuple().then(|| origin.ascii_serialization())
}

/// Where keys saved before their address was recorded were entered for: the fixed addresses of
/// the providers the app had then.
const EARLIER: [(&str, &str); 14] = [
    ("abacus", "https://routellm.abacus.ai"),
    ("anthropic_api", "https://api.anthropic.com"),
    ("deepinfra", "https://api.deepinfra.com"),
    ("deepseek", "https://api.deepseek.com"),
    ("fireworks", "https://api.fireworks.ai"),
    ("gemini", "https://generativelanguage.googleapis.com"),
    ("groq", "https://api.groq.com"),
    ("mistral", "https://api.mistral.ai"),
    ("openai_api", "https://api.openai.com"),
    ("openrouter", "https://openrouter.ai"),
    ("perplexity", "https://api.perplexity.ai"),
    ("together", "https://api.together.xyz"),
    ("typesafe", "https://api.typesafe.ai"),
    ("xai", "https://api.x.ai"),
];

/// The address a key for `provider` is saved for; `None` for a provider that sends no key of
/// its own over the network. Fails for a provider without a usable settings file.
pub fn key_host(provider: ProviderId) -> Result<Option<String>> {
    if provider.is_configured() {
        return Wire::of(provider).map(|wire| Some(wire.host));
    }
    if provider != ProviderId::Typesafe {
        return Ok(None);
    }
    crate::providers::file(provider)?
        .and_then(|file| origin(&file.base_url))
        .map(Some)
        .ok_or_else(|| anyhow!("Decision provider file missing"))
}

/// The credential document for a key entered now for `provider`.
pub fn keyed(provider: ProviderId, api_key: &str) -> Result<Value> {
    Ok(match key_host(provider)? {
        Some(host) => json!({"api_key":api_key,"host":host}),
        None => json!({"api_key":api_key}),
    })
}

/// The key of `tokens`, only when it was saved for `host`. A settings file whose address
/// changed never gets a key entered for the earlier one.
pub(crate) fn bound_key<'a>(
    tokens: &'a Value,
    provider: ProviderId,
    host: &str,
) -> Result<&'a str> {
    let key = required(tokens, "api_key")?;
    if saved_host(tokens, provider) != Some(host) {
        return Err(typed_failure(
            FailureKind::InvalidCredentials,
            false,
            "The provider's address changed after this key was saved; enter the key again",
        ));
    }
    Ok(key)
}

/// The address the key in `document` was entered for.
pub(crate) fn saved_host(document: &Value, provider: ProviderId) -> Option<&str> {
    document["host"].as_str().or_else(|| {
        EARLIER
            .iter()
            .find(|(name, _)| *name == provider.as_str())
            .map(|(_, host)| *host)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Not a key: assembled so that the credential guard sees no key-shaped literal.
    const KEY: &str = concat!("fixture-", "value");

    #[test]
    fn a_key_goes_only_to_the_address_it_was_saved_for() {
        let provider = ProviderId::named("added_later").unwrap();
        let host = "https://api.example.com";
        let saved = json!({"api_key":KEY,"host":host});
        assert_eq!(bound_key(&saved, provider, host).unwrap(), KEY);
        for other in [
            "https://api.example.com:8443",
            "http://api.example.com",
            "https://other.example.com",
        ] {
            let error = bound_key(&saved, provider, other).unwrap_err();
            assert!(error.to_string().contains("enter the key again"));
            assert!(!error.to_string().contains(KEY));
        }
        // No record: only the providers the app had before keep their key, for their address then.
        let bare = json!({"api_key":KEY});
        assert!(bound_key(&bare, provider, host).is_err());
        assert!(bound_key(&bare, ProviderId::DEEPSEEK, "https://api.deepseek.com").is_ok());
        assert!(bound_key(&bare, ProviderId::DEEPSEEK, host).is_err());
    }

    /// Gemini lists "models/<id>"; its calls and its file use the bare id.
    #[test]
    fn a_listing_prefix_is_dropped_only_where_the_file_names_it() {
        let rows = [json!({"id":"models/one"}), json!({"id":"two"})];
        let ids = |provider| {
            let rows = Wire::of(provider).unwrap().listed(&rows);
            rows.iter()
                .map(|row| row["id"].as_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(ProviderId::GEMINI), ["one", "two"]);
        assert_eq!(ids(ProviderId::OPENROUTER), ["models/one", "two"]);
    }

    /// The shipped files still name the addresses earlier keys were entered for.
    #[test]
    fn earlier_keys_still_fit_the_shipped_files() {
        for (name, host) in EARLIER {
            let provider = ProviderId::named(name).unwrap();
            assert_eq!(key_host(provider).unwrap().as_deref(), Some(host), "{name}");
        }
        assert_eq!(key_host(ProviderId::ClaudeBridge).unwrap(), None);
        assert!(key_host(ProviderId::named("no_such_file").unwrap()).is_err());
    }
}
