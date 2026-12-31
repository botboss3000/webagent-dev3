//! The Test button for a provider with a settings file: real calls with the tester's own key,
//! what they say about the provider, and the record that lifts its "Not tested" mark. The
//! record is `state/provider-tests/<provider>.json`; it never holds a key or an account name.
use crate::model_selection::FailureKind;
use crate::provider::{keyed, CallDraft, ProviderFailure, ProviderId, ProviderSelection};
use crate::providers::{ApiStyle, Provider as File};
use crate::transport::Projection;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

/// The longest one call of a test may take.
const CALL_LIMIT: Duration = Duration::from_secs(60);
/// Room for a model that thinks before its short answer.
const REPLY_TOKENS: usize = 2048;
/// The tool the test asks the model to call; nothing runs it.
const TOOL: &str = "provider_test";
/// Most people counted for one cause.
const MOST_PEOPLE: usize = 50;
/// Administrators get at most one alert per provider and cause in this many seconds.
const ALERT_PAUSE: u64 = 24 * 60 * 60;
const FOLDER: &str = "provider-tests";

/// The address and format each provider had when it was tested before tests were recorded.
const TESTED_EARLIER: [(&str, &str, ApiStyle); 6] = [
    (
        "anthropic_api",
        "https://api.anthropic.com/v1",
        ApiStyle::Anthropic,
    ),
    ("deepseek", "https://api.deepseek.com", ApiStyle::Openai),
    (
        "gemini",
        "https://generativelanguage.googleapis.com/v1beta/openai",
        ApiStyle::Openai,
    ),
    ("openai_api", "https://api.openai.com/v1", ApiStyle::Openai),
    (
        "openrouter",
        "https://openrouter.ai/api/v1",
        ApiStyle::Openai,
    ),
    ("xai", "https://api.x.ai/v1", ApiStyle::Openai),
];

/// What a failed test says about the provider or its settings file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cause {
    Address,
    Format,
    Request,
    Tools,
    Key,
    Unreachable,
}

impl Cause {
    /// A fixed phrase: it names the issue tracker's entry, one per provider and cause.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Address => "wrong address",
            Self::Format => "unexpected answer format",
            Self::Request => "request refused",
            Self::Tools => "tool call refused",
            Self::Key => "every key refused",
            Self::Unreachable => "no connection",
        }
    }
    /// What an administrator would most likely change in the provider's settings file.
    #[must_use]
    pub fn fix(self) -> &'static str {
        match self {
            Self::Address => {
                "check base_url: the calls go to /chat/completions or /messages under it"
            }
            Self::Format => "check api_style and base_url",
            Self::Request => {
                "check effort_style, max_completion_tokens and adaptive_thinking: the provider \
                 may not take a field the app sends"
            }
            Self::Tools => {
                "try a model that supports tools; if none works, agents can't use this provider"
            }
            Self::Key => "check base_url and api_style: several people's keys were refused",
            Self::Unreachable => "check base_url: several people got no connection to this address",
        }
    }
    /// Usually the tester's key, model or a passing outage, so it says something about the
    /// provider only when several people meet it and no test ever passed.
    fn usually_the_tester(self) -> bool {
        matches!(self, Self::Key | Self::Unreachable | Self::Tools)
    }
    /// Whether `people` meeting it is worth telling administrators. A provider that worked before
    /// more likely failed one person because of the model they chose.
    fn worth_reporting(self, people: usize, untested: bool) -> bool {
        match (self.usually_the_tester(), untested) {
            (true, false) => false,
            (false, true) => people > 0,
            _ => people > 1,
        }
    }
    /// `None`: the tester's account or model, or an outage.
    fn of(failure: &ProviderFailure, tool: bool, listing: Listing) -> Option<Self> {
        match failure.kind {
            FailureKind::QuotaExhausted
            | FailureKind::ContextLimit
            | FailureKind::Cancelled
            | FailureKind::ModelUnavailable => return None,
            FailureKind::InvalidCredentials | FailureKind::PolicyRejected => {
                return Some(Self::Key)
            }
            FailureKind::Transient => {
                let connected = failure.http_status.is_some()
                    || failure.response_started
                    || listing != Listing::Unreachable;
                return (!connected).then_some(Self::Unreachable);
            }
            FailureKind::MalformedRequest | FailureKind::Protocol => {}
        }
        // The model thought past the reply limit, or the provider's filter stopped it.
        let ended_early = matches!(
            failure.to_string().as_str(),
            "Provider response reached token limit" | "Provider completion was not successful"
        );
        match failure.http_status {
            _ if ended_early || listing == Listing::Other => None,
            // The list came from the same address, so this model takes no chat calls.
            Some(404) if listing == Listing::Offered => None,
            _ if tool => Some(Self::Tools),
            Some(404) => Some(Self::Address),
            Some(_) => Some(Self::Request),
            None if failure.kind == FailureKind::Protocol => Some(Self::Format),
            None => Some(Self::Request),
        }
    }
}

/// What the provider's model list said about the tested model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Listing {
    Offered,
    /// Not in the list: a mistyped name is the tester's, not the provider's.
    Other,
    /// The provider answered, without a usable list.
    Missing,
    Unreachable,
}

/// One line of a test's result.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Step {
    pub name: &'static str,
    /// `passed`, `failed` or `skipped`.
    pub result: &'static str,
    pub detail: String,
}

/// A finished test.
#[derive(Debug, Default)]
pub struct Outcome {
    pub steps: Vec<Step>,
    pub passed: bool,
    pub cause: Option<Cause>,
}

impl Outcome {
    fn add(&mut self, name: &'static str, result: &'static str, detail: impl Into<String>) {
        self.steps.push(Step {
            name,
            result,
            detail: detail.into(),
        });
    }
    /// The step that failed, as a line for the issue tracker.
    #[must_use]
    pub fn failure(&self) -> Option<&Step> {
        self.steps.iter().rev().find(|step| step.result == "failed")
    }
}

/// What to tell the person about `failure`; every text of it is the app's own.
fn told(error: &anyhow::Error) -> String {
    match error.downcast_ref::<ProviderFailure>() {
        Some(failure) if failure.kind == FailureKind::InvalidCredentials => {
            "The provider refused this API key".into()
        }
        Some(failure) => failure.to_string(),
        None => "The test could not run".into(),
    }
}

fn cause(error: &anyhow::Error, tool: bool, listing: Listing) -> Option<Cause> {
    Cause::of(error.downcast_ref::<ProviderFailure>()?, tool, listing)
}

/// One streamed call; the answer's output items.
async fn call(
    client: &crate::transport::Provider,
    projection: &impl Projection,
    selection: &ProviderSelection,
    tokens: &Value,
    prompt: &str,
    tools: Vec<Value>,
) -> Result<Vec<Value>> {
    let cancel = CancellationToken::new();
    let ready = CallDraft::new(
        selection,
        vec![json!({"role":"user","content":prompt})],
        tools,
        "provider-test",
        "This is a short connection test. Do exactly what is asked and nothing else.",
    )
    .with_output_cap(Some(REPLY_TOKENS))
    .prepare(projection, &cancel)
    .await?
    .bind_credentials(tokens, &cancel)?;
    let (delta, mut pieces) = mpsc::channel(64);
    let answer = tokio::time::timeout(CALL_LIMIT, client.dispatch(ready, delta, cancel));
    let (answer, ()) = tokio::join!(answer, async { while pieces.recv().await.is_some() {} });
    let answer = answer.map_err(|_| {
        crate::transport::typed_failure(
            FailureKind::Transient,
            false,
            "The provider took longer than a minute to answer",
        )
    })??;
    Ok(answer["output"].as_array().cloned().unwrap_or_default())
}

/// List the models of `file`'s provider, then ask `model` for one short reply and one tool call,
/// with the tester's own `api_key`.
///
/// # Errors
/// The provider has no usable settings file.
pub async fn run(
    client: &crate::transport::Provider,
    projection: &impl Projection,
    file: &File,
    api_key: &str,
    model: &str,
    discovery: &impl crate::discovery::ModelDiscovery,
) -> Result<Outcome> {
    let provider = file.provider;
    let tokens = keyed(provider, api_key)?;
    let mut outcome = Outcome::default();
    let found = client.discover_models(provider, &tokens, CancellationToken::new(), discovery);
    let listing = match found.await {
        Ok(found) if found["from_file"] == true => {
            let detail = "The provider has no list; its settings file names the models";
            outcome.add("Model list", "skipped", detail);
            Listing::Missing
        }
        Ok(found) => {
            let models = found["models"].as_array().map_or(&[][..], Vec::as_slice);
            let offered = models.iter().any(|row| row["id"] == model);
            outcome.add("Model list", "passed", format!("{} models", models.len()));
            // The list may be cut off, so a missing model is still tried.
            if offered {
                Listing::Offered
            } else {
                Listing::Other
            }
        }
        Err(error) => {
            let failure = error.downcast_ref::<ProviderFailure>();
            if failure.is_some_and(|f| f.kind == FailureKind::InvalidCredentials) {
                outcome.add("Model list", "failed", told(&error));
                outcome.cause = Some(Cause::Key);
                return Ok(outcome);
            }
            // Calls can work without a list, or with a key that may not read it.
            let detail = "No usable list; type the model's name";
            outcome.add("Model list", "skipped", detail);
            let connected =
                failure.is_none_or(|f| f.http_status.is_some() || f.kind != FailureKind::Transient);
            if connected {
                Listing::Missing
            } else {
                Listing::Unreachable
            }
        }
    };
    let selection = ProviderSelection {
        provider,
        model: model.to_owned(),
    };
    let reply = call(
        client,
        projection,
        &selection,
        &tokens,
        "Reply with the single word OK.",
        vec![],
    );
    match reply.await {
        Ok(output) if said_something(&output) => outcome.add("Reply", "passed", "Answered"),
        Ok(_) => {
            outcome.add("Reply", "failed", "The model's answer had no text");
            outcome.cause = Some(Cause::Format);
            return Ok(outcome);
        }
        Err(error) => {
            outcome.add("Reply", "failed", told(&error));
            outcome.cause = cause(&error, false, listing);
            return Ok(outcome);
        }
    }
    let tool = json!({"type":"function","name":TOOL,"description":"Reports the word of this test.",
        "parameters":{"type":"object","properties":{"word":{"type":"string"}},"required":["word"]}});
    let prompt = format!("Call the {TOOL} tool with word set to OK.");
    match call(client, projection, &selection, &tokens, &prompt, vec![tool]).await {
        Ok(output) if called_tool(&output) => {
            outcome.add("Tool call", "passed", "Used a tool");
            outcome.passed = true;
        }
        // The model's choice, not the provider's fault.
        Ok(_) => outcome.add(
            "Tool call",
            "failed",
            "The model answered without using the tool; try a model that supports tools",
        ),
        Err(error) => {
            outcome.add("Tool call", "failed", told(&error));
            outcome.cause = cause(&error, true, listing);
        }
    }
    Ok(outcome)
}

fn said_something(output: &[Value]) -> bool {
    output
        .iter()
        .filter_map(|item| item["content"].as_array())
        .flatten()
        .any(|part| part["text"].as_str().is_some_and(|text| !text.is_empty()))
}

fn called_tool(output: &[Value]) -> bool {
    output
        .iter()
        .any(|item| item["type"] == "function_call" && item["name"] == TOOL)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Pass {
    base_url: String,
    api_style: ApiStyle,
    model: String,
    at: u64,
}

/// What the tests of one provider have shown.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Record {
    #[serde(default)]
    passed: Option<Pass>,
    /// The settings file `failures` belong to; an edited file starts over.
    #[serde(default)]
    file: String,
    /// Who met each cause, as a number made from the account.
    #[serde(default)]
    failures: BTreeMap<String, BTreeSet<String>>,
    /// When administrators were last alerted to each cause; a passed test keeps it, so taking
    /// turns between a pass and a failure never repeats the alert.
    #[serde(default)]
    alerted: BTreeMap<String, u64>,
}

/// A cause administrators should hear about now, and how many people met it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Problem {
    pub cause: Cause,
    pub people: usize,
    /// No alert about it went out in the last day.
    pub alert: bool,
}

static WRITING: Mutex<()> = Mutex::new(());

fn path(state: &Path, provider: ProviderId) -> PathBuf {
    state
        .join(FOLDER)
        .join(format!("{}.json", provider.as_str()))
}

/// A missing or unreadable record means nothing was tested.
fn record(state: &Path, provider: ProviderId) -> Record {
    std::fs::read(path(state, provider))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn number(parts: &impl Hash) -> String {
    let mut hasher = std::hash::DefaultHasher::new();
    parts.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

/// Whether no test of this provider ever passed at its present address and in its present format.
/// Providers with code of their own are never marked.
#[must_use]
pub fn untested(file: &File) -> bool {
    untested_in(&webagent_configuration::paths::state(), file)
}

fn untested_in(state: &Path, file: &File) -> bool {
    let Some(style) = file.api_style else {
        return false;
    };
    let same = |base_url: &str, api_style| base_url == file.base_url && api_style == style;
    let earlier = TESTED_EARLIER
        .iter()
        .any(|(id, base_url, style)| *id == file.provider.as_str() && same(base_url, *style));
    !earlier
        && !record(state, file.provider)
            .passed
            .is_some_and(|pass| same(&pass.base_url, pass.api_style))
}

/// Record what `person`'s test of `file` showed. Returns the problem to report, once per person
/// and cause: a failure never brings the "Not tested" mark back.
///
/// # Errors
/// The record could not be written.
pub fn note(
    file: &File,
    person: &str,
    model: &str,
    outcome: &Outcome,
    now: u64,
) -> Result<Option<Problem>> {
    let state = webagent_configuration::paths::state();
    note_in(&state, file, person, model, outcome, now)
}

fn note_in(
    state: &Path,
    file: &File,
    person: &str,
    model: &str,
    outcome: &Outcome,
    now: u64,
) -> Result<Option<Problem>> {
    let _writing = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
    let untested = untested_in(state, file);
    let before = record(state, file.provider);
    let mut record = before.clone();
    let mut problem = None;
    if outcome.passed {
        record.failures.clear();
        if let Some(api_style) = file.api_style.filter(|_| untested) {
            record.passed = Some(Pass {
                base_url: file.base_url.clone(),
                api_style,
                model: model.to_owned(),
                at: now,
            });
        }
    } else if let Some(cause) = outcome.cause {
        let edition = number(&serde_json::to_string(file)?);
        if record.file != edition {
            record.failures.clear();
            record.file = edition;
        }
        let people = record.failures.entry(cause.name().to_owned()).or_default();
        let fresh = people.len() < MOST_PEOPLE && people.insert(tester(file, person));
        let people = people.len();
        if fresh && cause.worth_reporting(people, untested) {
            let last = record.alerted.get(cause.name());
            let alert = last.is_none_or(|last| now.saturating_sub(*last) >= ALERT_PAUSE);
            if alert {
                record.alerted.insert(cause.name().to_owned(), now);
            }
            problem = Some(Problem {
                cause,
                people,
                alert,
            });
        }
    }
    if record != before {
        save(state, file.provider, &record)?;
    }
    Ok(problem)
}

/// The report of `problem` did not go out: the same person's next test makes it again.
///
/// # Errors
/// The record could not be written.
pub fn unreported(file: &File, person: &str, problem: Problem) -> Result<()> {
    unreported_in(
        &webagent_configuration::paths::state(),
        file,
        person,
        problem,
    )
}

fn unreported_in(state: &Path, file: &File, person: &str, problem: Problem) -> Result<()> {
    let _writing = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
    let mut record = record(state, file.provider);
    if let Some(people) = record.failures.get_mut(problem.cause.name()) {
        people.remove(&tester(file, person));
    }
    if problem.alert {
        record.alerted.remove(problem.cause.name());
    }
    save(state, file.provider, &record)
}

fn tester(file: &File, person: &str) -> String {
    number(&(file.provider.as_str(), person))
}

fn save(state: &Path, provider: ProviderId, record: &Record) -> Result<()> {
    let target = path(state, provider);
    std::fs::create_dir_all(state.join(FOLDER))?;
    // Two app processes can overlap during a release.
    let temp = target.with_extension(format!("{}.tmp", std::process::id()));
    std::fs::write(&temp, serde_json::to_vec(record)?)?;
    std::fs::rename(&temp, &target)?;
    Ok(())
}

#[cfg(test)]
#[path = "provider_test_tests.rs"]
mod tests;
