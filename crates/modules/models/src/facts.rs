//! Live model facts (limits, effort levels, image input) saved under `state/model-facts`:
//! `reported-<provider>.json` holds what a provider or an administrator's bridge said about
//! its own models, `public.json` the models.dev catalog. `crate::providers` merges both over
//! the provider files, so a new model gets its limits without a hand edit and a chat never
//! waits for an outside site.
use crate::provider::ProviderId;
use crate::providers::{Model, EFFORTS};
use anyhow::Result;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const FOLDER: &str = "model-facts";
const FILE_LIMIT: u64 = 4 * 1024 * 1024;
/// Most models kept per provider.
const MAX_MODELS: usize = 1024;
/// A saved public catalog older than this is fetched again.
const PUBLIC_MAX_AGE: std::time::Duration = std::time::Duration::from_secs(6 * 3600);
/// Limits outside this range are treated as not reported.
const TOKENS: std::ops::RangeInclusive<u64> = 1_024..=10_000_000;
/// The models.dev providers the bridges' models are looked up in; a provider file names its own.
const PUBLIC: [&str; 7] = [
    "anthropic",
    "github-copilot",
    "google",
    "openai",
    "opencode",
    "opencode-go",
    "xai",
];

type Catalog = BTreeMap<String, Vec<Model>>;

fn provider_name(provider: ProviderId) -> String {
    provider.as_str().to_owned()
}

fn saved(name: &str) -> Arc<Catalog> {
    saved_in(&webagent_configuration::paths::state(), name)
}

/// A missing or unreadable file means nothing is known, never a failed call.
fn saved_in(state: &Path, name: &str) -> Arc<Catalog> {
    let roots: [PathBuf; 1] = [state.to_owned()];
    webagent_configuration::live::parsed_from(
        &roots,
        &format!("{FOLDER}/{name}"),
        FILE_LIMIT,
        |bytes| Ok(Arc::new(serde_json::from_slice(bytes)?)),
    )
    .unwrap_or_default()
}

fn write_in(state: &Path, name: &str, catalog: &Catalog) -> Result<()> {
    let folder = state.join(FOLDER);
    std::fs::create_dir_all(&folder)?;
    let temp = folder.join(format!("{name}.{}.tmp", uuid::Uuid::new_v4()));
    std::fs::write(&temp, serde_json::to_vec(catalog)?)?;
    std::fs::rename(&temp, folder.join(name)).inspect_err(|_| {
        let _ = std::fs::remove_file(&temp);
    })?;
    Ok(())
}

/// What the provider itself, or an administrator's bridge, said about its models.
pub(crate) fn reported(provider: ProviderId) -> Vec<Model> {
    let name = provider_name(provider);
    saved(&format!("reported-{name}.json"))
        .get(&name)
        .cloned()
        .unwrap_or_default()
}

/// Save what a provider or bridge reported. Models it no longer lists keep their last facts.
pub fn save_reported(provider: ProviderId, models: Vec<Model>) -> Result<()> {
    save_reported_in(&webagent_configuration::paths::state(), provider, models)
}

fn save_reported_in(state: &Path, provider: ProviderId, mut models: Vec<Model>) -> Result<()> {
    if models.is_empty() {
        return Ok(());
    }
    let name = provider_name(provider);
    let file = format!("reported-{name}.json");
    let before = saved_in(state, &file)
        .get(&name)
        .cloned()
        .unwrap_or_default();
    // Listing order follows the newest report only for new models, so equal reports from two
    // computers never rewrite the file in turn.
    let mut merged = before.clone();
    for row in &mut merged {
        if let Some(at) = models.iter().position(|model| model.id == row.id) {
            *row = models.swap_remove(at);
        }
    }
    models.sort_by(|a, b| a.id.cmp(&b.id));
    merged.splice(0..0, models);
    merged.truncate(MAX_MODELS);
    if merged == before {
        return Ok(());
    }
    write_in(state, &file, &Catalog::from([(name, merged)]))
}

/// One model row from outside data: the id must be valid, anything else unusable is dropped.
pub fn model(row: &Value) -> Option<Model> {
    let id = row["id"].as_str().filter(|id| crate::valid_model(id))?;
    let tokens = |key: &str| row[key].as_u64().filter(|n| TOKENS.contains(n));
    let listed = |key: &str| -> Vec<&str> {
        row[key]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect()
    };
    let input = listed("input");
    let given = listed("efforts");
    let efforts: Vec<String> = EFFORTS
        .iter()
        .filter(|level| given.contains(level))
        .map(|level| (*level).to_owned())
        .collect();
    let default_effort = row["default_effort"]
        .as_str()
        .filter(|level| efforts.iter().any(|known| known == level))
        .map(str::to_owned);
    Some(Model {
        id: id.to_owned(),
        name: row["name"]
            .as_str()
            .map(str::trim)
            .filter(|name| {
                !name.is_empty() && name.len() <= 120 && !name.chars().any(char::is_control)
            })
            .map(str::to_owned),
        input: ["text", "image"]
            .into_iter()
            .filter(|kind| input.contains(kind))
            .map(str::to_owned)
            .collect(),
        context: tokens("context"),
        max_output: tokens("max_output"),
        max_input: tokens("max_input"),
        corrects_limits: false,
        efforts: (!efforts.is_empty()).then_some(efforts),
        default_effort,
        characters_per_token: None,
        cache_timeout_minutes: None,
        free: row["free"] == true,
    })
}

/// Save the limits a provider's own listing gave (`crate::discovery` rows).
pub(crate) fn save_listing(provider: ProviderId, rows: &[Value]) {
    let models = rows
        .iter()
        .filter(|row| row["context"].is_u64())
        .filter_map(model)
        .collect();
    if let Err(error) = save_reported(provider, models) {
        tracing::warn!("Model facts not saved: {error:#}");
    }
}

/// Save the limits of a ChatGPT account's own model catalog. Its output maximum is not kept:
/// the subscription call takes no output cap.
pub(crate) fn save_subscription(catalog: &Value) {
    let models = catalog["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            let efforts: Vec<&Value> = row["supported_reasoning_levels"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|level| &level["effort"])
                .collect();
            model(&json!({"id":row["slug"],"name":row["display_name"],
                "input":row["input_modalities"],"context":row["context_window"],
                "efforts":efforts,"default_effort":row["default_reasoning_level"]}))
        })
        .collect();
    if let Err(error) = save_reported(ProviderId::OpenaiSubscription, models) {
        tracing::warn!("Model facts not saved: {error:#}");
    }
}

/// The models.dev names the app has a use for now.
fn wanted() -> Vec<String> {
    let mut names = crate::providers::models_dev_names();
    names.extend(PUBLIC.map(str::to_owned));
    names
}

/// The models.dev rows of the `wanted` providers, in this module's shape. A name models.dev does
/// not have gets an empty list, so it is not fetched for again before the catalog is due.
fn public_catalog(models_dev: &Value, wanted: &[String]) -> Catalog {
    wanted
        .iter()
        .map(|name| {
            let models: Vec<Model> = models_dev[name]["models"]
                .as_object()
                .into_iter()
                .flatten()
                .filter_map(|(id, row)| {
                    let efforts = row["reasoning_options"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .find(|option| option["type"] == "effort")
                        .map(|option| option["values"].clone());
                    model(
                        &json!({"id":id,"name":row["name"],"input":row["modalities"]["input"],
                        "context":row["limit"]["context"],"max_output":row["limit"]["output"],
                        "max_input":row["limit"]["input"],"efforts":efforts}),
                    )
                })
                .take(MAX_MODELS)
                .collect();
            (name.clone(), models)
        })
        .collect()
}

/// Whether the saved public catalog is missing, due for another fetch, or older than a provider
/// file that names another part of it.
pub(crate) fn public_due() -> bool {
    let known = saved("public.json");
    if wanted().iter().any(|name| !known.contains_key(name)) {
        return true;
    }
    std::fs::metadata(
        webagent_configuration::paths::state()
            .join(FOLDER)
            .join("public.json"),
    )
    .and_then(|file| file.modified())
    .ok()
    .and_then(|at| at.elapsed().ok())
    .is_none_or(|age| age > PUBLIC_MAX_AGE)
}

/// Save a fetched models.dev catalog; an empty one (a failed fetch) keeps the last good copy.
pub(crate) fn save_public(models_dev: &Value) {
    let catalog = public_catalog(models_dev, &wanted());
    if catalog.values().all(Vec::is_empty) {
        return;
    }
    let state = webagent_configuration::paths::state();
    if let Err(error) = write_in(&state, "public.json", &catalog) {
        tracing::warn!("Public model facts not saved: {error:#}");
    }
}

/// The public catalog's row for one of our models. ChatGPT subscriptions get none, and Codex
/// gets no limits: models.dev lists the larger API limits, not the subscription's.
pub(crate) fn public(provider: ProviderId, model: &str) -> Option<Model> {
    let models_dev = provider
        .is_configured()
        .then(|| crate::providers::file(provider).ok().flatten()?.models_dev)
        .flatten();
    public_in(
        &saved("public.json"),
        provider,
        models_dev.as_deref(),
        model,
    )
}

fn public_in(
    catalog: &Catalog,
    provider: ProviderId,
    models_dev: Option<&str>,
    model: &str,
) -> Option<Model> {
    let (name, id) = match provider {
        ProviderId::Configured(_) => (models_dev?, model),
        ProviderId::ClaudeBridge => ("anthropic", model),
        ProviderId::CodexBridge => ("openai", model),
        ProviderId::GeminiBridge | ProviderId::AntigravityBridge => ("google", model),
        ProviderId::GrokBridge => ("xai", model),
        ProviderId::CopilotBridge => ("github-copilot", model),
        ProviderId::OpencodeBridge | ProviderId::KiloBridge => model.split_once('/')?,
        _ => return None,
    };
    let rows = catalog.get(name)?;
    let find = |id: &str| rows.iter().find(|row| row.id == id).cloned();
    let mut row = find(id).or_else(|| {
        // Antigravity names one model once per effort level ("gemini-helium-high").
        let (base, level) = id.rsplit_once('-')?;
        (provider == ProviderId::AntigravityBridge && EFFORTS.contains(&level))
            .then(|| find(base))
            .flatten()
            .map(|row| Model { name: None, ..row })
    })?;
    match provider {
        ProviderId::CodexBridge => {
            row.context = None;
            row.max_output = None;
            row.max_input = None;
        }
        // These bridges hand the harness text only, whatever the model accepts.
        ProviderId::GrokBridge | ProviderId::AntigravityBridge => row.input = Vec::new(),
        _ => {}
    }
    Some(row)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, context: u64) -> Model {
        model(&json!({"id":id,"context":context})).unwrap()
    }

    #[test]
    fn outside_rows_are_bounded_and_ordered() {
        let good = model(
            &json!({"id":"a/b","name":" A ","input":["pdf","image","text"],
            "context":500_000,"max_output":3,"efforts":["high","ultra","low"],
            "default_effort":"ultra","free":true}),
        )
        .unwrap();
        assert_eq!(good.name.as_deref(), Some("A"));
        assert_eq!(good.input, ["text", "image"]);
        assert_eq!((good.context, good.max_output), (Some(500_000), None));
        assert_eq!(good.efforts.unwrap(), ["low", "high"]);
        assert_eq!(good.default_effort, None);
        assert!(model(&json!({"id":"bad id"})).is_none());
        assert!(model(&json!({"id":"m","context":99_000_000_u64}))
            .unwrap()
            .context
            .is_none());
    }

    #[test]
    fn reports_update_their_models_and_keep_the_others() {
        let state = tempfile::tempdir().unwrap();
        let provider = ProviderId::CodexBridge;
        let read = || {
            saved_in(state.path(), "reported-codex_bridge.json")
                .get("codex_bridge")
                .cloned()
                .unwrap_or_default()
        };
        save_reported_in(state.path(), provider, vec![row("a", 2000), row("b", 3000)]).unwrap();
        save_reported_in(state.path(), provider, vec![row("b", 4000), row("c", 5000)]).unwrap();
        save_reported_in(state.path(), provider, Vec::new()).unwrap();
        let limits: BTreeMap<_, _> = read().into_iter().map(|m| (m.id, m.context)).collect();
        assert_eq!(limits["a"], Some(2000));
        assert_eq!(limits["b"], Some(4000));
        assert_eq!(limits["c"], Some(5000));
    }

    #[test]
    fn public_rows_follow_each_providers_naming_and_limits() {
        let entry = |context: u64| {
            json!({"name":"N","limit":{"context":context,"output":128_000},
                "modalities":{"input":["text","image","pdf"]},
                "reasoning_options":[{"type":"effort","values":["low","high"]}]})
        };
        let listing = json!({
            "anthropic":{"models":{"claude-x":entry(1_000_000)}},
            "openai":{"models":{"gpt-x":entry(1_050_000)}},
            "google":{"models":{"gemini-x":entry(1_048_576)}},
            "opencode-go":{"models":{"kimi-x":entry(262_144)}},
            "unused":{"models":{"other":entry(5000)}},
            "new-provider":{"models":{"new-x":entry(64_000)}},
        });
        let mut wanted = PUBLIC.map(str::to_owned).to_vec();
        wanted.extend(["new-provider", "not-in-models-dev"].map(str::to_owned));
        let catalog = public_catalog(&listing, &wanted);
        assert!(!catalog.contains_key("unused"));
        assert!(catalog["not-in-models-dev"].is_empty());
        let find = |provider, id| public_in(&catalog, provider, None, id);
        // A provider file's own name for models.dev decides, whatever the provider is called.
        let added = ProviderId::named("added_later").unwrap();
        let row = public_in(&catalog, added, Some("new-provider"), "new-x").unwrap();
        assert_eq!(row.context, Some(64_000));
        assert!(find(added, "new-x").is_none());
        let claude = find(ProviderId::ClaudeBridge, "claude-x").unwrap();
        assert_eq!(claude.context, Some(1_000_000));
        assert_eq!(claude.input, ["text", "image"]);
        assert_eq!(claude.efforts.unwrap(), ["low", "high"]);
        // The API's larger limit is not the subscription's.
        assert_eq!(
            find(ProviderId::CodexBridge, "gpt-x").unwrap().context,
            None
        );
        assert!(find(ProviderId::OpenaiSubscription, "gpt-x").is_none());
        let level = find(ProviderId::AntigravityBridge, "gemini-x-high").unwrap();
        assert_eq!(level.context, Some(1_048_576));
        assert!(level.input.is_empty() && level.name.is_none());
        assert!(find(ProviderId::GeminiBridge, "gemini-x-high").is_none());
        assert_eq!(
            find(ProviderId::OpencodeBridge, "opencode-go/kimi-x")
                .unwrap()
                .context,
            Some(262_144)
        );
        assert!(find(ProviderId::OpencodeBridge, "kimi-x").is_none());
    }
}
