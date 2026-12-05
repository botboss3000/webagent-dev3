//! Per-model compaction limits, the agent-wide compaction settings, and the checks a Model page
//! draft must pass before it is published. Pure rules: callers supply model windows, app
//! defaults and the agent's fixed context.
use crate::model_selection::{AgentModels, ModelRole};
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Largest trigger, ceiling or output allowance a row may set, in tokens.
pub const MAX_TOKENS: usize = 1_000_000;
/// Longest prompt-cache timeout a row may set, in minutes (one day).
pub const MAX_CACHE_TIMEOUT_MINUTES: u64 = 1_440;
/// A blank trigger is this percent of the model's usable window.
pub const DEFAULT_TRIGGER_PERCENT: usize = 60;
/// A blank ceiling is this percent of the model's usable window.
pub const DEFAULT_CEILING_PERCENT: usize = 85;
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
    /// Verbatim tail: the newest history kept word for word after a fold.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tail_tokens: Option<usize>,
    /// Summary allowance.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary_tokens: Option<usize>,
    /// Summary block limit and its reserved room.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_summary_bytes: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary_reserve_bytes: Option<usize>,
    /// Merge threshold.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge_tokens: Option<usize>,
    /// Minimum fold.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_fold_tokens: Option<usize>,
    /// Summary input limit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_source_bytes: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_result_preview_bytes: Option<usize>,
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
            tail_tokens: None,
            summary_tokens: None,
            max_summary_bytes: None,
            summary_reserve_bytes: None,
            merge_tokens: None,
            min_fold_tokens: None,
            max_source_bytes: None,
            tool_result_preview_bytes: None,
            keep_alive: None,
            fold_tasks_retained: None,
            fold_when_cache_lost: true,
        }
    }
}

/// Most finished tasks fold-by-tasks keeps verbatim behind the current one.
pub const MAX_TASKS_RETAINED: usize = 9;

impl AgentCompaction {
    /// Each set value inside the app file's bounds; relations to model limits are publish checks.
    pub fn validate(&self) -> Result<()> {
        let within = |value: Option<usize>, range: std::ops::RangeInclusive<usize>| {
            value.is_none_or(|value| range.contains(&value))
        };
        if !within(self.tail_tokens, 1..=MAX_TOKENS)
            || !within(self.summary_tokens, 1..=MAX_TOKENS)
            || !within(self.max_summary_bytes, 1..=65_536)
            || !within(self.summary_reserve_bytes, 1..=65_536)
            || !within(self.merge_tokens, 0..=MAX_TOKENS)
            || !within(self.min_fold_tokens, 0..=MAX_TOKENS)
            || !within(self.max_source_bytes, 1..=4_194_304)
            || !within(self.tool_result_preview_bytes, 1_024..=65_536)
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
}

/// The app file's values for the settings a draft may leave blank.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AppDefaults {
    pub tail_tokens: usize,
    pub summary_tokens: usize,
    pub output_tokens: Option<usize>,
}

/// One model's effective compaction limits, in tokens.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Limits {
    pub trigger_tokens: usize,
    pub ceiling_tokens: usize,
    pub output_tokens: usize,
    /// Context window less the output allowance; `None` when the window is unknown.
    pub usable_tokens: Option<usize>,
}

/// A model's effective limits: row values, else a trigger of 60% and a ceiling of 85% of
/// (context window − output allowance). The output allowance is capped like the run loop
/// caps it: by the model's published maximum and by its window less 16,384 tokens. `None`
/// when the window is unknown and the row leaves the trigger or ceiling blank.
pub fn limits(
    row: Option<&ModelCompaction>,
    window: &ModelWindow,
    app_output_tokens: Option<usize>,
) -> Option<Limits> {
    let row = row.cloned().unwrap_or_default();
    let mut output = row
        .output_tokens
        .or(app_output_tokens)
        .unwrap_or(DEFAULT_OUTPUT_TOKENS)
        .min(window.max_output_tokens.unwrap_or(usize::MAX));
    if let Some(context) = window.context_tokens {
        output = output.min(context.saturating_sub(16_384).max(1_024));
    }
    let usable = window
        .context_tokens
        .map(|context| context.saturating_sub(output));
    let share = |percent: usize| usable.map(|usable| usable / 100 * percent);
    Some(Limits {
        trigger_tokens: row
            .trigger_tokens
            .or_else(|| share(DEFAULT_TRIGGER_PERCENT))?,
        ceiling_tokens: row
            .ceiling_tokens
            .or_else(|| share(DEFAULT_CEILING_PERCENT))?,
        output_tokens: output,
        usable_tokens: usable,
    })
}

/// Raise a row's trigger to at least `tokens`, and its ceiling with it when the ceiling would
/// fall below; `current` is the model's effective limits before (the fix a context error
/// proposes when the fixed context outgrew the trigger).
pub fn raise_trigger(row: &mut ModelCompaction, current: Option<&Limits>, tokens: usize) {
    let trigger = current.map_or(tokens, |limits| limits.trigger_tokens.max(tokens));
    row.trigger_tokens = Some(trigger);
    if current.is_none_or(|limits| limits.ceiling_tokens < trigger) {
        row.ceiling_tokens = Some(trigger);
    }
}

/// Which publish rule a problem breaks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProblemKind {
    /// No Compaction model is appointed.
    CompactionMissing,
    /// A Compaction candidate's window cannot hold the largest ceiling on the agent.
    CompactionTooSmall,
    /// A model's window is unknown and its row leaves the trigger or ceiling blank.
    WindowUnknown,
    /// Fixed context, verbatim tail, summary and output do not fit a model's window.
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
        let limits = limits(draft.roster.compaction.get(id), window, app_output_tokens);
        Some((id.as_str(), window, limits))
    })
}

/// The largest effective ceiling on the agent, capped by each model's usable window, and the
/// entry that has it; `None` when a text model's limits are unknown.
fn largest_ceiling(
    draft: &ModelDraft,
    windows: &BTreeMap<String, ModelWindow>,
    app_output_tokens: Option<usize>,
) -> Option<(String, usize)> {
    let mut largest: Option<(String, usize)> = None;
    for (id, _, limits) in roster_limits(draft, windows, app_output_tokens) {
        let limits = limits?;
        let ceiling = limits
            .ceiling_tokens
            .min(limits.usable_tokens.unwrap_or(usize::MAX));
        if largest.as_ref().is_none_or(|(_, most)| ceiling > *most) {
            largest = Some((id.to_owned(), ceiling));
        }
    }
    largest
}

/// The Compaction appointment and its backups, in order, that are text models of the roster.
fn compaction_candidates<'a>(
    roster: &'a AgentModels,
    windows: &'a BTreeMap<String, ModelWindow>,
) -> Vec<&'a str> {
    let Some(appointment) = roster.roles.get(&ModelRole::Compaction) else {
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

/// The window a Compaction model needs (D10): the largest effective ceiling on the agent plus
/// the effective summary allowance, so a fold of a full history and its summary both fit.
/// `None` when a text model's limits are unknown.
fn compaction_needed(
    draft: &ModelDraft,
    windows: &BTreeMap<String, ModelWindow>,
    defaults: &AppDefaults,
) -> Option<(String, usize)> {
    let summary = draft
        .compaction
        .summary_tokens
        .unwrap_or(defaults.summary_tokens);
    largest_ceiling(draft, windows, defaults.output_tokens)
        .map(|(largest, ceiling)| (largest, ceiling.saturating_add(summary)))
}

/// Whether `entry_id` and its backups could serve as this roster's Compaction model: each
/// one's window holds the largest effective ceiling of any text model on the agent plus the
/// summary allowance.
pub fn compaction_fits(
    draft: &ModelDraft,
    entry_id: &str,
    windows: &BTreeMap<String, ModelWindow>,
    defaults: &AppDefaults,
) -> bool {
    let Some((_, needed)) = compaction_needed(draft, windows, defaults) else {
        return false;
    };
    let backups = draft
        .roster
        .aliases
        .get(entry_id)
        .map_or(&[][..], Vec::as_slice);
    windows.contains_key(entry_id)
        && std::iter::once(entry_id)
            .chain(backups.iter().map(String::as_str))
            .filter_map(|id| windows.get(id))
            .all(|window| {
                window
                    .context_tokens
                    .is_some_and(|context| context >= needed)
            })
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
    // A Compaction model is required for every fold the running model may not write itself.
    let candidates = compaction_candidates(&draft.roster, windows);
    if candidates.is_empty() {
        problems.push(Problem::new(
            ProblemKind::CompactionMissing,
            None,
            "Appoint a Compaction model: it writes every summary the running model may not \
             write itself."
                .into(),
        ));
    }
    for (id, window, limits) in roster_limits(draft, windows, output) {
        let name = &window.name;
        let Some(limits) = limits else {
            problems.push(Problem::new(
                ProblemKind::WindowUnknown,
                Some(id),
                format!("{name} has no known context window: set its summary trigger and ceiling."),
            ));
            continue;
        };
        // Each row: tail + summary < trigger <= ceiling <= window - output.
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
        } else if limits.trigger_tokens > limits.ceiling_tokens {
            problems.push(Problem::new(
                ProblemKind::RowLimits,
                Some(id),
                format!(
                    "{name}: the summary trigger ({}) must not be above the ceiling ({}).",
                    limits.trigger_tokens, limits.ceiling_tokens
                ),
            ));
        } else if let Some(usable) = limits
            .usable_tokens
            .filter(|usable| limits.ceiling_tokens > *usable)
        {
            problems.push(Problem::new(
                ProblemKind::RowLimits,
                Some(id),
                format!(
                    "{name}: the ceiling ({}) must fit the context window less the output \
                     allowance ({usable}).",
                    limits.ceiling_tokens
                ),
            ));
        }
        // Fixed context + verbatim tail + summary + output must fit the model's window.
        if let Some(context) = window.context_tokens {
            let needed = fixed_tokens
                .saturating_add(floor)
                .saturating_add(limits.output_tokens);
            if needed > context {
                problems.push(Problem::new(
                    ProblemKind::FixedContextTooLarge,
                    Some(id),
                    format!(
                        "{name}: instructions, skills and tools ({fixed_tokens}) plus the \
                         verbatim tail, summary allowance and output allowance need {needed} \
                         tokens, more than its {context}-token window."
                    ),
                ));
            }
        }
    }
    // Each Compaction candidate must hold the largest ceiling on the agent and the summary.
    if !candidates.is_empty() {
        if let Some((largest, needed)) = compaction_needed(draft, windows, defaults) {
            let largest = &windows[&largest].name;
            for id in candidates {
                let window = &windows[id];
                if window.context_tokens.is_none_or(|context| context < needed) {
                    let size = window
                        .context_tokens
                        .map_or_else(|| "an unknown".to_owned(), |c| format!("a {c}-token"));
                    problems.push(Problem::new(
                        ProblemKind::CompactionTooSmall,
                        Some(id),
                        format!(
                            "Compaction model {} has {size} window, too small for the largest \
                             ceiling on this agent plus the summary allowance ({needed} tokens: \
                             {largest}'s ceiling and {summary} for the summary).",
                            window.name
                        ),
                    ));
                }
            }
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
            ceiling_tokens: 85_000,
            output_tokens: 8_000,
            usable_tokens: Some(100_000),
        };
        let mut row = ModelCompaction::default();
        raise_trigger(&mut row, Some(&current), 70_000);
        assert_eq!(
            (row.trigger_tokens, row.ceiling_tokens),
            (Some(70_000), None)
        );
        raise_trigger(&mut row, Some(&current), 90_000);
        assert_eq!(
            (row.trigger_tokens, row.ceiling_tokens),
            (Some(90_000), Some(90_000))
        );
        // A trigger already above the proposal stays.
        let mut high = ModelCompaction::default();
        raise_trigger(&mut high, Some(&current), 10_000);
        assert_eq!(high.trigger_tokens, Some(60_000));
        let mut unknown = ModelCompaction::default();
        raise_trigger(&mut unknown, None, 10_000);
        assert_eq!(
            (unknown.trigger_tokens, unknown.ceiling_tokens),
            (Some(10_000), Some(10_000))
        );
    }
    use crate::model_selection::{Retired, RoleAssignment};

    fn window(name: &str, context: Option<usize>) -> ModelWindow {
        ModelWindow {
            name: name.into(),
            context_tokens: context,
            max_output_tokens: None,
        }
    }

    /// A 1M primary with a 200k backup and a 2M third model; `compaction` names the Compaction model if any.
    fn draft(compaction: Option<&str>) -> (ModelDraft, BTreeMap<String, ModelWindow>) {
        let mut roles = BTreeMap::from([(ModelRole::Standard, RoleAssignment::new("big"))]);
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
        let limits = limits(None, &big, Some(64_000)).unwrap();
        assert_eq!(limits.output_tokens, 64_000);
        assert_eq!(limits.usable_tokens, Some(936_000));
        assert_eq!(limits.trigger_tokens, 561_600);
        assert_eq!(limits.ceiling_tokens, 795_600);
        // The published output maximum and the window both cap the allowance.
        let capped = ModelWindow {
            max_output_tokens: Some(32_000),
            ..big.clone()
        };
        assert_eq!(
            super::limits(None, &capped, Some(64_000))
                .unwrap()
                .output_tokens,
            32_000
        );
        let tiny = window("Tiny", Some(20_000));
        assert_eq!(
            super::limits(None, &tiny, None).unwrap().output_tokens,
            3_616
        );
        // Row values win; an unknown window needs both trigger and ceiling.
        let row = ModelCompaction {
            trigger_tokens: Some(100_000),
            ..Default::default()
        };
        assert_eq!(
            super::limits(Some(&row), &big, None)
                .unwrap()
                .trigger_tokens,
            100_000
        );
        let unknown = window("Unknown", None);
        assert!(super::limits(Some(&row), &unknown, None).is_none());
        let both = ModelCompaction {
            ceiling_tokens: Some(150_000),
            ..row
        };
        assert_eq!(
            super::limits(Some(&both), &unknown, None)
                .unwrap()
                .usable_tokens,
            None
        );
    }

    #[test]
    fn publish_requires_a_compaction_model_that_holds_the_largest_ceiling() {
        let (missing, windows) = draft(None);
        let problems = publish_problems(&missing, &windows, &DEFAULTS, 10_000);
        assert_eq!(kinds(&problems), [(ProblemKind::CompactionMissing, None)]);
        // A 200k Compaction model cannot hold the 2M model's ceiling.
        let (small, windows) = draft(Some("small"));
        let problems = publish_problems(&small, &windows, &DEFAULTS, 10_000);
        assert_eq!(
            kinds(&problems),
            [(ProblemKind::CompactionTooSmall, Some("small"))]
        );
        assert!(problems[0].message.contains("Huge"), "{problems:?}");
        // The largest model holds every ceiling, including its own.
        let (huge, windows) = draft(Some("huge"));
        assert!(publish_problems(&huge, &windows, &DEFAULTS, 10_000).is_empty());
        // Each backup of the Compaction model must hold it too: big's backup is small.
        let (mut big, windows) = draft(Some("big"));
        big.roster.entry_ids.retain(|id| id != "huge");
        let problems = publish_problems(&big, &windows, &DEFAULTS, 10_000);
        assert_eq!(
            kinds(&problems),
            [(ProblemKind::CompactionTooSmall, Some("small"))]
        );
        assert!(!compaction_fits(&big, "big", &windows, &DEFAULTS));
        big.roster.aliases.clear();
        assert!(compaction_fits(&big, "big", &windows, &DEFAULTS));
        assert!(publish_problems(&big, &windows, &DEFAULTS, 10_000).is_empty());
    }

    /// D10 leaves room for the summary: a Compaction window equal to the largest ceiling is too
    /// small, one that also holds the summary allowance fits.
    #[test]
    fn the_compaction_window_also_holds_the_summary_allowance() {
        let (mut draft, mut windows) = draft(Some("small"));
        draft.roster.entry_ids.retain(|id| id != "huge");
        draft.roster.aliases.clear();
        draft.roster.compaction.insert(
            "big".into(),
            ModelCompaction {
                trigger_tokens: Some(150_000),
                ceiling_tokens: Some(195_000),
                ..Default::default()
            },
        );
        windows.insert("small".into(), window("Small", Some(195_000)));
        assert!(!compaction_fits(&draft, "small", &windows, &DEFAULTS));
        let problems = publish_problems(&draft, &windows, &DEFAULTS, 10_000);
        assert_eq!(
            kinds(&problems),
            [(ProblemKind::CompactionTooSmall, Some("small"))]
        );
        assert!(
            problems[0].message.contains("203000 tokens"),
            "{problems:?}"
        );
        windows.insert("small".into(), window("Small", Some(203_000)));
        assert!(compaction_fits(&draft, "small", &windows, &DEFAULTS));
        // The draft's own summary allowance counts, not the app default.
        draft.compaction.summary_tokens = Some(10_000);
        assert!(!compaction_fits(&draft, "small", &windows, &DEFAULTS));
    }

    #[test]
    fn rows_must_order_tail_trigger_ceiling_and_window() {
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
        assert_eq!(
            row(Some(90_000), Some(80_000), None),
            [(ProblemKind::RowLimits, small())]
        );
        // 200k less 64k output leaves 136k for the ceiling.
        assert_eq!(
            row(Some(50_000), Some(140_000), None),
            [(ProblemKind::RowLimits, small())]
        );
        assert!(row(Some(50_000), Some(130_000), None).is_empty());
        assert!(row(Some(50_000), Some(160_000), Some(30_000)).is_empty());
    }

    #[test]
    fn fixed_context_tail_summary_and_output_must_fit_every_window() {
        let (draft, windows) = draft(Some("huge"));
        // 200k window: 64k output + 48k tail and summary leave 88k for the fixed context.
        assert!(publish_problems(&draft, &windows, &DEFAULTS, 88_000).is_empty());
        let problems = publish_problems(&draft, &windows, &DEFAULTS, 88_001);
        assert!(kinds(&problems).contains(&(ProblemKind::FixedContextTooLarge, Some("small"))));
    }

    #[test]
    fn unknown_windows_need_explicit_limits_and_never_serve_compaction() {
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
                ceiling_tokens: Some(90_000),
                ..Default::default()
            },
        );
        assert!(publish_problems(&draft, &windows, &DEFAULTS, 0).is_empty());
        draft
            .roster
            .roles
            .insert(ModelRole::Compaction, RoleAssignment::new("small"));
        assert_eq!(
            kinds(&publish_problems(&draft, &windows, &DEFAULTS, 0)),
            [(ProblemKind::CompactionTooSmall, Some("small"))]
        );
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
}
