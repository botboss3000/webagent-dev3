//! Provider and model catalogs: one `config/models/providers/<provider>.json` file per
//! provider. They are live files (listed in `live-files.json`), never
//! compiled in: every lookup reads the checkout, so the next request or model call
//! sees an edit. Limits, effort levels and image input a provider or bridge reports, then
//! the public catalog's (`crate::facts`), win over a file's, so the files only fill gaps.
use crate::provider::ProviderId;
use anyhow::{anyhow, bail, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// The full reasoning-effort scale, lowest first. Files may use any subset.
pub const EFFORTS: [&str; 7] = ["none", "minimal", "low", "medium", "high", "xhigh", "max"];
const FILE_LIMIT: u64 = 64 * 1024;
/// Context assumed for a model no source gives a limit for.
pub const UNKNOWN_CONTEXT: u64 = 200_000;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Model {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub input: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output: Option<u64>,
    /// The largest request the provider accepts, when it publishes one below the context
    /// limit (models.dev `limit.input`); compaction keeps every request within it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_input: Option<u64>,
    /// This row's limits correct wrong live ones, so they win; otherwise they only fill gaps.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub corrects_limits: bool,
    /// Absent inherits the provider scale; an empty list means no effort control.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub efforts: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_effort: Option<String>,
    /// Serialized request bytes per provider token, measured for this model. Compaction
    /// uses it until a call in the run reports real usage; absent uses the app default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub characters_per_token: Option<f64>,
    /// How long the provider keeps this model's prompt cache, in minutes; absent uses the
    /// provider's value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_timeout_minutes: Option<u64>,
    /// Usable on the harness's or provider's free plan (with its usage limits); the model
    /// picker labels it "limited free usage".
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub free: bool,
}

/// The request format a configured provider speaks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApiStyle {
    /// OpenAI chat completions, at `<base_url>/chat/completions`.
    Openai,
    /// Claude Messages, at `<base_url>/messages`.
    Anthropic,
}

/// How a configured provider takes an effort level.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EffortStyle {
    /// `"reasoning_effort": "high"`.
    ReasoningEffort,
    /// `"reasoning": {"effort": "high"}`.
    Reasoning,
    /// As `ReasoningEffort`, but "none" is sent as `"thinking": {"type": "disabled"}`.
    ThinkingOff,
    /// `"output_config": {"effort": "high"}`, for the Claude format only.
    OutputConfig,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Provider {
    pub provider: ProviderId,
    pub name: String,
    pub base_url: String,
    /// Required for a provider without its own code ([`ProviderId::Configured`]), as every
    /// field down to `private_network` is meant only for those.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_style: Option<ApiStyle>,
    /// The provider's name in models.dev, where missing limits and effort levels come from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub models_dev: Option<String>,
    /// Absent: the provider takes no effort level, so none is offered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort_style: Option<EffortStyle>,
    /// The reply limit is sent as `max_completion_tokens` instead of `max_tokens`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub max_completion_tokens: bool,
    /// The provider needs its own `reasoning_content` back with the history.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reasoning_replay: bool,
    /// What the provider's model listing puts before each id its calls take.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listing_prefix: Option<String>,
    /// Allow an address on the private network, also over plain HTTP.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub private_network: bool,
    /// `false`: Claude-style calls leave out the request for adaptive thinking.
    #[serde(default = "yes", skip_serializing_if = "Clone::clone")]
    pub adaptive_thinking: bool,
    /// `false`: not offered for new models; models already saved keep working.
    #[serde(default = "yes", skip_serializing_if = "Clone::clone")]
    pub listed: bool,
    /// Scale for models this file does not list (for example a newly released model).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub efforts: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_effort: Option<String>,
    /// How long the provider keeps a prompt cache, in minutes; absent uses
    /// `DEFAULT_CACHE_TIMEOUT_MINUTES`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_timeout_minutes: Option<u64>,
    /// Serialized request bytes per provider token for models without their own value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub characters_per_token: Option<f64>,
    #[serde(default)]
    pub models: Vec<Model>,
    /// Why this provider's file can't be used; set only on the row that stands in for it.
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// No test of it ever passed ([`crate::provider_test::untested`]); set only on `load_all` rows.
    #[serde(skip_deserializing, skip_serializing_if = "std::ops::Not::not")]
    pub untested: bool,
}

fn yes() -> bool {
    true
}

impl Model {
    /// One row of the provider discovery listing for this model.
    fn discovery_row(&self) -> Value {
        let name = self.name.clone().unwrap_or_else(|| self.id.clone());
        json!({"id":self.id,"name":name,"display_name":name,"text_capable":true,
            "decision_capable":false,"vision_capable":self.input.iter().any(|i| i == "image"),
            "image_capable":false,"voice_capable":false,"video_capable":false,"free":self.free})
    }
}

/// Discovery rows for a bridge provider: the ids its paired clients report, with the provider
/// file's metadata where the model is listed, or the provider file's models when none are
/// reported (an older client or no client yet). Unknown reported ids still get a basic row.
pub fn bridge_models(provider: ProviderId, reported: &[String]) -> Result<Vec<Value>> {
    if !provider.is_bridge() {
        bail!("Not a bridge provider");
    }
    let file = file(provider)?.ok_or_else(|| anyhow!("Bridge provider file missing"))?;
    if reported.is_empty() {
        return Ok(file.models.iter().map(Model::discovery_row).collect());
    }
    let facts = crate::facts::reported(provider);
    Ok(reported
        .iter()
        .map(|id| {
            file.resolve(id, &facts)
                .as_ref()
                .map(Model::discovery_row)
                .unwrap_or_else(|| {
                    json!({"id":id,"name":id,"display_name":id,"text_capable":true,
                        "decision_capable":false,"vision_capable":false,"image_capable":false,
                        "voice_capable":false,"video_capable":false,"free":false})
                })
        })
        .collect())
}

/// Supported effort levels for one model, lowest first, and the provider's own default.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Efforts {
    pub levels: Vec<String>,
    pub default: Option<String>,
}

/// `margin` percent less than `tokens`.
fn less_margin(tokens: u64, margin: u64) -> u64 {
    (tokens / 100) * (100 - margin) + (tokens % 100) * (100 - margin) / 100
}

/// The sources of a model's limits, first choice first, each with its name.
fn limit_order<'a>(
    row: Option<&'a Model>,
    reported: Option<&'a Model>,
    public: Option<&'a Model>,
) -> [(Option<&'a Model>, &'static str); 3] {
    let (reported, public, row) = ((reported, "reported"), (public, "public"), (row, "file"));
    if row.0.is_some_and(|row| row.corrects_limits) {
        [row, reported, public]
    } else {
        [reported, public, row]
    }
}

/// The first context limit a source gives, before any margin, and that source's name.
fn full_context(
    row: Option<&Model>,
    reported: Option<&Model>,
    public: Option<&Model>,
) -> Option<(u64, &'static str)> {
    limit_order(row, reported, public)
        .into_iter()
        .find_map(|(model, source)| Some((model?.context?, source)))
}

/// `tokens` less the bridge margin when `provider` is a bridge.
fn usable(provider: ProviderId, tokens: u64) -> u64 {
    if provider.is_bridge() {
        let margin = crate::settings::Settings::live()
            .harness_bridge
            .context_margin_percent;
        less_margin(tokens, margin)
    } else {
        tokens
    }
}

/// One model's facts from every source: what the provider or bridge `reported`, then the
/// `public` catalog, then the provider file's `row`; names, measured values and limits the row
/// says it corrects come from the file first. None when no source knows the model.
fn merged(
    provider: &Provider,
    row: Option<&Model>,
    reported: Option<&Model>,
    public: Option<&Model>,
) -> Option<Model> {
    let id = row.or(reported).or(public)?.id.clone();
    let live = [reported, public];
    let first = |pick: fn(&Model) -> Option<u64>| {
        limit_order(row, reported, public)
            .into_iter()
            .find_map(|(model, _)| pick(model?))
    };
    // Only a provider whose file shows effort control passes a level on to the model.
    let controlled = provider.effort_style.is_some() || provider.lists_efforts();
    let live_efforts = controlled
        .then(|| {
            live.into_iter()
                .flatten()
                .find_map(|model| model.efforts.clone().map(|levels| (levels, model)))
        })
        .flatten();
    let (efforts, default_effort) = match (row.and_then(|row| row.efforts.clone()), live_efforts) {
        (Some(levels), _) => (Some(levels), row.and_then(|row| row.default_effort.clone())),
        (None, Some((levels, model))) => {
            let default = provider
                .default_effort
                .clone()
                .filter(|level| levels.contains(level))
                .or_else(|| model.default_effort.clone());
            (Some(levels), default)
        }
        (None, None) => (None, None),
    };
    Some(Model {
        name: [row, reported, public]
            .into_iter()
            .flatten()
            .find_map(|model| model.name.clone()),
        input: [reported, row, public]
            .into_iter()
            .flatten()
            .map(|model| model.input.clone())
            .find(|input| !input.is_empty())
            .unwrap_or_default(),
        context: full_context(row, reported, public)
            .map(|(tokens, _)| usable(provider.provider, tokens)),
        max_output: first(|model| model.max_output),
        max_input: first(|model| model.max_input).map(|tokens| usable(provider.provider, tokens)),
        corrects_limits: row.is_some_and(|row| row.corrects_limits),
        efforts,
        default_effort,
        characters_per_token: row
            .and_then(|row| row.characters_per_token)
            .or(provider.characters_per_token),
        cache_timeout_minutes: row.and_then(|row| row.cache_timeout_minutes),
        free: [row, reported]
            .into_iter()
            .flatten()
            .any(|model| model.free),
        id,
    })
}

impl Provider {
    fn lists_efforts(&self) -> bool {
        !self.efforts.is_empty() || self.models.iter().any(|model| model.efforts.is_some())
    }
    /// The row that stands in for a file that can't be read, so the others stay usable.
    fn broken(provider: ProviderId, error: String) -> Self {
        Self {
            provider,
            name: provider.as_str().to_owned(),
            base_url: String::new(),
            api_style: None,
            models_dev: None,
            effort_style: None,
            max_completion_tokens: false,
            reasoning_replay: false,
            listing_prefix: None,
            private_network: false,
            adaptive_thinking: true,
            listed: true,
            efforts: Vec::new(),
            default_effort: None,
            cache_timeout_minutes: None,
            characters_per_token: None,
            models: Vec::new(),
            error: Some(error),
            untested: false,
        }
    }
    /// What a file would say about a provider one person describes themselves: nothing is known
    /// of it but its address and format, so nothing optional is sent.
    pub(crate) fn custom(base_url: &str, api_style: ApiStyle) -> Self {
        Self {
            name: "Custom".into(),
            base_url: base_url.to_owned(),
            api_style: Some(api_style),
            adaptive_thinking: false,
            error: None,
            ..Self::broken(ProviderId::CUSTOM, String::new())
        }
    }
    /// The address and request format of a provider described by its file alone.
    fn validate_format(&self) -> Result<()> {
        if !self.provider.is_configured() {
            if self.api_style.is_some()
                || self.models_dev.is_some()
                || self.effort_style.is_some()
                || self.max_completion_tokens
                || self.reasoning_replay
                || self.listing_prefix.is_some()
                || self.private_network
                || !self.adaptive_thinking
            {
                bail!("The app's own code sets this provider's request format");
            }
            return Ok(());
        }
        let id = self.provider.as_str();
        if id.ends_with("_bridge") || RESERVED.contains(&id) {
            bail!("The app uses this provider name itself");
        }
        if !address(&self.base_url, self.private_network) {
            bail!(
                "base_url must be a public HTTPS address without a trailing slash; \
                 \"private_network\": true allows one on the private network"
            );
        }
        let style = self
            .api_style
            .ok_or_else(|| anyhow!("api_style must be openai or anthropic"))?;
        if self.effort_style.is_none() && self.lists_efforts() {
            bail!("Effort levels need an effort_style");
        }
        if self.effort_style.is_some_and(|effort| {
            (effort == EffortStyle::OutputConfig) != (style == ApiStyle::Anthropic)
        }) {
            bail!("This effort_style does not belong to this api_style");
        }
        if !self.adaptive_thinking && style != ApiStyle::Anthropic {
            bail!("adaptive_thinking belongs to the anthropic api_style");
        }
        let name = |text: &String| {
            !text.is_empty() && text.len() <= 80 && text.bytes().all(|b| b.is_ascii_graphic())
        };
        if !self.models_dev.iter().chain(&self.listing_prefix).all(name) {
            bail!("Invalid models_dev or listing_prefix");
        }
        Ok(())
    }
    /// One model's facts from this file and the live sources; `facts` are `facts::reported`.
    fn resolve(&self, model: &str, facts: &[Model]) -> Option<Model> {
        let find = |rows: &[Model]| rows.iter().find(|row| row.id == model).cloned();
        merged(
            self,
            find(&self.models).as_ref(),
            find(facts).as_ref(),
            crate::facts::public(self.provider, model).as_ref(),
        )
    }
    /// This file with live facts in its rows, plus a row per reported model it does not list.
    fn enriched(mut self) -> Self {
        let facts = crate::facts::reported(self.provider);
        let mut ids: Vec<String> = self.models.iter().map(|row| row.id.clone()).collect();
        for row in &facts {
            if !self.models.iter().any(|known| known.id == row.id) {
                ids.push(row.id.clone());
            }
        }
        self.models = ids
            .iter()
            .filter_map(|id| self.resolve(id, &facts))
            .collect();
        self
    }
    pub fn efforts(&self, model: &str) -> Efforts {
        let listed = self.models.iter().find(|row| row.id == model);
        match listed.and_then(|row| row.efforts.clone()) {
            Some(levels) => Efforts {
                levels,
                default: listed.and_then(|row| row.default_effort.clone()),
            },
            None => Efforts {
                levels: self.efforts.clone(),
                default: self.default_effort.clone(),
            },
        }
    }
    fn validate(&self, id: &str) -> Result<()> {
        if self.provider.as_str() != id {
            bail!("Provider file name does not match its provider");
        }
        if self.name.trim().is_empty() || self.name.len() > 80 || self.base_url.len() > 200 {
            bail!("Invalid provider name or base URL");
        }
        self.validate_format()?;
        scale(&self.efforts, self.default_effort.as_deref())?;
        if self
            .characters_per_token
            .is_some_and(|ratio| !(1.0..=16.0).contains(&ratio))
        {
            bail!("Characters per token must be 1 to 16");
        }
        let mut seen = std::collections::BTreeSet::new();
        for model in &self.models {
            if !crate::valid_model(&model.id) || !seen.insert(&model.id) {
                bail!("Invalid or duplicate model {}", model.id);
            }
            if model
                .name
                .as_ref()
                .is_some_and(|name| name.trim().is_empty() || name.len() > 120)
            {
                bail!("Invalid name for model {}", model.id);
            }
            if model
                .characters_per_token
                .is_some_and(|ratio| !(1.0..=16.0).contains(&ratio))
            {
                bail!(
                    "Characters per token for model {} must be 1 to 16",
                    model.id
                );
            }
            match &model.efforts {
                Some(levels) => scale(levels, model.default_effort.as_deref())?,
                None if model.default_effort.is_some() => {
                    bail!("Model {} sets a default without efforts", model.id)
                }
                None => {}
            }
        }
        Ok(())
    }
}

/// Names the app gives a meaning of its own beside the providers.
const RESERVED: [&str; 3] = ["custom", "my_models", "webagent_catalog"];

/// Whether `base` can be called: a public HTTPS address, or with `private` any address.
pub(crate) fn address(base: &str, private: bool) -> bool {
    let Ok(url) = reqwest::Url::parse(base) else {
        return false;
    };
    let plain = url.query().is_none()
        && url.fragment().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && !base.ends_with('/');
    let allowed = if private {
        matches!(url.scheme(), "http" | "https") && url.host_str().is_some()
    } else {
        crate::api::credentials::public_https(base)
    };
    plain && allowed
}

/// Levels must be known, unique and ordered; a default must be one of them.
fn scale(levels: &[String], default: Option<&str>) -> Result<()> {
    let ranks: Vec<usize> = levels
        .iter()
        .map(|level| {
            EFFORTS
                .iter()
                .position(|known| known == level)
                .ok_or_else(|| anyhow!("Unknown effort level {level}"))
        })
        .collect::<Result<_>>()?;
    if ranks.windows(2).any(|pair| pair[0] >= pair[1]) {
        bail!("Effort levels must be unique and ordered lowest first");
    }
    if default.is_some_and(|default| !levels.iter().any(|level| level == default)) {
        bail!("Default effort is not one of the listed levels");
    }
    Ok(())
}

/// The provider files' folder, relative to the checkout.
pub const FOLDER: &str = "config/models/providers";

/// Every provider file shares this one schema; the parser checks a file against its own provider.
fn parse(bytes: &[u8]) -> Result<Provider> {
    let provider: Provider = serde_json::from_slice(bytes)?;
    provider.validate(provider.provider.as_str())?;
    Ok(provider)
}

/// A renamed file fails rather than serving a last good copy under the wrong provider.
fn named(provider: Provider, id: &str) -> Result<Provider> {
    if provider.provider.as_str() != id {
        bail!("Invalid provider file {id}: Provider file name does not match its provider");
    }
    Ok(provider)
}

fn read(name: &str, id: &str) -> Result<Provider> {
    let provider =
        webagent_configuration::live::parsed(&format!("{FOLDER}/{name}"), FILE_LIMIT, parse)
            .map_err(|error| anyhow!("Invalid provider file {id}: {error:#}"))?;
    named(provider, id)
}

/// Validate every provider file in `folder` (a release candidate's copy) as `load_all`
/// reads them, so a new provider file needs no new validation code. Returns the count.
pub fn validate_folder(folder: &std::path::Path) -> Result<usize> {
    let mut count = 0;
    for entry in std::fs::read_dir(folder)? {
        let entry = entry?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| anyhow!("Invalid provider file name"))?;
        let Some(id) = name.strip_suffix(".json") else {
            continue;
        };
        if !entry.file_type()?.is_file() {
            continue;
        }
        let provider =
            webagent_configuration::live::parsed_path(&folder.join(&name), FILE_LIMIT, parse)
                .map_err(|error| anyhow!("Invalid provider file {id}: {error:#}"))?;
        named(provider, id)?;
        count += 1;
    }
    Ok(count)
}

/// One provider's file as written, or `None` when the provider has none.
pub(crate) fn file(provider: ProviderId) -> Result<Option<Provider>> {
    let id = provider.as_str();
    let name = format!("{id}.json");
    if !webagent_configuration::live::list(FOLDER)?.contains(&name) {
        return Ok(None);
    }
    read(&name, id).map(Some)
}

/// Discovery rows for the models a provider's file names.
pub(crate) fn file_models(provider: ProviderId) -> Vec<Value> {
    file(provider)
        .ok()
        .flatten()
        .map(|file| file.models.iter().map(Model::discovery_row).collect())
        .unwrap_or_default()
}

/// One provider's file with live facts merged in, or `None` when the provider has none.
pub fn load(provider: ProviderId) -> Result<Option<Provider>> {
    Ok(file(provider)?.map(Provider::enriched))
}

/// The models.dev name of every provider file that gives one.
pub(crate) fn models_dev_names() -> Vec<String> {
    webagent_configuration::live::list(FOLDER)
        .unwrap_or_default()
        .iter()
        .filter_map(|name| read(name, name.strip_suffix(".json")?).ok()?.models_dev)
        .collect()
}

/// Every provider file with live facts merged in, tested providers first, then by name. A
/// file that can't be used gives a row with its `error`, never a failure of the whole list.
pub fn load_all() -> Result<Vec<Provider>> {
    let names = webagent_configuration::live::list(FOLDER)?;
    Ok(rows(&names, read))
}

/// The rows of `load_all` for the files `names`, each read by `read` on its own.
fn rows(names: &[String], read: impl Fn(&str, &str) -> Result<Provider>) -> Vec<Provider> {
    let mut providers = Vec::new();
    for name in names {
        let Some(id) = name.strip_suffix(".json") else {
            continue;
        };
        match read(name, id) {
            Ok(mut provider) => {
                provider.untested = crate::provider_test::untested(&provider);
                providers.push(provider.enriched());
            }
            Err(error) => {
                tracing::warn!("{error:#}");
                if let Some(provider) = ProviderId::named(id) {
                    providers.push(Provider::broken(provider, format!("{error:#}")));
                }
            }
        }
    }
    providers.sort_by(|a, b| {
        let last = |row: &Provider| (row.error.is_some(), row.untested);
        last(a).cmp(&last(b)).then_with(|| a.name.cmp(&b.name))
    });
    providers
}

/// Supported levels for a model; empty when the provider has no file.
pub fn efforts(provider: ProviderId, model: &str) -> Result<Efforts> {
    let Some(mut file) = file(provider)? else {
        return Ok(Efforts::default());
    };
    file.models = file
        .resolve(model, &crate::facts::reported(provider))
        .into_iter()
        .collect();
    Ok(file.efforts(model))
}

/// The model's measured bytes per token from its provider file, if one is set.
pub fn characters_per_token(provider: ProviderId, model: &str) -> Result<Option<f64>> {
    Ok(file(provider)?.and_then(|file| {
        file.models
            .iter()
            .find(|row| row.id == model)
            .and_then(|row| row.characters_per_token)
            .or(file.characters_per_token)
    }))
}

/// The provider's output maximum for a model. `None` (no or unreadable file, or no source
/// gives one) means no cap is sent.
pub fn max_output(provider: ProviderId, model: &str) -> Option<usize> {
    listed(provider, model)?
        .max_output
        .and_then(|n| usize::try_from(n).ok())
}

/// The largest request a model accepts, less the bridge margin, when a source publishes one.
pub fn max_input(provider: ProviderId, model: &str) -> Option<usize> {
    listed(provider, model)?
        .max_input
        .and_then(|n| usize::try_from(n).ok())
}

/// Prompt cache lifetime used when neither the provider nor the model file sets one.
pub const DEFAULT_CACHE_TIMEOUT_MINUTES: u64 = 60;

/// How long the provider keeps a model's prompt cache, in minutes: the model's value, else
/// the provider's, else `DEFAULT_CACHE_TIMEOUT_MINUTES`. After that much idle time the next
/// call reorders the context, since nothing is left to reuse.
pub fn cache_timeout_minutes(provider: ProviderId, model: &str) -> u64 {
    let file = file(provider).ok().flatten();
    file.as_ref()
        .and_then(|file| file.models.iter().find(|row| row.id == model))
        .and_then(|row| row.cache_timeout_minutes)
        .or_else(|| file.as_ref().and_then(|file| file.cache_timeout_minutes))
        .unwrap_or(DEFAULT_CACHE_TIMEOUT_MINUTES)
}

/// A model's automatic context limit and where it comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ContextLimit {
    /// The limit used unless someone sets a ceiling: `full` less the bridge margin.
    pub tokens: usize,
    /// The limit before the margin; `None` when no source gives one.
    pub full: Option<usize>,
    /// `reported` (provider or bridge), `public` (models.dev), `file` or `unknown`.
    pub source: &'static str,
}

impl ContextLimit {
    const UNKNOWN: Self = Self {
        tokens: UNKNOWN_CONTEXT as usize,
        full: None,
        source: "unknown",
    };
}

/// The context limit (input plus output) for a model; `UNKNOWN_CONTEXT` when no source gives
/// one, `None` for a provider without a file.
pub fn context_limit(provider: ProviderId, model: &str) -> Option<ContextLimit> {
    if provider == ProviderId::CUSTOM {
        return Some(ContextLimit::UNKNOWN);
    }
    let file = file(provider).ok().flatten()?;
    let facts = crate::facts::reported(provider);
    let find = |rows: &[Model]| rows.iter().find(|row| row.id == model).cloned();
    let found = full_context(
        find(&file.models).as_ref(),
        find(&facts).as_ref(),
        crate::facts::public(provider, model).as_ref(),
    );
    Some(match found {
        Some((full, source)) => ContextLimit {
            tokens: usize::try_from(usable(provider, full)).ok()?,
            full: Some(usize::try_from(full).ok()?),
            source,
        },
        None => ContextLimit::UNKNOWN,
    })
}

/// The automatic context limit alone (see [`context_limit`]).
pub fn context(provider: ProviderId, model: &str) -> Option<usize> {
    context_limit(provider, model).map(|limit| limit.tokens)
}

fn listed(provider: ProviderId, model: &str) -> Option<Model> {
    file(provider)
        .ok()
        .flatten()?
        .resolve(model, &crate::facts::reported(provider))
}

/// Keep a requested level only if the model currently supports it, so an edited
/// file degrades a saved preference to the provider default instead of failing a call.
pub fn supported(provider: ProviderId, model: &str, effort: Option<&str>) -> Option<String> {
    let effort = effort?;
    efforts(provider, model)
        .ok()?
        .levels
        .into_iter()
        .find(|level| level == effort)
}

#[cfg(test)]
mod tests {
    use super::*;
    /// A provider file with fixed values: the shipped files are live, so no test depends on
    /// a value they hold.
    fn fixed(id: &str, efforts: &[&str], models: Value) -> Provider {
        let mut file = json!({"provider":id,"name":"Fixed","base_url":"",
            "efforts":efforts,"models":models});
        if ProviderId::named(id).unwrap().is_configured() {
            file["base_url"] = json!("https://api.example.com/v1");
            file["api_style"] = json!("openai");
        }
        parse(&serde_json::to_vec(&file).unwrap()).unwrap()
    }
    #[test]
    fn shipped_files_load_and_resolve_model_and_provider_scales() {
        let all = load_all().unwrap();
        assert!(!all.is_empty());
        assert!(all.iter().all(|file| file.error.is_none()));
        // Tested providers come first.
        assert!(all.windows(2).all(|p| p[0].untested <= p[1].untested));
        let mut scaled = fixed(
            "openai_subscription",
            &["low", "medium"],
            json!([{"id":"listed","efforts":["none","high"],"default_effort":"high"}]),
        );
        scaled.default_effort = Some("medium".into());
        let listed = scaled.efforts("listed");
        assert_eq!(listed.levels, ["none", "high"]);
        assert_eq!(listed.default.as_deref(), Some("high"));
        // A model missing from the file uses the provider scale.
        let unlisted = scaled.efforts("future-model");
        assert_eq!(unlisted.levels, ["low", "medium"]);
        assert_eq!(unlisted.default.as_deref(), Some("medium"));
        assert!(fixed("openrouter", &[], json!([]))
            .efforts("any")
            .levels
            .is_empty());
        // The lookups by provider give what the live file says, whatever it says.
        let deepseek = file(ProviderId::DEEPSEEK).unwrap().unwrap();
        for row in &deepseek.models {
            let own = efforts(ProviderId::DEEPSEEK, &row.id).unwrap();
            assert_eq!(own, deepseek.efforts(&row.id));
            for level in EFFORTS {
                assert_eq!(
                    supported(ProviderId::DEEPSEEK, &row.id, Some(level)).is_some(),
                    own.levels.iter().any(|known| known == level),
                    "{} {level}",
                    row.id
                );
            }
            assert_eq!(supported(ProviderId::DEEPSEEK, &row.id, None), None);
        }
    }
    #[test]
    fn catalog_maximums_come_only_from_listed_models() {
        // Each listed model, with or without an output maximum, gives what its live file says.
        for provider in [ProviderId::DEEPSEEK, ProviderId::OpenaiSubscription] {
            for row in load(provider).unwrap().unwrap().models {
                assert_eq!(
                    max_output(provider, &row.id),
                    row.max_output.and_then(|n| usize::try_from(n).ok()),
                    "{}",
                    row.id
                );
                assert_eq!(
                    context(provider, &row.id),
                    usize::try_from(row.context.unwrap_or(UNKNOWN_CONTEXT)).ok(),
                    "{}",
                    row.id
                );
            }
        }
        assert_eq!(max_output(ProviderId::DEEPSEEK, "unlisted-model"), None);
        assert_eq!(max_output(ProviderId::OPENROUTER, "any"), None);
        // No source knows it: the cautious default, never the caller's own guess.
        assert_eq!(context(ProviderId::OPENROUTER, "any"), Some(200_000));
    }
    #[test]
    fn live_facts_win_over_the_file_and_bridges_keep_a_margin() {
        let model = |value: Value| crate::facts::model(&value).unwrap();
        let mut codex = fixed("codex_bridge", &["low", "medium", "high"], json!([]));
        codex.default_effort = Some("medium".into());
        let mut row = model(json!({"id":"m","name":"File","input":["text"],"context":256_000}));
        row.characters_per_token = Some(2.2);
        let reported = model(json!({"id":"m","name":"Harness","input":["text","image"],
            "context":500_000,"efforts":["low","medium"],"default_effort":"low"}));
        let public = model(json!({"id":"m","context":1_050_000,"max_output":128_000}));
        let all = merged(&codex, Some(&row), Some(&reported), Some(&public)).unwrap();
        // The margin is a live setting.
        let margin = crate::settings::Settings::live()
            .harness_bridge
            .context_margin_percent;
        assert_eq!(all.context, Some(less_margin(500_000, margin)));
        assert_eq!(all.max_output, Some(128_000));
        assert_eq!(all.name.as_deref(), Some("File"));
        assert_eq!(all.input, ["text", "image"]);
        assert_eq!(all.characters_per_token, Some(2.2));
        assert_eq!(all.efforts.unwrap(), ["low", "medium"]);
        assert_eq!(all.default_effort.as_deref(), Some("medium"));
        let gap = merged(&codex, Some(&row), None, None).unwrap();
        assert_eq!(gap.context, Some(less_margin(256_000, margin)));
        assert!(merged(&codex, None, None, None).is_none());
        // An API provider keeps the full limit; one without effort control offers no levels.
        let router = fixed("openrouter", &[], json!([]));
        let api = merged(&router, None, Some(&reported), None).unwrap();
        assert_eq!(api.context, Some(500_000));
        assert_eq!(api.efforts, None);
        assert_eq!(less_margin(1_048_576, 10), 943_718);
    }
    #[test]
    fn a_file_row_marked_as_a_correction_wins_over_live_limits() {
        let model = |value: Value| crate::facts::model(&value).unwrap();
        let router = fixed("openrouter", &[], json!([]));
        let live = model(json!({"id":"m","context":500_000,"max_output":64_000,
            "max_input":400_000}));
        let mut row = model(json!({"id":"m","context":200_000,"max_output":8_000}));
        let limits = |row: &Model| {
            let all = merged(&router, Some(row), Some(&live), Some(&live)).unwrap();
            let context = full_context(Some(row), Some(&live), Some(&live));
            (all.context, all.max_output, all.max_input, context)
        };
        assert_eq!(
            limits(&row),
            (
                Some(500_000),
                Some(64_000),
                Some(400_000),
                Some((500_000, "reported"))
            )
        );
        row.corrects_limits = true;
        // A limit the row leaves out still comes from the live sources.
        assert_eq!(
            limits(&row),
            (
                Some(200_000),
                Some(8_000),
                Some(400_000),
                Some((200_000, "file"))
            )
        );
    }
    #[test]
    fn a_published_input_limit_is_kept_and_bridges_take_their_margin_off_it() {
        let model = |value: Value| crate::facts::model(&value).unwrap();
        let public =
            model(json!({"id":"m","context":400_000,"max_input":272_000,"max_output":128_000}));
        let claude = fixed("claude_bridge", &[], json!([]));
        let margin = crate::settings::Settings::live()
            .harness_bridge
            .context_margin_percent;
        let bridge = merged(&claude, None, None, Some(&public)).unwrap();
        assert_eq!(bridge.max_input, Some(less_margin(272_000, margin)));
        let router = fixed("openrouter", &[], json!([]));
        let api = merged(&router, None, None, Some(&public)).unwrap();
        assert_eq!(api.max_input, Some(272_000));
        // A model with no published input limit has none.
        let open = model(json!({"id":"m","context":400_000}));
        assert_eq!(
            merged(&router, None, None, Some(&open)).unwrap().max_input,
            None
        );
    }
    #[test]
    fn candidate_folder_validates_every_file_with_the_one_schema() {
        let folder = tempfile::tempdir().unwrap();
        let shipped = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../config/models/providers");
        for name in ["deepseek.json", "openrouter.json"] {
            std::fs::copy(shipped.join(name), folder.path().join(name)).unwrap();
        }
        std::fs::write(folder.path().join("README.md"), "not a provider").unwrap();
        assert_eq!(validate_folder(folder.path()).unwrap(), 2);
        std::fs::copy(
            shipped.join("deepseek.json"),
            folder.path().join("openrouter.json"),
        )
        .unwrap();
        assert!(validate_folder(folder.path()).is_err());
        std::fs::write(folder.path().join("openrouter.json"), "{").unwrap();
        assert!(validate_folder(folder.path()).is_err());
    }
    #[test]
    fn bridge_discovery_uses_reported_models_with_file_metadata() {
        let curated = load(ProviderId::OpencodeBridge).unwrap().unwrap();
        let fallback = bridge_models(ProviderId::OpencodeBridge, &[]).unwrap();
        assert_eq!(fallback.len(), curated.models.len());
        let listed = curated.models.first().unwrap();
        let reported = vec![listed.id.clone(), "vendor/unlisted-model".to_owned()];
        let rows = bridge_models(ProviderId::OpencodeBridge, &reported).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["id"], listed.id);
        assert_eq!(rows[0]["name"], *listed.name.as_ref().unwrap_or(&listed.id));
        assert_eq!(
            rows[0]["vision_capable"],
            listed.input.iter().any(|input| input == "image")
        );
        assert_eq!(rows[0]["free"], listed.free);
        assert_eq!(rows[1]["id"], "vendor/unlisted-model");
        assert_eq!(rows[1]["display_name"], "vendor/unlisted-model");
        assert_eq!(rows[1]["text_capable"], true);
        assert_eq!(rows[1]["vision_capable"], false);
        assert_eq!(rows[1]["free"], false);
        assert!(bridge_models(ProviderId::DEEPSEEK, &reported).is_err());
    }
    #[test]
    fn invalid_files_are_rejected() {
        let parse = |text: &str| {
            serde_json::from_str::<Provider>(text)
                .map_err(anyhow::Error::from)
                .and_then(|p| p.validate("deepseek").map(|_| p))
        };
        let base = |extra: &str| {
            format!(
                r#"{{"provider":"deepseek","name":"DeepSeek","base_url":"https://api.example.com/v1","api_style":"openai","effort_style":"reasoning_effort","models":[{extra}]}}"#
            )
        };
        assert!(parse(&base(
            r#"{"id":"m","efforts":["low","high"],"default_effort":"high"}"#
        ))
        .is_ok());
        assert!(parse(&base(r#"{"id":"m","efforts":["high","low"]}"#)).is_err());
        assert!(parse(&base(r#"{"id":"m","efforts":["turbo"]}"#)).is_err());
        assert!(parse(&base(
            r#"{"id":"m","efforts":["low"],"default_effort":"high"}"#
        ))
        .is_err());
        assert!(parse(&base(r#"{"id":"m","default_effort":"high"}"#)).is_err());
        assert!(parse(&base(r#"{"id":"m"},{"id":"m"}"#)).is_err());
        assert!(parse(&base(r#"{"id":"m","unknown":1}"#)).is_err());
        assert!(parse(&base(r#"{"id":"m","characters_per_token":2.5}"#)).is_ok());
        assert!(parse(&base(r#"{"id":"m","characters_per_token":0.5}"#)).is_err());
        assert!(parse(&base(r#"{"id":"m","characters_per_token":17}"#)).is_err());
        assert!(parse(&base("").replace("deepseek\",\"name", "openrouter\",\"name")).is_err());
    }
    #[test]
    fn a_new_file_alone_describes_a_provider_within_the_rules() {
        let file = |id: &str, extra: Value| {
            let mut file = json!({"provider":id,"name":"New",
                "base_url":"https://api.example.com/v1","api_style":"openai"});
            file.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            parse(&serde_json::to_vec(&file).unwrap())
        };
        let none = json!({});
        assert!(file("added_later", none.clone()).is_ok());
        assert!(file("claude_messages", json!({"api_style":"anthropic"})).is_ok());
        for id in [
            "new_bridge",
            "custom",
            "my_models",
            "claude_bridge",
            "typesafe",
        ] {
            assert!(file(id, none.clone()).is_err(), "{id}");
        }
        for bad in [
            json!({"api_style":null}),
            json!({"api_style":"other"}),
            json!({"efforts":["low"]}),
            json!({"effort_style":"output_config"}),
            json!({"api_style":"anthropic","effort_style":"reasoning"}),
            json!({"base_url":""}),
            json!({"base_url":"https://api.example.com/v1/"}),
            json!({"base_url":"https://api.example.com/v1?key=x"}),
            json!({"base_url":"http://api.example.com/v1"}),
            json!({"base_url":"https://10.0.0.1/v1"}),
            json!({"error":"x"}),
            json!({"untested":false}),
            json!({"adaptive_thinking":false}),
        ] {
            assert!(file("added_later", bad.clone()).is_err(), "{bad}");
        }
        let private = json!({"base_url":"http://10.0.0.1:8000/v1","private_network":true});
        assert!(file("added_later", private).is_ok());
    }
    #[test]
    fn a_broken_file_gives_a_disabled_row_with_its_reason() {
        let names = ["broken_one.json", "good_one.json", "README.md"].map(str::to_owned);
        let all = rows(&names, |_, id| {
            if id == "broken_one" {
                bail!("why");
            }
            Ok(fixed(id, &[], json!([])))
        });
        assert_eq!(all.len(), 2);
        assert!(all[0].provider.as_str() == "good_one" && all[0].error.is_none());
        assert!(all[1].models.is_empty());
        assert_eq!(serde_json::to_value(&all[1]).unwrap()["error"], "why");
        assert!(serde_json::to_value(fixed("deepseek", &[], json!([])))
            .unwrap()
            .get("error")
            .is_none());
    }
}
