//! Per-model compaction limits, the agent-wide compaction settings, and the checks a Model page
//! draft must pass before it is published. Pure rules: callers supply model windows, app
//! defaults and the agent's fixed context.
use crate::model_selection::{AgentModels, ModelRole};
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Largest trigger, ceiling or output allowance a row may set, in tokens.
pub const MAX_TOKENS: usize = 10_000_000;
// The runtime's bound for the merge cap, minimum fold and tail floor, so a saved value
// always passes the runtime check.
use webagent_context_contracts::context_compaction::{
    MAX_SUMMARY_RESERVE_BYTES, MAX_THRESHOLD_TOKENS,
};
/// Longest prompt-cache timeout a row may set, in minutes (one day).
pub const MAX_CACHE_TIMEOUT_MINUTES: u64 = 1_440;
/// A blank trigger is this percent of the model's ceiling (never past its fold point).
pub const DEFAULT_TRIGGER_PERCENT: usize = 60;
/// The smallest agent-wide ceiling: room for a 16,384-token margin and the least output.
pub const MIN_CEILING_TOKENS: usize = 32_768;
/// The largest output reservation an agent may set (the runtime policy's bound).
pub const MAX_OUTPUT_TOKENS: usize = 1_000_000;
/// The largest summary block an agent may allow, in tokens.
pub const MAX_SUMMARY_TOKENS: usize = 20_000;
/// The run stops to fold at this percent of the room the ceiling leaves for input, a margin
/// for the estimate of tokens from bytes.
pub const FOLD_PERCENT: usize = 98;
/// Output allowance when neither the row nor the app file sets one (the run loop's fallback).
pub const DEFAULT_OUTPUT_TOKENS: usize = 64_000;

/// Who writes a fold's summary for one model.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelSummarizer {
    /// The running model, while it made this chat's last call within its cache timeout.
    #[default]
    SelfWithinCache,
    /// Always the agent's Compaction model.
    Compaction,
}

/// One roster model's compaction limits for one agent. Blank values use the defaults in
/// [`limits`] and the provider file's cache timeout.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelCompaction {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trigger_tokens: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ceiling_tokens: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_tokens: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_timeout_minutes: Option<u64>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub summarizer: ModelSummarizer,
}

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

impl ModelCompaction {
    /// Every value blank: the row adds nothing and is not stored.
    pub fn is_blank(&self) -> bool {
        is_default(self)
    }

    /// The row as an agent keeps it: its output comes from the agent-wide settings, so a row's
    /// own is dropped. The Model Catalog's rows keep theirs: they are the model's limits.
    pub fn agent_row(mut self) -> Self {
        self.output_tokens = None;
        self
    }

    /// Each set value inside its bounds. Relations between values are publish checks.
    pub fn validate(&self) -> Result<()> {
        let tokens = [self.trigger_tokens, self.ceiling_tokens, self.output_tokens];
        if tokens
            .iter()
            .flatten()
            .any(|tokens| !(1..=MAX_TOKENS).contains(tokens))
            || self
                .cache_timeout_minutes
                .is_some_and(|minutes| !(1..=MAX_CACHE_TIMEOUT_MINUTES).contains(&minutes))
        {
            bail!("Invalid model compaction limits");
        }
        Ok(())
    }
}

/// Keep the provider cache warm between calls: shortly before the cache timeout, resend the
/// session's last request with a tiny question. Each switch names a session state that keeps
/// pinging; dismissing the session's flag stops it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeepAlive {
    pub enabled: bool,
    /// Stop pinging this many minutes after the last real model call.
    #[serde(default = "KeepAlive::default_limit")]
    pub limit_minutes: u64,
    #[serde(default = "KeepAlive::on")]
    pub completed: bool,
    /// Needs input or waits for an approval.
    #[serde(default = "KeepAlive::on")]
    pub needs_input: bool,
    #[serde(default)]
    pub stopped: bool,
    #[serde(default)]
    pub error: bool,
}

impl KeepAlive {
    pub const MAX_LIMIT_MINUTES: u64 = 240;
    fn default_limit() -> u64 {
        Self::MAX_LIMIT_MINUTES
    }
    fn on() -> bool {
        true
    }
}

/// The agent-wide compaction settings the Model page's Context compaction card edits. Blank
/// values keep the app file's.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentCompaction {
    /// Summary trigger for rows with a blank trigger, as a percentage of each model's ceiling,
    /// never past its fold point; blank is [`DEFAULT_TRIGGER_PERCENT`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trigger_percent: Option<usize>,
    /// The most one call may hold, request and reply together, for every model of the agent;
    /// a model whose own limit is lower runs at its limit. Blank is each model's own limit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ceiling_tokens: Option<usize>,
    /// The reply room every call keeps, for every model; a model whose published maximum is
    /// lower keeps its maximum. Blank is the app file's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_tokens: Option<usize>,
    /// Verbatim tail as a percentage of each model's ceiling, never below the floor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tail_percent: Option<usize>,
    /// Verbatim tail floor: the least newest history a fold keeps word for word.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tail_floor_tokens: Option<usize>,
    /// Summary allowance.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary_tokens: Option<usize>,
    /// Summary block limit and its reserved room. These four sizes are tokens here and are
    /// stored in bytes at [`SETTING_BYTES_PER_TOKEN`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_summary_tokens: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary_reserve_tokens: Option<usize>,
    /// Merge threshold as a percentage of each model's ceiling, never below the floor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge_percent: Option<usize>,
    /// Merge threshold floor: summary blocks together may always reach this many tokens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge_floor_tokens: Option<usize>,
    /// Minimum fold.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_fold_tokens: Option<usize>,
    /// Settings retired with the slider card (2026-12): the verbatim tail and merge caps, the
    /// summary input limit, the tool-result preview and fold by tasks. Dropped on load.
    #[serde(default, rename = "tail_tokens", skip_serializing)]
    pub retired_tail_tokens: crate::model_selection::Retired,
    #[serde(default, rename = "merge_tokens", skip_serializing)]
    pub retired_merge_tokens: crate::model_selection::Retired,
    #[serde(default, rename = "max_source_tokens", skip_serializing)]
    pub retired_max_source_tokens: crate::model_selection::Retired,
    #[serde(default, rename = "tool_result_preview_tokens", skip_serializing)]
    pub retired_tool_result_preview_tokens: crate::model_selection::Retired,
    #[serde(default, rename = "fold_tasks_retained", skip_serializing)]
    pub retired_fold_tasks_retained: crate::model_selection::Retired,
    /// Byte sizes from drafts saved before these settings moved to tokens: dropped.
    #[serde(default, rename = "max_summary_bytes", skip_serializing)]
    pub retired_max_summary_bytes: crate::model_selection::Retired,
    #[serde(default, rename = "summary_reserve_bytes", skip_serializing)]
    pub retired_summary_reserve_bytes: crate::model_selection::Retired,
    #[serde(default, rename = "max_source_bytes", skip_serializing)]
    pub retired_max_source_bytes: crate::model_selection::Retired,
    #[serde(default, rename = "tool_result_preview_bytes", skip_serializing)]
    pub retired_tool_result_preview_bytes: crate::model_selection::Retired,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keep_alive: Option<KeepAlive>,
    /// Fold on the Compaction model before the first call after the cache was lost (a resume
    /// past the cache timeout, or another model taking over).
    #[serde(default = "fold_when_cache_lost")]
    pub fold_when_cache_lost: bool,
}

fn fold_when_cache_lost() -> bool {
    true
}

impl Default for AgentCompaction {
    fn default() -> Self {
        Self {
            trigger_percent: None,
            ceiling_tokens: None,
            output_tokens: None,
            tail_percent: None,
            tail_floor_tokens: None,
            summary_tokens: None,
            max_summary_tokens: None,
            summary_reserve_tokens: None,
            merge_percent: None,
            merge_floor_tokens: None,
            min_fold_tokens: None,
            retired_tail_tokens: crate::model_selection::Retired,
            retired_merge_tokens: crate::model_selection::Retired,
            retired_max_source_tokens: crate::model_selection::Retired,
            retired_tool_result_preview_tokens: crate::model_selection::Retired,
            retired_fold_tasks_retained: crate::model_selection::Retired,
            retired_max_summary_bytes: crate::model_selection::Retired,
            retired_summary_reserve_bytes: crate::model_selection::Retired,
            retired_max_source_bytes: crate::model_selection::Retired,
            retired_tool_result_preview_bytes: crate::model_selection::Retired,
            keep_alive: None,
            fold_when_cache_lost: true,
        }
    }
}

/// Bytes per token for the agent-wide size settings: the page shows tokens, the runtime
/// policy keeps bytes.
pub const SETTING_BYTES_PER_TOKEN: usize = 4;

/// Request bytes per token the publish check assumes for a model whose provider file sets
/// none. Runs measure their own, mostly 3 to 5 and at worst just under 2, and a run whose
/// figure is low has less room in bytes for the same limits.
pub const CAUTIOUS_BYTES_PER_TOKEN: f64 = 2.0;

impl AgentCompaction {
    /// Each set value inside the app file's bounds; relations to model limits are publish checks.
    pub fn validate(&self) -> Result<()> {
        let within = |value: Option<usize>, range: std::ops::RangeInclusive<usize>| {
            value.is_none_or(|value| range.contains(&value))
        };
        if !within(self.trigger_percent, 10..=95)
            || !within(self.ceiling_tokens, MIN_CEILING_TOKENS..=MAX_TOKENS)
            || !within(self.output_tokens, 1_024..=MAX_OUTPUT_TOKENS)
            || !within(self.tail_percent, 1..=90)
            || !within(self.tail_floor_tokens, 1..=MAX_THRESHOLD_TOKENS)
            || !within(self.summary_tokens, 1..=MAX_TOKENS)
            || !within(self.max_summary_tokens, 1..=MAX_SUMMARY_TOKENS)
            || !within(
                self.summary_reserve_tokens,
                1..=MAX_SUMMARY_RESERVE_BYTES / SETTING_BYTES_PER_TOKEN,
            )
            || self
                .summary_tokens
                .zip(self.max_summary_tokens)
                .is_some_and(|(target, max)| target > max)
            || !within(self.merge_percent, 1..=90)
            || !within(self.merge_floor_tokens, 1..=MAX_THRESHOLD_TOKENS)
            || !within(self.min_fold_tokens, 1..=MAX_THRESHOLD_TOKENS)
            || self
                .keep_alive
                .is_some_and(|k| !(1..=KeepAlive::MAX_LIMIT_MINUTES).contains(&k.limit_minutes))
        {
            bail!("Invalid agent compaction settings");
        }
        Ok(())
    }
}

/// Everything the Model page drafts for one agent: its roster (models, roles, backups, mode
/// models, default efforts, per-model compaction) and the agent-wide compaction settings.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelDraft {
    pub roster: AgentModels,
    #[serde(default)]
    pub compaction: AgentCompaction,
    /// The owner's edits to existing catalog entries (entry id → details), applied to the
    /// shared entries at Publish.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub entries: BTreeMap<String, EntryDetails>,
    /// Connection id → credential reference (never a secret) of a replacement API key that
    /// takes effect at Publish. Server controlled: a client's value is never stored.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub pending_keys: BTreeMap<String, String>,
}

/// The editable details of one catalog entry, as a Model page draft holds them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EntryDetails {
    pub display_name: String,
    pub capabilities: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bridge_clients: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bridge_route: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub auto_resume_on_usage_reset: bool,
}

/// What the checks need to know about one text model of the roster.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct ModelWindow {
    /// Display name, used in problem messages.
    pub name: String,
    /// The automatic context limit (input plus output), less the bridge margin; `None` for a
    /// provider without a file.
    pub context_tokens: Option<usize>,
    /// The limit before the margin, the most a ceiling may be; `None` when no source gives one.
    pub full_context_tokens: Option<usize>,
    /// Where the limit comes from (`providers::ContextLimit::source`), or `catalog`.
    pub context_source: Option<&'static str>,
    /// The provider file's output maximum, if it publishes one.
    pub max_output_tokens: Option<usize>,
    /// The largest request the model accepts, less the bridge margin, when a source publishes
    /// one below its context limit; [`limits`] keeps every request within it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_input_tokens: Option<usize>,
    /// The Model Catalog's limits for an adopted catalog model (see [`ModelWindow::with_catalog`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub catalog: Option<ModelCompaction>,
    /// The provider file's request bytes per token, as a run uses it before it has measured
    /// its own; `None` when the file sets none.
    #[serde(skip)]
    pub bytes_per_token: Option<f64>,
}

impl ModelWindow {
    /// The live limits of a provider's `model`, shown as `name`.
    pub fn of(provider: crate::provider::ProviderId, model: &str, name: &str) -> Self {
        let limit = crate::providers::context_limit(provider, model);
        Self {
            name: name.to_owned(),
            context_tokens: limit.map(|limit| limit.tokens),
            full_context_tokens: limit.and_then(|limit| limit.full),
            context_source: limit.map(|limit| limit.source),
            max_output_tokens: crate::providers::max_output(provider, model),
            max_input_tokens: crate::providers::max_input(provider, model),
            catalog: None,
            bytes_per_token: crate::providers::characters_per_token(provider, model)
                .ok()
                .flatten(),
        }
    }

    /// The bytes per token the publish check counts at: the provider file's, else a cautious one.
    pub fn assumed_bytes_per_token(&self) -> f64 {
        self.bytes_per_token.unwrap_or(CAUTIOUS_BYTES_PER_TOKEN)
    }

    /// Apply the Model Catalog's limits for an adopted catalog model (owner decision
    /// 2026-12-12): the catalog's ceiling, held at the model's full limit, becomes the model's
    /// own limit, so an agent row may only lower it, and its other values fill the blanks of the agent's row ([`Self::row`]).
    pub fn with_catalog(mut self, catalog: Option<&ModelCompaction>) -> Self {
        let Some(catalog) = catalog.filter(|catalog| !catalog.is_blank()) else {
            return self;
        };
        if let Some(ceiling) = catalog.ceiling_tokens {
            let held = ceiling.min(self.full_context_tokens.unwrap_or(usize::MAX));
            self.context_tokens = Some(held);
            self.full_context_tokens = Some(held);
            self.context_source = Some("catalog");
        }
        self.catalog = Some(catalog.clone());
        self
    }

    /// An agent's row with the Model Catalog's values in its blanks. An agent row sets no
    /// output of its own (the agent-wide settings do), so that is dropped; the catalog's ceiling is already the model's limit and its output caps the reservation
    /// ([`limits`]). Who summarizes stays the agent's own choice.
    pub fn row(&self, row: Option<&ModelCompaction>) -> ModelCompaction {
        let mut row = row.cloned().unwrap_or_default().agent_row();
        if let Some(catalog) = &self.catalog {
            row.trigger_tokens = row.trigger_tokens.or(catalog.trigger_tokens);
            row.cache_timeout_minutes = row.cache_timeout_minutes.or(catalog.cache_timeout_minutes);
        }
        row
    }
}

/// The app file's values for the settings a draft may leave blank.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AppDefaults {
    /// The verbatim tail as a percentage of each model's ceiling, and its floor.
    pub tail_percent: usize,
    pub tail_floor_tokens: usize,
    pub summary_tokens: usize,
    pub output_tokens: Option<usize>,
    /// Room each request keeps for the summary a fold adds.
    pub summary_reserve_tokens: usize,
    /// The merge threshold as a percentage of each model's ceiling, and its floor.
    pub merge_percent: usize,
    pub merge_floor_tokens: usize,
    pub min_fold_tokens: usize,
}

/// One model's effective compaction limits, in tokens.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Limits {
    pub trigger_tokens: usize,
    /// The most one call may ever hold, request and reply together: the row's ceiling, else
    /// the model's context window. It stands in for the window everywhere.
    pub ceiling_tokens: usize,
    pub output_tokens: usize,
    /// The ceiling less the output allowance, held at the model's published input limit: the
    /// largest request.
    pub input_tokens: usize,
    /// Where the run stops to fold: `FOLD_PERCENT` of `input_tokens`.
    pub fold_tokens: usize,
}

/// A model's effective limits under the agent-wide `settings`. The model's ceiling is its
/// row's, held at the model's full limit, else its automatic limit (or the Model Catalog's
/// ceiling); the agent's ceiling caps it when lower. The output reservation is the agent's, else
/// `app_output_tokens`, capped by the model's published maximum, the Model Catalog's output and
/// the ceiling less 16,384 tokens. A model that publishes a smaller input limit holds the
/// ceiling at that limit plus the output, so no ceiling (the agent's or a row's own) lets a
/// request pass it. The fold point is [`FOLD_PERCENT`] of the ceiling less the output. A row's own trigger stands; the Model Catalog's fills a blank one, held at the fold
/// point once the agent or the row sets a ceiling or output it was not chosen for; else it is the agent's
/// `trigger_percent` (else [`DEFAULT_TRIGGER_PERCENT`]) of the ceiling, stopped at the fold
/// point. `None` when neither the agent nor the model gives a ceiling.
pub fn limits(
    row: Option<&ModelCompaction>,
    window: &ModelWindow,
    app_output_tokens: Option<usize>,
    settings: &AgentCompaction,
) -> Option<Limits> {
    let own_trigger = row.and_then(|row| row.trigger_tokens);
    let own_ceiling = row
        .and_then(|row| row.ceiling_tokens)
        .map(|ceiling| ceiling.min(window.full_context_tokens.unwrap_or(usize::MAX)));
    let ceiling = match (
        settings.ceiling_tokens,
        own_ceiling.or(window.context_tokens),
    ) {
        (Some(agent), Some(model)) => agent.min(model),
        (agent, model) => agent.or(model)?,
    };
    let catalog = window.catalog.as_ref();
    let catalog_output = catalog.and_then(|catalog| catalog.output_tokens);
    let output = settings
        .output_tokens
        .or(app_output_tokens)
        .unwrap_or(DEFAULT_OUTPUT_TOKENS)
        .min(catalog_output.unwrap_or(usize::MAX))
        .min(window.max_output_tokens.unwrap_or(usize::MAX))
        .min(ceiling.saturating_sub(16_384).max(1_024));
    let ceiling = ceiling.min(
        window
            .max_input_tokens
            .map_or(usize::MAX, |input| input.saturating_add(output)),
    );
    let input = ceiling.saturating_sub(output);
    let fold = input / 100 * FOLD_PERCENT;
    let share = ceiling / 100 * settings.trigger_percent.unwrap_or(DEFAULT_TRIGGER_PERCENT);
    let agent_limits = own_ceiling.is_some()
        || settings.ceiling_tokens.is_some()
        || settings.output_tokens.is_some();
    let catalog_trigger = catalog
        .and_then(|catalog| catalog.trigger_tokens)
        .map(|trigger| {
            if agent_limits {
                trigger.min(fold)
            } else {
                trigger
            }
        });
    Some(Limits {
        trigger_tokens: own_trigger.or(catalog_trigger).unwrap_or(share.min(fold)),
        ceiling_tokens: ceiling,
        output_tokens: output,
        input_tokens: input,
        fold_tokens: fold,
    })
}

/// The verbatim tail a model keeps at least: `tail_percent` of its ceiling, never below the
/// floor (the agent's, else the app file's).
pub fn tail_tokens(limits: &Limits, settings: &AgentCompaction, defaults: &AppDefaults) -> usize {
    let percent = settings.tail_percent.unwrap_or(defaults.tail_percent);
    let floor = settings
        .tail_floor_tokens
        .unwrap_or(defaults.tail_floor_tokens);
    (limits.ceiling_tokens / 100 * percent).max(floor)
}

/// The size summary blocks may reach together on a model before the oldest merge:
/// `merge_percent` of its ceiling, never below the floor (the agent's, else the app file's).
pub fn merge_tokens(limits: &Limits, settings: &AgentCompaction, defaults: &AppDefaults) -> usize {
    let percent = settings.merge_percent.unwrap_or(defaults.merge_percent);
    let floor = settings
        .merge_floor_tokens
        .unwrap_or(defaults.merge_floor_tokens);
    (limits.ceiling_tokens / 100 * percent).max(floor)
}

/// What must fit under a model's trigger, so that a fold leaves room before the next one: the
/// fixed context, summary blocks up to their merge threshold, the verbatim tail and one minimum
/// fold.
fn filled_tokens(
    limits: &Limits,
    settings: &AgentCompaction,
    defaults: &AppDefaults,
    fixed_tokens: usize,
) -> usize {
    fixed_tokens
        .saturating_add(merge_tokens(limits, settings, defaults))
        .saturating_add(tail_tokens(limits, settings, defaults))
        .saturating_add(settings.min_fold_tokens.unwrap_or(defaults.min_fold_tokens))
}

/// Drop each [`ProblemKind::FoldRoom`] the published setup already has on that model, unless the
/// draft makes it worse: an agent published before this check can still publish other changes.
/// The Model page's card goes on naming the model.
pub fn allow_published_fold_room(
    problems: &mut Vec<Problem>,
    draft: &ModelDraft,
    published: &ModelDraft,
    windows: &BTreeMap<String, ModelWindow>,
    defaults: &AppDefaults,
    fixed_tokens: usize,
) {
    let short = |setup: &ModelDraft, id: &str| {
        roster_limits(setup, windows, defaults.output_tokens)
            .find(|(entry, _, _)| *entry == id)
            .and_then(|(_, _, limits)| limits)
            .map_or(0, |limits| {
                filled_tokens(&limits, &setup.compaction, defaults, fixed_tokens)
                    .saturating_sub(limits.trigger_tokens)
            })
    };
    problems.retain(|problem| {
        problem.kind != ProblemKind::FoldRoom
            || problem
                .entry_id
                .as_deref()
                .is_none_or(|id| short(draft, id) > short(published, id))
    });
}

/// Raise a row's trigger to at least `tokens`, held at the fold point (the fix a context error
/// proposes when the fixed context outgrew the trigger); `current` is the model's effective
/// limits before. A trigger the fold point cannot hold needs a higher ceiling.
pub fn raise_trigger(row: &mut ModelCompaction, current: Option<&Limits>, tokens: usize) {
    let trigger = current.map_or(tokens, |limits| {
        limits.trigger_tokens.max(tokens).min(limits.fold_tokens)
    });
    row.trigger_tokens = Some(trigger);
}

/// Which publish rule a problem breaks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProblemKind {
    /// Neither a Compaction model nor a default text model is appointed.
    CompactionMissing,
    /// No text model of the roster is the Modes default.
    ModesDefaultMissing,
    /// No text model of the roster is the System default.
    SystemDefaultMissing,
    /// A model's window is unknown and its row leaves the ceiling blank.
    WindowUnknown,
    /// Fixed context, verbatim tail, summary and output do not fit a model's ceiling.
    FixedContextTooLarge,
    /// A row's trigger, ceiling and output do not fit together.
    RowLimits,
    /// Fixed context, merge threshold, verbatim tail and minimum fold do not fit under a model's
    /// trigger, so a summary would leave the chat due for the next one.
    FoldRoom,
    /// A model new to the roster is not granted to this agent, or its connection is revoked
    /// (#435): the catalog write would refuse it.
    NotGranted,
}

/// One reason a draft cannot be published, shown as a warning while drafting.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Problem {
    pub kind: ProblemKind,
    /// The roster entry the problem is about, when it is about one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entry_id: Option<String>,
    pub message: String,
}

impl Problem {
    pub(crate) fn new(kind: ProblemKind, entry_id: Option<&str>, message: String) -> Self {
        Self {
            kind,
            entry_id: entry_id.map(str::to_owned),
            message,
        }
    }
}

/// The text models' effective limits, keyed by entry; a model whose limits are unknown maps to
/// `None`. Models outside `windows` (no text capability) take no part in compaction.
fn roster_limits<'a>(
    draft: &'a ModelDraft,
    windows: &'a BTreeMap<String, ModelWindow>,
    app_output_tokens: Option<usize>,
) -> impl Iterator<Item = (&'a str, &'a ModelWindow, Option<Limits>)> {
    draft.roster.entry_ids.iter().filter_map(move |id| {
        let window = windows.get(id)?;
        let limits = limits(
            draft.roster.compaction.get(id),
            window,
            app_output_tokens,
            &draft.compaction,
        );
        Some((id.as_str(), window, limits))
    })
}

/// The Compaction appointment and its backups, in order, that are text models of the roster.
/// An empty Compaction slot uses the System default (else the Modes default) and its backups.
fn compaction_candidates<'a>(
    roster: &'a AgentModels,
    windows: &'a BTreeMap<String, ModelWindow>,
) -> Vec<&'a str> {
    let Some(appointment) = std::iter::once(ModelRole::Compaction)
        .chain(ModelRole::Compaction.defaults().iter().copied())
        .find_map(|role| roster.roles.get(&role))
    else {
        return Vec::new();
    };
    let backups = roster
        .aliases
        .get(&appointment.entry_id)
        .map_or(&[][..], Vec::as_slice);
    std::iter::once(&appointment.entry_id)
        .chain(backups)
        .filter(|id| windows.contains_key(*id))
        .map(String::as_str)
        .collect()
}

/// Every reason `draft` cannot be published. The Model page shows the same list as warnings
/// while drafting; Publish is refused while it is not empty. `windows` holds the roster's
/// text models; `fixed_tokens` is the agent's measured fixed context (instructions, skills
/// and tool schemas).
pub fn publish_problems(
    draft: &ModelDraft,
    windows: &BTreeMap<String, ModelWindow>,
    defaults: &AppDefaults,
    fixed_tokens: usize,
) -> Vec<Problem> {
    let mut problems = Vec::new();
    let settings = &draft.compaction;
    let summary = settings.summary_tokens.unwrap_or(defaults.summary_tokens);
    let output = defaults.output_tokens;
    // As the runtime does, a block maximum with no reserve of its own raises the reserve.
    let reserve = settings.summary_reserve_tokens.unwrap_or_else(|| {
        defaults
            .summary_reserve_tokens
            .max(settings.max_summary_tokens.unwrap_or(0))
            .min(MAX_SUMMARY_RESERVE_BYTES / SETTING_BYTES_PER_TOKEN)
    });
    // Both defaults must name a text model of the roster.
    for (role, kind, text) in [
        (
            ModelRole::Standard,
            ProblemKind::ModesDefaultMissing,
            "Assign a Modes default: modes without their own model run on it.",
        ),
        (
            ModelRole::SystemDefault,
            ProblemKind::SystemDefaultMissing,
            "Assign a System default: system tasks without their own model run on it.",
        ),
    ] {
        let assigned = draft
            .roster
            .roles
            .get(&role)
            .is_some_and(|a| windows.contains_key(&a.entry_id));
        if !assigned {
            problems.push(Problem::new(kind, None, text.into()));
        }
    }
    // A Compaction model, or a default text model standing in for it, writes every fold the
    // running model may not write itself.
    let candidates = compaction_candidates(&draft.roster, windows);
    if candidates.is_empty() {
        problems.push(Problem::new(
            ProblemKind::CompactionMissing,
            None,
            "Choose a System default or a Compaction model: one writes every summary the \
             running model may not write itself."
                .into(),
        ));
    }
    for (id, window, limits) in roster_limits(draft, windows, output) {
        let name = &window.name;
        let Some(limits) = limits else {
            problems.push(Problem::new(
                ProblemKind::WindowUnknown,
                Some(id),
                format!("{name} has no known context window: set its ceiling."),
            ));
            continue;
        };
        // Each row: tail + summary < trigger <= fold point. A blank trigger is held at the fold
        // point and the ceiling at the model's limit, so only a row's own trigger can pass it.
        let tail = tail_tokens(&limits, settings, defaults);
        let floor = tail.saturating_add(summary);
        if limits.trigger_tokens <= floor {
            problems.push(Problem::new(
                ProblemKind::RowLimits,
                Some(id),
                format!(
                    "{name}: the summary trigger ({}) must be above the verbatim tail plus the \
                     summary allowance ({floor}).",
                    limits.trigger_tokens
                ),
            ));
        } else if limits.trigger_tokens > limits.fold_tokens {
            problems.push(Problem::new(
                ProblemKind::RowLimits,
                Some(id),
                format!(
                    "{name}: the summary trigger ({}) must not be above {}, {FOLD_PERCENT}% of \
                     the ceiling less the output reservation.",
                    limits.trigger_tokens, limits.fold_tokens
                ),
            ));
        } else {
            // Fixed context + merge threshold + tail + one minimum fold must fit under the trigger.
            let merge = merge_tokens(&limits, settings, defaults);
            let min_fold = settings.min_fold_tokens.unwrap_or(defaults.min_fold_tokens);
            let filled = filled_tokens(&limits, settings, defaults, fixed_tokens);
            if filled > limits.trigger_tokens {
                problems.push(Problem::new(
                    ProblemKind::FoldRoom,
                    Some(id),
                    format!(
                        "{name}: instructions, skills and tools ({fixed_tokens}), the merge \
                         threshold ({merge}), the verbatim tail ({tail}) and the minimum fold \
                         ({min_fold}) need {filled} tokens, more than its summary trigger of {}. \
                         Lower the tail or the merge threshold, or raise the trigger.",
                        limits.trigger_tokens
                    ),
                ));
            }
        }
        // Fixed context + verbatim tail + summary + its reserve + output must fit the ceiling.
        let needed = fixed_tokens
            .saturating_add(floor)
            .saturating_add(reserve)
            .saturating_add(limits.output_tokens);
        if needed > limits.ceiling_tokens {
            problems.push(Problem::new(
                ProblemKind::FixedContextTooLarge,
                Some(id),
                format!(
                    "{name}: instructions, skills and tools ({fixed_tokens}) plus the verbatim \
                     tail, summary allowance, summary reserve and output reservation need \
                     {needed} tokens, more than its {}-token ceiling.",
                    limits.ceiling_tokens
                ),
            ));
            continue;
        }
        // A run counts the fixed context and the summary reserve in bytes, at the model's own
        // bytes per token, and ends when they fill the largest request (#713).
        let ratio = window.assumed_bytes_per_token();
        let at_ratio = |tokens: usize| {
            (tokens.saturating_mul(SETTING_BYTES_PER_TOKEN) as f64 / ratio).ceil() as usize
        };
        let kept = at_ratio(fixed_tokens.saturating_add(reserve));
        if kept >= limits.input_tokens {
            problems.push(Problem::new(
                ProblemKind::FixedContextTooLarge,
                Some(id),
                format!(
                    "{name}: instructions, skills and tools plus the summary reserve can take \
                     {kept} tokens on this model, and one request holds {}, so a chat could stop \
                     with an error. Lower the output reservation, raise the ceiling if it is \
                     below the model's own limit, or turn off abilities the agent does not need.",
                    limits.input_tokens
                ),
            ));
        }
    }
    problems
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_raised_trigger_stops_at_the_fold_point() {
        let current = Limits {
            trigger_tokens: 60_000,
            ceiling_tokens: 108_000,
            output_tokens: 8_000,
            input_tokens: 100_000,
            fold_tokens: 98_000,
        };
        let mut row = ModelCompaction::default();
        raise_trigger(&mut row, Some(&current), 70_000);
        assert_eq!(
            (row.trigger_tokens, row.ceiling_tokens),
            (Some(70_000), None)
        );
        // A row's trigger can rise only to its fold point; its ceiling stays.
        raise_trigger(&mut row, Some(&current), 99_000);
        assert_eq!(
            (row.trigger_tokens, row.ceiling_tokens),
            (Some(98_000), None)
        );
        // A trigger already above the proposal stays.
        let mut high = ModelCompaction::default();
        raise_trigger(&mut high, Some(&current), 10_000);
        assert_eq!(high.trigger_tokens, Some(60_000));
        let mut unknown = ModelCompaction::default();
        raise_trigger(&mut unknown, None, 10_000);
        assert_eq!(unknown.trigger_tokens, Some(10_000));
    }
    use crate::model_selection::{Retired, RoleAssignment};

    fn window(name: &str, context: Option<usize>) -> ModelWindow {
        ModelWindow {
            name: name.into(),
            context_tokens: context,
            full_context_tokens: context,
            // As the settings count, so the sums below hold token for token.
            bytes_per_token: Some(SETTING_BYTES_PER_TOKEN as f64),
            ..Default::default()
        }
    }

    /// A 1M primary with a 200k backup and a 2M third model; `compaction` names the Compaction model if any.
    fn draft(compaction: Option<&str>) -> (ModelDraft, BTreeMap<String, ModelWindow>) {
        let mut roles = BTreeMap::from([
            (ModelRole::Standard, RoleAssignment::new("big")),
            (ModelRole::SystemDefault, RoleAssignment::new("big")),
        ]);
        if let Some(id) = compaction {
            roles.insert(ModelRole::Compaction, RoleAssignment::new(id));
        }
        let roster = AgentModels {
            retired_limits: Retired,
            efforts: BTreeMap::new(),
            agent_id: "agent".into(),
            owner_id: "owner".into(),
            entry_ids: vec!["big".into(), "small".into(), "huge".into()],
            roles,
            mode_models: BTreeMap::new(),
            aliases: BTreeMap::from([("big".into(), vec!["small".into()])]),
            compaction: BTreeMap::new(),
            revision: 1,
        };
        let windows = BTreeMap::from([
            ("big".into(), window("Big", Some(1_000_000))),
            ("small".into(), window("Small", Some(200_000))),
            ("huge".into(), window("Huge", Some(2_000_000))),
        ]);
        let draft = ModelDraft {
            roster,
            compaction: AgentCompaction::default(),
            entries: BTreeMap::new(),
            pending_keys: BTreeMap::new(),
        };
        (draft, windows)
    }

    const DEFAULTS: AppDefaults = AppDefaults {
        tail_percent: 15,
        tail_floor_tokens: 8_000,
        summary_tokens: 8_000,
        output_tokens: Some(64_000),
        summary_reserve_tokens: 0,
        merge_percent: 15,
        merge_floor_tokens: 8_000,
        min_fold_tokens: 8_000,
    };

    fn kinds(problems: &[Problem]) -> Vec<(ProblemKind, Option<&str>)> {
        problems
            .iter()
            .map(|p| (p.kind, p.entry_id.as_deref()))
            .collect()
    }

    fn wide() -> AgentCompaction {
        AgentCompaction::default()
    }

    #[test]
    fn threshold_tokens_match_the_runtime_bounds() {
        for set in [
            |c: &mut AgentCompaction, v| c.merge_floor_tokens = v,
            |c: &mut AgentCompaction, v| c.min_fold_tokens = v,
            |c: &mut AgentCompaction, v| c.tail_floor_tokens = v,
        ] {
            for (value, ok) in [
                (0, false),
                (1, true),
                (MAX_THRESHOLD_TOKENS, true),
                (MAX_THRESHOLD_TOKENS + 1, false),
            ] {
                let mut settings = AgentCompaction::default();
                set(&mut settings, Some(value));
                assert_eq!(settings.validate().is_ok(), ok, "{value}");
            }
        }
    }

    #[test]
    fn blank_triggers_are_shares_of_the_ceiling_stopped_at_the_fold_point() {
        let big = window("Big", Some(1_000_000));
        let limits = limits(None, &big, Some(64_000), &wide()).unwrap();
        assert_eq!(limits.output_tokens, 64_000);
        assert_eq!(limits.ceiling_tokens, 1_000_000);
        assert_eq!(limits.input_tokens, 936_000);
        assert_eq!(limits.fold_tokens, 917_280);
        assert_eq!(limits.trigger_tokens, 600_000);
        // The agent's trigger percentage replaces the 60% default, never past the fold point.
        let share = |percent| AgentCompaction {
            trigger_percent: Some(percent),
            ..wide()
        };
        let trigger = |settings: &AgentCompaction| {
            super::limits(None, &big, Some(64_000), settings)
                .unwrap()
                .trigger_tokens
        };
        assert_eq!(trigger(&share(90)), 900_000);
        assert_eq!(trigger(&share(95)), 917_280);
        // A row's own trigger wins.
        let row = ModelCompaction {
            trigger_tokens: Some(100_000),
            ..Default::default()
        };
        assert_eq!(
            super::limits(Some(&row), &big, None, &wide())
                .unwrap()
                .trigger_tokens,
            100_000
        );
    }

    #[test]
    fn the_agent_sets_one_ceiling_and_output_held_at_each_models_limits() {
        let settings = AgentCompaction {
            ceiling_tokens: Some(400_000),
            output_tokens: Some(100_000),
            ..wide()
        };
        let big = window("Big", Some(1_000_000));
        let at = super::limits(None, &big, Some(64_000), &settings).unwrap();
        assert_eq!(
            (
                at.ceiling_tokens,
                at.output_tokens,
                at.fold_tokens,
                at.trigger_tokens
            ),
            (400_000, 100_000, 294_000, 240_000)
        );
        // A smaller model runs at its own limit; its trigger stops at its fold point.
        let small = window("Small", Some(200_000));
        let below = super::limits(None, &small, Some(64_000), &settings).unwrap();
        assert_eq!(
            (
                below.ceiling_tokens,
                below.output_tokens,
                below.fold_tokens,
                below.trigger_tokens
            ),
            (200_000, 100_000, 98_000, 98_000)
        );
        // The published output maximum and the window both cap the reservation.
        let capped = ModelWindow {
            max_output_tokens: Some(32_000),
            ..big.clone()
        };
        assert_eq!(
            super::limits(None, &capped, Some(64_000), &wide())
                .unwrap()
                .output_tokens,
            32_000
        );
        let tiny = window("Tiny", Some(20_000));
        assert_eq!(
            super::limits(None, &tiny, None, &wide())
                .unwrap()
                .output_tokens,
            3_616
        );
        // A row's own ceiling applies, under the agent's; its output does not.
        let row = ModelCompaction {
            ceiling_tokens: Some(150_000),
            output_tokens: Some(32_000),
            ..Default::default()
        };
        let own = super::limits(Some(&row), &big, Some(64_000), &wide()).unwrap();
        assert_eq!((own.ceiling_tokens, own.output_tokens), (150_000, 64_000));
        let lower = AgentCompaction {
            ceiling_tokens: Some(120_000),
            ..wide()
        };
        let capped = super::limits(Some(&row), &big, Some(64_000), &lower).unwrap();
        assert_eq!(capped.ceiling_tokens, 120_000);
        // An unknown window needs the agent's ceiling.
        let unknown = window("Unknown", None);
        assert!(super::limits(None, &unknown, None, &wide()).is_none());
        assert_eq!(
            super::limits(None, &unknown, None, &settings)
                .unwrap()
                .ceiling_tokens,
            400_000
        );
    }

    #[test]
    fn a_published_input_limit_holds_the_largest_request() {
        // 400,000 context, 272,000 input, 128,000 output, at the default 64,000 reservation.
        let held = ModelWindow {
            max_output_tokens: Some(128_000),
            max_input_tokens: Some(272_000),
            ..window("Held", Some(400_000))
        };
        let at = super::limits(None, &held, Some(64_000), &wide()).unwrap();
        assert_eq!(
            (
                at.ceiling_tokens,
                at.output_tokens,
                at.input_tokens,
                at.fold_tokens,
                at.trigger_tokens
            ),
            (336_000, 64_000, 272_000, 266_560, 201_600)
        );
        // Without an input limit nothing changes: the request may fill the ceiling less output.
        let open = ModelWindow {
            max_input_tokens: None,
            ..held.clone()
        };
        let free = super::limits(None, &open, Some(64_000), &wide()).unwrap();
        assert_eq!(
            (free.ceiling_tokens, free.input_tokens, free.fold_tokens),
            (400_000, 336_000, 329_280)
        );
        // A hand-set higher ceiling, the row's or the agent's, cannot pass the input limit.
        let row = ModelCompaction {
            ceiling_tokens: Some(400_000),
            ..Default::default()
        };
        let own = super::limits(Some(&row), &held, Some(64_000), &wide()).unwrap();
        assert_eq!((own.ceiling_tokens, own.input_tokens), (336_000, 272_000));
        let agent = AgentCompaction {
            ceiling_tokens: Some(1_000_000),
            ..wide()
        };
        let wide_open = super::limits(None, &held, Some(64_000), &agent).unwrap();
        assert_eq!(wide_open.input_tokens, 272_000);
        // A lower ceiling still wins.
        let lower = AgentCompaction {
            ceiling_tokens: Some(200_000),
            ..wide()
        };
        let small = super::limits(None, &held, Some(64_000), &lower).unwrap();
        assert_eq!(
            (small.ceiling_tokens, small.input_tokens),
            (200_000, 136_000)
        );
    }

    #[test]
    fn a_rows_ceiling_may_pass_the_margin_but_not_the_full_limit() {
        let bridge = ModelWindow {
            context_tokens: Some(900_000),
            ..window("Bridge", Some(1_000_000))
        };
        let ceiling = |window: &ModelWindow, tokens| {
            let row = ModelCompaction {
                ceiling_tokens: tokens,
                ..Default::default()
            };
            super::limits(Some(&row), window, None, &wide())
                .unwrap()
                .ceiling_tokens
        };
        assert_eq!(ceiling(&bridge, None), 900_000);
        assert_eq!(ceiling(&bridge, Some(950_000)), 950_000);
        assert_eq!(ceiling(&bridge, Some(1_200_000)), 1_000_000);
        // No source gives a limit: the row's number stands over the assumed one.
        let assumed = ModelWindow {
            full_context_tokens: None,
            ..window("Assumed", Some(200_000))
        };
        assert_eq!(ceiling(&assumed, Some(500_000)), 500_000);
        // The catalog may pass the margin too, and an agent row only lowers what it sets.
        let catalog = ModelCompaction {
            ceiling_tokens: Some(950_000),
            ..Default::default()
        };
        let adopted = bridge.with_catalog(Some(&catalog));
        assert_eq!(ceiling(&adopted, None), 950_000);
        assert_eq!(ceiling(&adopted, Some(1_000_000)), 950_000);
        assert_eq!(ceiling(&adopted, Some(300_000)), 300_000);
    }

    #[test]
    fn the_tail_is_a_share_of_the_ceiling_with_a_floor() {
        let big = window("Big", Some(1_000_000));
        let at = limits(None, &big, Some(64_000), &wide()).unwrap();
        assert_eq!(tail_tokens(&at, &wide(), &DEFAULTS), 150_000);
        let tiny = window("Tiny", Some(40_000));
        let at = limits(None, &tiny, Some(64_000), &wide()).unwrap();
        assert_eq!(tail_tokens(&at, &wide(), &DEFAULTS), 8_000);
        let settings = AgentCompaction {
            ceiling_tokens: Some(400_000),
            tail_percent: Some(10),
            tail_floor_tokens: Some(20_000),
            ..wide()
        };
        let at = limits(None, &big, Some(64_000), &settings).unwrap();
        assert_eq!(tail_tokens(&at, &settings, &DEFAULTS), 40_000);
    }

    #[test]
    fn catalog_ceiling_caps_the_window_and_its_values_fill_blanks() {
        let catalog = ModelCompaction {
            ceiling_tokens: Some(200_000),
            output_tokens: Some(20_000),
            trigger_tokens: Some(100_000),
            cache_timeout_minutes: Some(15),
            ..Default::default()
        };
        let big = window("Big", Some(1_000_000)).with_catalog(Some(&catalog));
        assert_eq!(big.context_tokens, Some(200_000));
        let blank = limits(None, &big, Some(64_000), &wide()).unwrap();
        assert_eq!(
            (
                blank.ceiling_tokens,
                blank.output_tokens,
                blank.trigger_tokens
            ),
            (200_000, 20_000, 100_000)
        );
        assert_eq!(big.row(None).cache_timeout_minutes, Some(15));
        // The agent's lower ceiling applies; the catalog's output still caps the reservation.
        let lower = AgentCompaction {
            ceiling_tokens: Some(150_000),
            ..wide()
        };
        let own = limits(None, &big, None, &lower).unwrap();
        assert_eq!(
            (own.ceiling_tokens, own.output_tokens, own.trigger_tokens),
            (150_000, 20_000, 100_000)
        );
        // A catalog trigger above the lower ceiling's fold point is held there.
        let lowest = AgentCompaction {
            ceiling_tokens: Some(100_000),
            ..wide()
        };
        let held = limits(None, &big, None, &lowest).unwrap();
        assert_eq!((held.fold_tokens, held.trigger_tokens), (78_400, 78_400));
        // A catalog ceiling never raises a smaller window, and fills an unknown one.
        let small = window("Small", Some(100_000)).with_catalog(Some(&catalog));
        assert_eq!(small.context_tokens, Some(100_000));
        let unknown = window("Unknown", None).with_catalog(Some(&catalog));
        assert_eq!(unknown.context_tokens, Some(200_000));
        // Blank catalog limits change nothing.
        let plain = window("Plain", Some(100_000));
        assert_eq!(
            plain
                .clone()
                .with_catalog(Some(&ModelCompaction::default())),
            plain
        );
    }

    #[test]
    fn publish_requires_a_compaction_or_default_model_of_any_window() {
        // An empty Compaction slot uses the Default text model.
        let (mut missing, windows) = draft(None);
        assert!(publish_problems(&missing, &windows, &DEFAULTS, 10_000).is_empty());
        // Without usable defaults every warning stays.
        missing.roster.roles.clear();
        let all = [
            (ProblemKind::ModesDefaultMissing, None),
            (ProblemKind::SystemDefaultMissing, None),
            (ProblemKind::CompactionMissing, None),
        ];
        let problems = publish_problems(&missing, &windows, &DEFAULTS, 10_000);
        assert_eq!(kinds(&problems), all);
        missing
            .roster
            .roles
            .insert(ModelRole::Standard, RoleAssignment::new("gone"));
        let problems = publish_problems(&missing, &windows, &DEFAULTS, 10_000);
        assert_eq!(kinds(&problems), all);
        // An existing agent with only a Modes default: compaction runs, publish still asks
        // for a System default.
        missing
            .roster
            .roles
            .insert(ModelRole::Standard, RoleAssignment::new("big"));
        let problems = publish_problems(&missing, &windows, &DEFAULTS, 10_000);
        assert_eq!(
            kinds(&problems),
            [(ProblemKind::SystemDefaultMissing, None)]
        );
        // A 200k Compaction model need not hold the 2M model's ceiling.
        let (small, windows) = draft(Some("small"));
        assert!(publish_problems(&small, &windows, &DEFAULTS, 10_000).is_empty());
    }

    #[test]
    fn row_triggers_sit_between_the_tail_and_the_fold_point() {
        let (mut draft, windows) = draft(Some("huge"));
        let mut row = |trigger, ceiling| {
            draft.roster.compaction.insert(
                "small".into(),
                ModelCompaction {
                    trigger_tokens: trigger,
                    ceiling_tokens: ceiling,
                    ..Default::default()
                },
            );
            kinds(&publish_problems(&draft, &windows, &DEFAULTS, 10_000))
                .into_iter()
                .map(|(kind, id)| (kind, id.map(str::to_owned)))
                .collect::<Vec<_>>()
        };
        let small = || Some("small".to_owned());
        // 15% of the 200k ceiling (30k) plus the 8k summary allowance.
        assert_eq!(row(Some(38_000), None), [(ProblemKind::RowLimits, small())]);
        // 200k less 64k output leaves 136k of input; the run folds at 98% of it.
        assert_eq!(
            row(Some(140_000), None),
            [(ProblemKind::RowLimits, small())]
        );
        // 10k fixed + 30k merge threshold + 30k tail + 8k minimum fold.
        assert_eq!(row(Some(77_999), None), [(ProblemKind::FoldRoom, small())]);
        assert!(row(Some(78_000), None).is_empty());
        // A row's ceiling past the model's limit is held there; one too low for the trigger is
        // refused.
        assert!(row(Some(78_000), Some(210_000)).is_empty());
        assert_eq!(
            row(Some(78_000), Some(110_000)),
            [(ProblemKind::RowLimits, small())]
        );
        // A blank trigger past the fold point is held there, not refused.
        draft.roster.compaction.clear();
        draft.compaction.trigger_percent = Some(95);
        assert!(publish_problems(&draft, &windows, &DEFAULTS, 10_000).is_empty());
    }

    #[test]
    fn fixed_context_tail_summary_and_output_must_fit_every_ceiling() {
        let (mut draft, windows) = draft(Some("huge"));
        // Hardly any summaries, and a late trigger, so that only the ceiling is short.
        let defaults = AppDefaults {
            merge_percent: 1,
            merge_floor_tokens: 1,
            min_fold_tokens: 1,
            ..DEFAULTS
        };
        draft.compaction.trigger_percent = Some(95);
        // 200k window: 64k output + 30k tail + 8k summary leave 98k for the fixed context.
        assert!(publish_problems(&draft, &windows, &defaults, 98_000).is_empty());
        let problems = publish_problems(&draft, &windows, &defaults, 98_001);
        assert!(kinds(&problems).contains(&(ProblemKind::FixedContextTooLarge, Some("small"))));
        // The summary reserve takes its room too.
        let reserved = AppDefaults {
            summary_reserve_tokens: 1_000,
            ..defaults
        };
        assert!(publish_problems(&draft, &windows, &reserved, 97_000).is_empty());
        assert!(!publish_problems(&draft, &windows, &reserved, 97_001).is_empty());
        // A larger block maximum with no reserve of its own raises the reserve to hold it.
        let mut larger = draft.clone();
        larger.compaction.max_summary_tokens = Some(20_000);
        assert!(publish_problems(&larger, &windows, &reserved, 78_000).is_empty());
        assert!(!publish_problems(&larger, &windows, &reserved, 78_001).is_empty());
    }

    /// #713: a run counts bytes at the model's own ratio, so a small model whose tokens hold
    /// few bytes has less room than the settings' 4 bytes per token say.
    #[test]
    fn the_fixed_context_and_reserve_fit_at_the_models_own_ratio() {
        let (mut draft, mut windows) = draft(Some("huge"));
        let defaults = AppDefaults {
            output_tokens: Some(16_384),
            summary_reserve_tokens: 12_288,
            summary_tokens: 1_000,
            tail_floor_tokens: 1_000,
            merge_percent: 1,
            merge_floor_tokens: 1,
            min_fold_tokens: 1,
            ..DEFAULTS
        };
        draft.compaction.trigger_percent = Some(70);
        windows.insert("small".into(), window("Small", Some(57_600)));
        let mut found = |ratio: Option<f64>| {
            windows.get_mut("small").unwrap().bytes_per_token = ratio;
            kinds(&publish_problems(&draft, &windows, &defaults, 12_288))
                .iter()
                .map(|(kind, id)| (*kind, id.map(str::to_owned)))
                .collect::<Vec<_>>()
        };
        let refused = vec![(ProblemKind::FixedContextTooLarge, Some("small".to_owned()))];
        // 98,304 bytes: 24,576 tokens at 4 bytes, 44,684 at 2.2, of a 41,216-token request.
        assert!(found(Some(4.0)).is_empty());
        assert_eq!(found(Some(2.2)), refused);
        // No figure in the provider file: the cautious one.
        assert_eq!(found(None), refused);
    }

    /// A long tail used to pass: with full summary blocks every fold left the chat back at its
    /// trigger, so it folded again on almost every step.
    #[test]
    fn a_fold_must_leave_room_under_the_trigger() {
        let (mut draft, windows) = draft(Some("huge"));
        // The 200k model: 120k trigger, 30k fixed, 30k merge threshold, 8k minimum fold.
        let mut at = |tail: usize| {
            draft.compaction.tail_percent = Some(tail);
            let problems = publish_problems(&draft, &windows, &DEFAULTS, 30_000);
            problems
                .iter()
                .map(|p| (p.kind, p.entry_id.clone().unwrap_or_default()))
                .collect::<Vec<_>>()
        };
        assert!(at(26).is_empty());
        assert_eq!(at(27), [(ProblemKind::FoldRoom, "small".to_owned())]);
        // A smaller merge threshold or minimum fold makes the room.
        draft.compaction.merge_percent = Some(14);
        assert!(publish_problems(&draft, &windows, &DEFAULTS, 30_000).is_empty());
        draft.compaction.merge_percent = None;
        draft.compaction.min_fold_tokens = Some(6_000);
        assert!(publish_problems(&draft, &windows, &DEFAULTS, 30_000).is_empty());
        // Below its floor a merge threshold keeps the floor.
        draft.compaction.merge_percent = Some(1);
        draft.compaction.tail_percent = Some(38);
        assert!(publish_problems(&draft, &windows, &DEFAULTS, 30_000).is_empty());
        assert!(!publish_problems(&draft, &windows, &DEFAULTS, 30_001).is_empty());
    }

    /// An agent published with too long a tail keeps publishing other changes, but not a longer
    /// tail, and a model it adds is checked like any other.
    #[test]
    fn a_published_tail_past_the_limit_stands_until_it_grows() {
        let (mut published, windows) = draft(Some("huge"));
        published.compaction.tail_percent = Some(30);
        let check = |draft: &ModelDraft, published: &ModelDraft| {
            let mut problems = publish_problems(draft, &windows, &DEFAULTS, 30_000);
            allow_published_fold_room(&mut problems, draft, published, &windows, &DEFAULTS, 30_000);
            problems.len()
        };
        let mut draft = published.clone();
        assert_eq!(check(&draft, &published), 0);
        draft.compaction.tail_percent = Some(29);
        assert_eq!(check(&draft, &published), 0);
        draft.compaction.tail_percent = Some(31);
        assert_eq!(check(&draft, &published), 1);
        // The small model is new to this roster.
        draft.compaction.tail_percent = Some(30);
        published.roster.entry_ids.retain(|id| id != "small");
        assert_eq!(check(&draft, &published), 1);
    }

    #[test]
    fn unknown_windows_need_an_agent_ceiling() {
        let (mut draft, mut windows) = draft(Some("huge"));
        windows.insert("small".into(), window("Small", None));
        let problems = publish_problems(&draft, &windows, &DEFAULTS, 0);
        assert_eq!(
            kinds(&problems),
            [(ProblemKind::WindowUnknown, Some("small"))]
        );
        draft.compaction.ceiling_tokens = Some(150_000);
        assert!(publish_problems(&draft, &windows, &DEFAULTS, 0).is_empty());
    }

    #[test]
    fn models_without_text_take_no_part_and_rows_check_their_bounds() {
        let (mut draft, mut windows) = draft(Some("huge"));
        draft.roster.entry_ids.push("painter".into());
        assert!(publish_problems(&draft, &windows, &DEFAULTS, 0).is_empty());
        windows.insert("painter".into(), window("Painter", None));
        assert!(!publish_problems(&draft, &windows, &DEFAULTS, 0).is_empty());
        let row = ModelCompaction {
            cache_timeout_minutes: Some(0),
            ..Default::default()
        };
        assert!(row.validate().is_err());
        assert!(ModelCompaction::default().is_blank());
        let saved: ModelCompaction =
            serde_json::from_value(serde_json::json!({"summarizer":"compaction"})).unwrap();
        assert_eq!(saved.summarizer, ModelSummarizer::Compaction);
        assert_eq!(
            serde_json::to_value(&ModelCompaction::default()).unwrap(),
            serde_json::json!({})
        );
        let settings: AgentCompaction = serde_json::from_value(serde_json::json!({})).unwrap();
        assert!(settings.fold_when_cache_lost);
        for bad in [
            AgentCompaction {
                ceiling_tokens: Some(MIN_CEILING_TOKENS - 1),
                ..wide()
            },
            AgentCompaction {
                output_tokens: Some(1_023),
                ..wide()
            },
            AgentCompaction {
                max_summary_tokens: Some(MAX_SUMMARY_TOKENS + 1),
                ..wide()
            },
            AgentCompaction {
                summary_tokens: Some(9_000),
                max_summary_tokens: Some(8_000),
                ..wide()
            },
        ] {
            assert!(bad.validate().is_err(), "{bad:?}");
        }
        let good = AgentCompaction {
            ceiling_tokens: Some(400_000),
            output_tokens: Some(64_000),
            max_summary_tokens: Some(MAX_SUMMARY_TOKENS),
            merge_floor_tokens: Some(8_000),
            ..wide()
        };
        assert!(good.validate().is_ok());
    }

    /// Drafts saved before the slider card keep loading: the retired caps, summary input
    /// limit, tool-result preview and fold by tasks are read and dropped.
    #[test]
    fn retired_settings_load_and_are_dropped() {
        let settings: AgentCompaction = serde_json::from_value(serde_json::json!({
            "tail_tokens": 40_000, "merge_tokens": 50_000, "max_source_tokens": 100_000,
            "tool_result_preview_tokens": 2_048, "fold_tasks_retained": 2, "tail_percent": 10
        }))
        .unwrap();
        assert_eq!(settings.tail_percent, Some(10));
        let saved = serde_json::to_value(&settings).unwrap();
        for retired in [
            "tail_tokens",
            "merge_tokens",
            "max_source_tokens",
            "tool_result_preview_tokens",
            "fold_tasks_retained",
        ] {
            assert!(saved.get(retired).is_none(), "{retired}");
        }
    }
}
