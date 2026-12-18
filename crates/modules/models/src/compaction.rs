//! Per-model compaction limits, the agent-wide compaction settings, and the checks a Model page
//! draft must pass before it is published. Pure rules: callers supply model windows, app
//! defaults and the agent's fixed context.
use crate::model_selection::{AgentModels, ModelRole};
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use webagent_context_contracts::context_compaction::MAX_THRESHOLD_TOKENS;

/// Largest trigger, ceiling or output allowance a row may set, in tokens.
pub const MAX_TOKENS: usize = 10_000_000;
/// Longest prompt-cache timeout a row may set, in minutes (one day).
pub const MAX_CACHE_TIMEOUT_MINUTES: u64 = 1_440;
/// A blank trigger is this percent of the room the ceiling leaves for input.
pub const DEFAULT_TRIGGER_PERCENT: usize = 60;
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
    /// Summary trigger for rows with a blank trigger, as a percentage of each model's room for
    /// input; blank is [`DEFAULT_TRIGGER_PERCENT`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trigger_percent: Option<usize>,
    /// Verbatim tail cap: the most newest history a fold keeps word for word.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tail_tokens: Option<usize>,
    /// Verbatim tail as a percentage of each model's ceiling, between the floor and the cap.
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
    /// Merge threshold cap.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge_tokens: Option<usize>,
    /// Merge threshold as a percentage of each model's ceiling, at most the cap.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge_percent: Option<usize>,
    /// Minimum fold.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_fold_tokens: Option<usize>,
    /// Summary input limit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_source_tokens: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_result_preview_tokens: Option<usize>,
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
    /// Fold by tasks: finished tasks kept verbatim behind the current one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fold_tasks_retained: Option<usize>,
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
            tail_tokens: None,
            tail_percent: None,
            tail_floor_tokens: None,
            summary_tokens: None,
            max_summary_tokens: None,
            summary_reserve_tokens: None,
            merge_tokens: None,
            merge_percent: None,
            min_fold_tokens: None,
            max_source_tokens: None,
            tool_result_preview_tokens: None,
            retired_max_summary_bytes: crate::model_selection::Retired,
            retired_summary_reserve_bytes: crate::model_selection::Retired,
            retired_max_source_bytes: crate::model_selection::Retired,
            retired_tool_result_preview_bytes: crate::model_selection::Retired,
            keep_alive: None,
            fold_tasks_retained: None,
            fold_when_cache_lost: true,
        }
    }
}

/// Bytes per token for the agent-wide size settings: the page shows tokens, the runtime
/// policy keeps bytes.
pub const SETTING_BYTES_PER_TOKEN: usize = 4;

/// Most finished tasks fold-by-tasks keeps verbatim behind the current one.
pub const MAX_TASKS_RETAINED: usize = 9;

impl AgentCompaction {
    /// Each set value inside the app file's bounds; relations to model limits are publish checks.
    pub fn validate(&self) -> Result<()> {
        let within = |value: Option<usize>, range: std::ops::RangeInclusive<usize>| {
            value.is_none_or(|value| range.contains(&value))
        };
        if !within(self.trigger_percent, 10..=95)
            || !within(self.tail_tokens, 1..=MAX_TOKENS)
            || !within(self.tail_percent, 1..=90)
            // These three are copied into the runtime policy, whose own bound applies.
            || !within(self.tail_floor_tokens, 1..=MAX_THRESHOLD_TOKENS)
            || !within(self.summary_tokens, 1..=MAX_TOKENS)
            || !within(
                self.max_summary_tokens,
                1..=65_536 / SETTING_BYTES_PER_TOKEN,
            )
            || !within(
                self.summary_reserve_tokens,
                1..=65_536 / SETTING_BYTES_PER_TOKEN,
            )
            || !within(self.merge_tokens, 1..=MAX_THRESHOLD_TOKENS)
            || !within(self.merge_percent, 1..=90)
            || !within(self.min_fold_tokens, 1..=MAX_THRESHOLD_TOKENS)
            || !within(
                self.max_source_tokens,
                1..=4_194_304 / SETTING_BYTES_PER_TOKEN,
            )
            || !within(
                self.tool_result_preview_tokens,
                1_024 / SETTING_BYTES_PER_TOKEN..=65_536 / SETTING_BYTES_PER_TOKEN,
            )
            || !within(self.fold_tasks_retained, 0..=MAX_TASKS_RETAINED)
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
}

/// What the checks need to know about one text model of the roster.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ModelWindow {
    /// Display name, used in problem messages.
    pub name: String,
    /// The provider file's context window (input plus output); `None` when unlisted.
    pub context_tokens: Option<usize>,
    /// The provider file's output maximum, if it publishes one.
    pub max_output_tokens: Option<usize>,
    /// The Model Catalog's limits for an adopted catalog model (see [`ModelWindow::with_catalog`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub catalog: Option<ModelCompaction>,
}

impl ModelWindow {
    /// Apply the Model Catalog's limits for an adopted catalog model (owner decision
    /// 2026-12-12): the catalog's ceiling becomes the model's own limit, so an agent row may
    /// only lower it, and its other values fill the blanks of the agent's row ([`Self::row`]).
    pub fn with_catalog(mut self, catalog: Option<&ModelCompaction>) -> Self {
        let Some(catalog) = catalog.filter(|catalog| !catalog.is_blank()) else {
            return self;
        };
        if let Some(ceiling) = catalog.ceiling_tokens {
            self.context_tokens = Some(self.context_tokens.map_or(ceiling, |own| own.min(ceiling)));
        }
        self.catalog = Some(catalog.clone());
        self
    }

    /// An agent's row with the Model Catalog's values in its blanks. A trigger is relative to
    /// the ceiling, so a row that sets its own ceiling keeps its own trigger or the default.
    /// Who summarizes stays the agent's own choice.
    pub fn row(&self, row: Option<&ModelCompaction>) -> ModelCompaction {
        let mut row = row.cloned().unwrap_or_default();
        if let Some(catalog) = &self.catalog {
            if row.ceiling_tokens.is_none() {
                row.trigger_tokens = row.trigger_tokens.or(catalog.trigger_tokens);
            }
            row.output_tokens = row.output_tokens.or(catalog.output_tokens);
            row.cache_timeout_minutes = row.cache_timeout_minutes.or(catalog.cache_timeout_minutes);
        }
        row
    }
}

/// The app file's values for the settings a draft may leave blank.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AppDefaults {
    pub tail_tokens: usize,
    pub summary_tokens: usize,
    pub output_tokens: Option<usize>,
    /// Room each request keeps for the summary a fold adds.
    pub summary_reserve_tokens: usize,
}

/// One model's effective compaction limits, in tokens.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Limits {
    pub trigger_tokens: usize,
    /// The most one call may ever hold, request and reply together: the row's ceiling, else
    /// the model's context window. It stands in for the window everywhere.
    pub ceiling_tokens: usize,
    pub output_tokens: usize,
    /// The ceiling less the output allowance: the largest request.
    pub input_tokens: usize,
    /// Where the run stops to fold: `FOLD_PERCENT` of `input_tokens`.
    pub fold_tokens: usize,
}

/// A model's effective limits. The ceiling is the row's, else the context window; the output
/// allowance is capped by the model's published maximum and by the ceiling less 16,384
/// tokens; a blank trigger is `trigger_percent` (the agent's setting, else
/// [`DEFAULT_TRIGGER_PERCENT`]) of the ceiling less the output allowance. The window's Model
/// Catalog limits fill the row's blanks first. `None` when the window is unknown and the row
/// leaves the ceiling blank.
pub fn limits(
    row: Option<&ModelCompaction>,
    window: &ModelWindow,
    app_output_tokens: Option<usize>,
    trigger_percent: Option<usize>,
) -> Option<Limits> {
    let row = window.row(row);
    let ceiling = row.ceiling_tokens.or(window.context_tokens)?;
    let output = row
        .output_tokens
        .or(app_output_tokens)
        .unwrap_or(DEFAULT_OUTPUT_TOKENS)
        .min(window.max_output_tokens.unwrap_or(usize::MAX))
        .min(ceiling.saturating_sub(16_384).max(1_024));
    let input = ceiling.saturating_sub(output);
    Some(Limits {
        trigger_tokens: row
            .trigger_tokens
            .unwrap_or(input / 100 * trigger_percent.unwrap_or(DEFAULT_TRIGGER_PERCENT)),
        ceiling_tokens: ceiling,
        output_tokens: output,
        input_tokens: input,
        fold_tokens: input / 100 * FOLD_PERCENT,
    })
}

/// Raise a row's trigger to at least `tokens`, and its ceiling with it when the fold point
/// would fall below; `current` is the model's effective limits before (the fix a context
/// error proposes when the fixed context outgrew the trigger).
pub fn raise_trigger(row: &mut ModelCompaction, current: Option<&Limits>, tokens: usize) {
    let trigger = current.map_or(tokens, |limits| limits.trigger_tokens.max(tokens));
    row.trigger_tokens = Some(trigger);
    if current.is_none_or(|limits| limits.fold_tokens < trigger) {
        let output = current.map_or(DEFAULT_OUTPUT_TOKENS, |limits| limits.output_tokens);
        row.ceiling_tokens = Some((trigger * 100).div_ceil(FOLD_PERCENT) + output);
    }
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
    fn new(kind: ProblemKind, entry_id: Option<&str>, message: String) -> Self {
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
            draft.compaction.trigger_percent,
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
    let tail = settings.tail_tokens.unwrap_or(defaults.tail_tokens);
    let summary = settings.summary_tokens.unwrap_or(defaults.summary_tokens);
    let output = defaults.output_tokens;
    let reserve = settings
        .summary_reserve_tokens
        .unwrap_or(defaults.summary_reserve_tokens);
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
        // Each row: tail + summary < trigger <= fold point, and ceiling <= window.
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
        }
        if let Some(context) = window
            .context_tokens
            .filter(|context| limits.ceiling_tokens > *context)
        {
            problems.push(Problem::new(
                ProblemKind::RowLimits,
                Some(id),
                format!(
                    "{name}: the ceiling ({}) must not be above the model's own limit ({context}).",
                    limits.ceiling_tokens
                ),
            ));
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
        }
    }
    problems
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_raised_trigger_lifts_a_lower_ceiling_only() {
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
        raise_trigger(&mut row, Some(&current), 98_000);
        assert_eq!(
            (row.trigger_tokens, row.ceiling_tokens),
            (Some(98_000), None)
        );
        raise_trigger(&mut row, Some(&current), 99_000);
        assert_eq!(
            (row.trigger_tokens, row.ceiling_tokens),
            (Some(99_000), Some(101_021 + 8_000))
        );
        // A trigger already above the proposal stays.
        let mut high = ModelCompaction::default();
        raise_trigger(&mut high, Some(&current), 10_000);
        assert_eq!(high.trigger_tokens, Some(60_000));
        let mut unknown = ModelCompaction::default();
        raise_trigger(&mut unknown, None, 10_000);
        assert_eq!(
            (unknown.trigger_tokens, unknown.ceiling_tokens),
            (Some(10_000), Some(10_205 + DEFAULT_OUTPUT_TOKENS))
        );
    }
    use crate::model_selection::{Retired, RoleAssignment};

    fn window(name: &str, context: Option<usize>) -> ModelWindow {
        ModelWindow {
            name: name.into(),
            context_tokens: context,
            max_output_tokens: None,
            catalog: None,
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
        tail_tokens: 40_000,
        summary_tokens: 8_000,
        output_tokens: Some(64_000),
        summary_reserve_tokens: 0,
    };

    fn kinds(problems: &[Problem]) -> Vec<(ProblemKind, Option<&str>)> {
        problems
            .iter()
            .map(|p| (p.kind, p.entry_id.as_deref()))
            .collect()
    }

    #[test]
    fn blank_limits_are_shares_of_the_window_less_the_capped_output() {
        let big = window("Big", Some(1_000_000));
        let limits = limits(None, &big, Some(64_000), None).unwrap();
        assert_eq!(limits.output_tokens, 64_000);
        assert_eq!(limits.ceiling_tokens, 1_000_000);
        assert_eq!(limits.input_tokens, 936_000);
        assert_eq!(limits.trigger_tokens, 561_600);
        // The agent's trigger percentage replaces the 60% default for blank triggers.
        assert_eq!(
            super::limits(None, &big, Some(64_000), Some(90))
                .unwrap()
                .trigger_tokens,
            842_400
        );
        assert_eq!(limits.fold_tokens, 917_280);
        // A lower ceiling stands in for the window: output and trigger fit inside it.
        let row = ModelCompaction {
            ceiling_tokens: Some(150_000),
            output_tokens: Some(32_000),
            ..Default::default()
        };
        let capped = super::limits(Some(&row), &big, None, None).unwrap();
        assert_eq!(
            (
                capped.ceiling_tokens,
                capped.input_tokens,
                capped.fold_tokens
            ),
            (150_000, 118_000, 115_640)
        );
        assert_eq!(capped.trigger_tokens, 70_800);
        // The published output maximum and the window both cap the allowance.
        let capped = ModelWindow {
            max_output_tokens: Some(32_000),
            ..big.clone()
        };
        assert_eq!(
            super::limits(None, &capped, Some(64_000), None)
                .unwrap()
                .output_tokens,
            32_000
        );
        let tiny = window("Tiny", Some(20_000));
        assert_eq!(
            super::limits(None, &tiny, None, None)
                .unwrap()
                .output_tokens,
            3_616
        );
        // Row values win; an unknown window needs a ceiling.
        let row = ModelCompaction {
            trigger_tokens: Some(100_000),
            ..Default::default()
        };
        assert_eq!(
            super::limits(Some(&row), &big, None, None)
                .unwrap()
                .trigger_tokens,
            100_000
        );
        let unknown = window("Unknown", None);
        assert!(super::limits(Some(&row), &unknown, None, None).is_none());
        let both = ModelCompaction {
            ceiling_tokens: Some(150_000),
            ..row
        };
        assert_eq!(
            super::limits(Some(&both), &unknown, None, None)
                .unwrap()
                .ceiling_tokens,
            150_000
        );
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
        let blank = limits(None, &big, Some(64_000), None).unwrap();
        assert_eq!(
            (
                blank.ceiling_tokens,
                blank.output_tokens,
                blank.trigger_tokens
            ),
            (200_000, 20_000, 100_000)
        );
        assert_eq!(big.row(None).cache_timeout_minutes, Some(15));
        // The agent's own values win; its own ceiling takes the default trigger for it.
        let lower = ModelCompaction {
            ceiling_tokens: Some(150_000),
            ..Default::default()
        };
        let own = limits(Some(&lower), &big, None, None).unwrap();
        assert_eq!(
            (own.ceiling_tokens, own.output_tokens, own.trigger_tokens),
            (150_000, 20_000, 78_000)
        );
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
    fn rows_must_order_tail_trigger_fold_point_and_window() {
        let (mut draft, windows) = draft(Some("huge"));
        let mut row = |trigger, ceiling, output| {
            draft.roster.compaction.insert(
                "small".into(),
                ModelCompaction {
                    trigger_tokens: trigger,
                    ceiling_tokens: ceiling,
                    output_tokens: output,
                    ..Default::default()
                },
            );
            kinds(&publish_problems(&draft, &windows, &DEFAULTS, 10_000))
                .into_iter()
                .map(|(kind, id)| (kind, id.map(str::to_owned)))
                .collect::<Vec<_>>()
        };
        let small = || Some("small".to_owned());
        assert_eq!(
            row(Some(48_000), None, None),
            [(ProblemKind::RowLimits, small())]
        );
        // 200k less 64k output leaves 136k of input; the run folds at 98% of it.
        assert_eq!(
            row(Some(140_000), None, None),
            [(ProblemKind::RowLimits, small())]
        );
        // The ceiling may only lower the model's own limit.
        assert_eq!(
            row(Some(50_000), Some(210_000), None),
            [(ProblemKind::RowLimits, small())]
        );
        assert!(row(Some(50_000), Some(130_000), None).is_empty());
        assert!(row(Some(50_000), Some(160_000), Some(30_000)).is_empty());
    }

    #[test]
    fn fixed_context_tail_summary_and_output_must_fit_every_ceiling() {
        let (draft, windows) = draft(Some("huge"));
        // 200k window: 64k output + 48k tail and summary leave 88k for the fixed context.
        assert!(publish_problems(&draft, &windows, &DEFAULTS, 88_000).is_empty());
        let problems = publish_problems(&draft, &windows, &DEFAULTS, 88_001);
        assert!(kinds(&problems).contains(&(ProblemKind::FixedContextTooLarge, Some("small"))));
        // The summary reserve takes its room too.
        let reserved = AppDefaults {
            summary_reserve_tokens: 1_000,
            ..DEFAULTS
        };
        assert!(publish_problems(&draft, &windows, &reserved, 87_000).is_empty());
        assert!(!publish_problems(&draft, &windows, &reserved, 87_001).is_empty());
    }

    #[test]
    fn unknown_windows_need_explicit_limits() {
        let (mut draft, mut windows) = draft(Some("huge"));
        windows.insert("small".into(), window("Small", None));
        let problems = publish_problems(&draft, &windows, &DEFAULTS, 0);
        assert_eq!(
            kinds(&problems),
            [(ProblemKind::WindowUnknown, Some("small"))]
        );
        draft.roster.compaction.insert(
            "small".into(),
            ModelCompaction {
                trigger_tokens: Some(60_000),
                ceiling_tokens: Some(150_000),
                ..Default::default()
            },
        );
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
        let bad = AgentCompaction {
            fold_tasks_retained: Some(MAX_TASKS_RETAINED + 1),
            ..AgentCompaction::default()
        };
        assert!(bad.validate().is_err());
    }

    #[test]
    fn agent_thresholds_use_the_runtime_policy_bounds() {
        for (merge, fold, floor, ok) in [
            (Some(1), Some(1), Some(1), true),
            (
                Some(MAX_THRESHOLD_TOKENS),
                Some(MAX_THRESHOLD_TOKENS),
                Some(MAX_THRESHOLD_TOKENS),
                true,
            ),
            (Some(0), None, None, false),
            (None, Some(0), None, false),
            (Some(MAX_THRESHOLD_TOKENS + 1), None, None, false),
            (None, Some(MAX_THRESHOLD_TOKENS + 1), None, false),
            (None, None, Some(MAX_THRESHOLD_TOKENS + 1), false),
        ] {
            let settings = AgentCompaction {
                merge_tokens: merge,
                min_fold_tokens: fold,
                tail_floor_tokens: floor,
                ..AgentCompaction::default()
            };
            assert_eq!(settings.validate().is_ok(), ok, "{merge:?} {fold:?} {floor:?}");
        }
    }
}
