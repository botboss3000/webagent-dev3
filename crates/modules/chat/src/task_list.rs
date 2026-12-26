//! Session task list rules: one list per session, split into sections of steps. A write
//! adds or updates one section by id (as `main_notes_write` does for an entry); the list's
//! content is the agent's or user's claim about the work, never verified evidence.
use anyhow::{anyhow, bail, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The task list's texts (`prompts/task_list.json`, read live).
const TEXTS_FILE: &str = "config/configuration/prompts/task_list.json";
/// The same file as built, used only when the live one is missing or invalid.
const PACKAGED_TEXTS: &str =
    include_str!("../../../../config/configuration/prompts/task_list.json");

/// Sections one session's list keeps; a new one takes the place of the oldest closed one.
pub const MAX_SECTIONS: usize = 64;
/// Steps one section keeps, cancelled ones included.
pub const MAX_STEPS: usize = 32;
/// Evidence result ids one step keeps.
const MAX_EVIDENCE: usize = 16;

/// Status of a section or step; the same words Main Notes uses for its entries.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// `pending`, the plan checklist's word for a step not yet started, means open.
    #[default]
    #[serde(alias = "pending")]
    Open,
    InProgress,
    Blocked,
    Done,
    Cancelled,
}

impl Status {
    fn word(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::InProgress => "in_progress",
            Self::Blocked => "blocked",
            Self::Done => "done",
            Self::Cancelled => "cancelled",
        }
    }
    /// Whether work on it is still expected (open or in progress).
    #[must_use]
    pub fn unfinished(self) -> bool {
        matches!(self, Self::Open | Self::InProgress)
    }
}

/// Who asked for a section's work.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    User,
    #[default]
    Agent,
}

/// One step of a section. `started_at` and `finished_at` (milliseconds) bound the tool
/// calls made while it was in progress, which are its evidence unless `evidence` narrows it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct Step {
    pub id: String,
    pub label: String,
    pub status: Status,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub outcome: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<u64>,
    /// The user requests (`u7`) this step answers.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub requests: Vec<String>,
    /// Whether the app added it to close out the section's docs (see [`sync_closeout`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub closeout: bool,
}

/// One piece of work: a user request or the agent's own investigation.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct Section {
    pub id: String,
    pub title: String,
    pub origin: Origin,
    pub status: Status,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub summary: String,
    pub steps: Vec<Step>,
    /// The number the next new step gets.
    pub next_step: u32,
    /// Whether an approved plan created it; its progress then also updates the plan.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub plan: bool,
    /// The session artifact id of the plan that created it (`plan-2`); absent on sections
    /// seeded before plans were numbered, which keep the single `plan` artifact.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan_id: Option<String>,
    /// The user requests (`u7`) this section answers.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub requests: Vec<String>,
    /// Docs the work opened or changed, which its closeout step settles.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub docs: Vec<Doc>,
    /// The session this section was carried over from by a fork (#390): it is that chat's
    /// work, kept here as read-only history, never this chat's open work.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inherited_from: Option<String>,
}

/// What became of a doc a section's work opened or changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Updated,
    Archived,
    Deleted,
    Unchanged,
}

impl Decision {
    fn word(self) -> &'static str {
        match self {
            Self::Updated => "updated",
            Self::Archived => "archived",
            Self::Deleted => "deleted",
            Self::Unchanged => "unchanged",
        }
    }
}

/// A doc a section's work opened or changed, which its closeout step settles.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct Doc {
    /// Where it lives: `app` (the app's `docs/`), `user`, `workspace` or `external`.
    pub scope: String,
    /// Its path or URL.
    pub path: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub edited: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<Decision>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub reason: String,
}

/// Where a doc can live.
const DOC_SCOPES: &[&str] = &["app", "user", "workspace", "external"];
/// Docs one section keeps.
const MAX_DOCS: usize = 16;

/// A session's task list at one revision.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct List {
    pub revision: u64,
    pub sections: Vec<Section>,
    /// The number the next new section gets.
    pub next_section: u32,
    /// User requests the agent decided need no task, each with its reason.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub set_aside: Vec<SetAside>,
}

/// A user request set aside: it needs no task, for the stated reason.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SetAside {
    pub request: String,
    pub reason: String,
}

/// The section part of a write: `id` names an existing section, otherwise a new one.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SectionWrite {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub origin: Option<Origin>,
    #[serde(default)]
    pub notes: Option<String>,
    #[serde(default)]
    pub status: Option<Status>,
    #[serde(default)]
    pub summary: Option<String>,
    /// User requests (`u7`) this section answers, added to those it cites.
    #[serde(default)]
    pub requests: Option<Vec<String>>,
}

/// One doc of a write: adds the doc at `path` to the section, or records its decision.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DocWrite {
    pub path: String,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub decision: Option<Decision>,
    #[serde(default)]
    pub reason: Option<String>,
}

/// One step of a write: `id` names an existing step of the section, otherwise a new one.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StepWrite {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub status: Option<Status>,
    #[serde(default)]
    pub outcome: Option<String>,
    #[serde(default)]
    pub evidence: Option<Vec<String>>,
    /// User requests (`u7`) this step answers, added to those it cites.
    #[serde(default)]
    pub requests: Option<Vec<String>>,
}

/// One write: a section and the steps to add or change in it (steps left out are
/// untouched), and user requests to set aside or bring back. A write may only set aside
/// or restore requests and leave out the section.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Write {
    #[serde(default)]
    pub section: SectionWrite,
    #[serde(default)]
    pub steps: Vec<StepWrite>,
    /// Docs to add to the section or decide.
    #[serde(default)]
    pub docs: Vec<DocWrite>,
    #[serde(default)]
    pub set_aside: Vec<SetAside>,
    /// Set-aside requests to make unfiled again (the user's undo in the Tasks panel).
    #[serde(default)]
    pub restore: Vec<String>,
    /// Set only by the server when an approved plan seeds the section.
    #[serde(skip)]
    pub plan: bool,
    /// Set only by the server: the artifact id of the plan that seeds the section.
    #[serde(skip)]
    pub plan_id: Option<String>,
}

fn text(value: &str, min: usize, max: usize, what: &str) -> Result<String> {
    let value = value.trim();
    if value.len() < min
        || value.len() > max
        || value
            .chars()
            .any(|ch| ch.is_control() && ch != '\n' && ch != '\t')
    {
        bail!("{what} needs {min}..{max} bytes without control characters");
    }
    Ok(value.to_owned())
}

/// `value` trimmed and cut to at most `max` bytes at a character boundary, with `…` when
/// cut, so an over-long outcome or summary is kept instead of costing a retry.
fn cut(value: &str, max: usize) -> String {
    let value = value.trim();
    if value.len() <= max {
        return value.to_owned();
    }
    let mut end = max.saturating_sub('…'.len_utf8());
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", value[..end].trim_end())
}

/// A user request label: `u` and its number (`u7`).
fn request_label(label: &str) -> Result<String> {
    let digits = label.strip_prefix('u').unwrap_or("");
    if digits.is_empty()
        || digits.len() > 6
        || digits.starts_with('0')
        || !digits.bytes().all(|b| b.is_ascii_digit())
    {
        bail!("{label:?} is not a request label; use the u-labels the list names (u7)");
    }
    Ok(label.to_owned())
}

/// Add `labels` to `cited`, each once; the labels newly added.
fn cite(cited: &mut Vec<String>, labels: Vec<String>) -> Result<Vec<String>> {
    if labels.len() > MAX_EVIDENCE {
        bail!("One write cites at most {MAX_EVIDENCE} requests per section or step");
    }
    let mut added = Vec::new();
    for label in labels {
        let label = request_label(&label)?;
        if !cited.contains(&label) {
            cited.push(label.clone());
            added.push(label);
        }
    }
    Ok(added)
}

fn evidence(ids: Vec<String>) -> Result<Vec<String>> {
    if ids.len() > MAX_EVIDENCE {
        bail!("A step keeps at most {MAX_EVIDENCE} evidence ids");
    }
    ids.iter()
        .map(|id| text(id, 1, 128, "An evidence id"))
        .collect()
}

/// Whether `section` is this chat's open work: open, and not inherited from a fork's parent.
fn owned_open(section: &Section) -> bool {
    section.status == Status::Open && section.inherited_from.is_none()
}

/// The open sections of `list` by id and title, for a refusal that names a wrong id.
fn open_sections(list: &List) -> String {
    let open = list
        .sections
        .iter()
        .filter(|section| owned_open(section))
        .map(|section| format!("{} \"{}\"", section.id, section.title))
        .collect::<Vec<_>>();
    if open.is_empty() {
        "No section is open.".to_owned()
    } else {
        format!("Open sections: {}.", open.join(", "))
    }
}

/// Apply `write` to `list` at time `now` (milliseconds): the next revision and one line per
/// change, or why the write is refused. Nothing changes unless every part is valid.
pub fn apply(list: &List, mut write: Write, now: u64) -> Result<(List, Vec<String>)> {
    // An empty summary on a patch means "leave it alone", like an omitted one.
    write.section.summary = write
        .section
        .summary
        .filter(|summary| !summary.trim().is_empty());
    let mut next = list.clone();
    next.revision = list
        .revision
        .checked_add(1)
        .ok_or_else(|| anyhow!("Task list revision exhausted"))?;
    let mut changes = Vec::new();
    for label in &write.restore {
        let label = request_label(label)?;
        let before = next.set_aside.len();
        next.set_aside.retain(|aside| aside.request != label);
        if next.set_aside.len() == before {
            bail!("{label} is not set aside");
        }
        changes.push(format!("{label} restored"));
    }
    for aside in write.set_aside {
        let request = request_label(&aside.request)?;
        let reason = text(&aside.reason, 3, 200, "A set-aside reason")?;
        next.set_aside.retain(|old| old.request != request);
        changes.push(format!("{request} set aside: {reason}"));
        next.set_aside.push(SetAside { request, reason });
    }
    let section_part = write.section.id.is_some()
        || write.section.title.is_some()
        || write.section.origin.is_some()
        || write.section.notes.is_some()
        || write.section.status.is_some()
        || write.section.summary.is_some()
        || write.section.requests.is_some()
        || !write.steps.is_empty()
        || !write.docs.is_empty();
    if !section_part {
        if changes.is_empty() {
            bail!("The write changes nothing");
        }
        return Ok((next, changes));
    }
    // An id the list does not know, given with a title, is a new section: the server picks
    // its id, so a guessed id costs no retry.
    let found = write
        .section
        .id
        .as_deref()
        .and_then(|id| next.sections.iter().position(|section| section.id == id));
    let existing = found.is_some();
    let index = match (found, write.section.id.as_deref()) {
        (Some(index), _) => index,
        (None, Some(id)) if write.section.title.is_none() => {
            bail!(
                "No section {id}. {} Give an existing id to change that section, or a title \
                 (and no id) to start a new one",
                open_sections(&next)
            )
        }
        (None, _) => {
            while next.sections.len() >= MAX_SECTIONS {
                match drop_oldest_closed(&mut next) {
                    Some(line) => changes.push(line),
                    None => bail!(
                        "This session's list keeps {MAX_SECTIONS} sections and none is closed; \
                         close one first"
                    ),
                }
            }
            let title = write
                .section
                .title
                .as_deref()
                .ok_or_else(|| anyhow!("A new section needs a title; to change an existing section, give its id (section: {{\"id\": \"s3\"}})"))?;
            next.next_section += 1;
            let section = Section {
                id: format!("s{}", next.next_section),
                title: text(title, 3, 120, "A section title")?,
                origin: write.section.origin.unwrap_or_default(),
                status: Status::Open,
                notes: String::new(),
                summary: String::new(),
                steps: Vec::new(),
                next_step: 0,
                plan: write.plan,
                plan_id: write.plan_id.clone(),
                requests: Vec::new(),
                docs: Vec::new(),
                inherited_from: None,
            };
            changes.push(format!("{} added: {}", section.id, section.title));
            next.sections.push(section);
            next.sections.len() - 1
        }
    };
    let section = &mut next.sections[index];
    if let Some(parent) = &section.inherited_from {
        bail!(
            "{} belongs to the chat this one was forked from ({parent}); it is history here and \
             that chat answers for it. Start a new section (a title, no id) for your own work, \
             citing the request",
            section.id
        );
    }
    if existing {
        if let Some(title) = write.section.title.as_deref() {
            section.title = text(title, 3, 120, "A section title")?;
            changes.push(format!("{} renamed: {}", section.id, section.title));
        }
        if write
            .section
            .origin
            .is_some_and(|origin| origin != section.origin)
        {
            bail!("A section's origin cannot change");
        }
    }
    if let Some(notes) = write.section.notes.as_deref() {
        section.notes = text(notes, 0, 1200, "Section notes")?;
        changes.push(format!("{} notes updated", section.id));
    }
    let mut cited = Vec::new();
    if let Some(labels) = write.section.requests {
        let added = cite(&mut section.requests, labels)?;
        if !added.is_empty() {
            changes.push(format!("{} cites {}", section.id, added.join(", ")));
        }
        cited.extend(added);
    }
    // Reopening comes before docs and steps, so one write can reopen a section and change it.
    if existing
        && section.status != Status::Open
        && matches!(
            write.section.status,
            Some(Status::Open | Status::InProgress)
        )
    {
        set_section_status(section, Status::Open, now)?;
        changes.push(format!("{} {}", section.id, Status::Open.word()));
    }
    // Decisions first, so the same write can finish the closeout step.
    for doc in write.docs {
        changes.push(write_doc(section, doc)?);
    }
    for step in write.steps {
        let labels = step.requests.clone();
        let (index, line) = write_step(section, step, now)?;
        changes.push(line);
        if let Some(labels) = labels {
            let step = &mut section.steps[index];
            let added = cite(&mut step.requests, labels)?;
            if !added.is_empty() {
                changes.push(format!("{} cites {}", step.id, added.join(", ")));
            }
            cited.extend(added);
        }
    }
    changes.extend(sync_closeout(section, now));
    if let Some(summary) = write.section.summary.as_deref() {
        section.summary = text(&cut(summary, 1200), 20, 1200, "A section summary")
            .map_err(|error| anyhow!("{error}; omit `summary` to leave it unchanged"))?;
    }
    // A section is open, done or cancelled; `in_progress` on a section means open.
    if let Some(status) = write
        .section
        .status
        .map(|status| {
            if status == Status::InProgress {
                Status::Open
            } else {
                status
            }
        })
        .filter(|status| *status != section.status)
    {
        set_section_status(section, status, now)?;
        changes.push(format!("{} {}", section.id, status.word()));
    } else if section.status == Status::Done && write.section.summary.is_some() {
        changes.push(format!("{} summary updated", section.id));
    }
    // A cited request is no longer set aside.
    next.set_aside
        .retain(|aside| !cited.contains(&aside.request));
    if changes.is_empty() {
        bail!("The write changes nothing");
    }
    Ok((next, changes))
}

/// Take the oldest closed section off `list`; its change line, or `None` when none is closed.
/// Requests only it cited become set aside, so they never count as unanswered again.
pub fn drop_oldest_closed(list: &mut List) -> Option<String> {
    let index = list
        .sections
        .iter()
        .position(|section| matches!(section.status, Status::Done | Status::Cancelled))?;
    let section = list.sections.remove(index);
    let labels = section
        .steps
        .into_iter()
        .flat_map(|step| step.requests)
        .chain(section.requests);
    for request in labels {
        let kept = cited(list).contains(request.as_str())
            || list.set_aside.iter().any(|aside| aside.request == request);
        if !kept {
            let reason = format!("handled in {}, which left the list", section.id);
            list.set_aside.push(SetAside { request, reason });
        }
    }
    Some(format!(
        "{} left the list (oldest closed section)",
        section.id
    ))
}

fn set_section_status(section: &mut Section, status: Status, now: u64) -> Result<()> {
    match status {
        Status::Done => {
            // Closing a section says its running steps are done; only unstarted steps refuse.
            for step in &mut section.steps {
                if step.status == Status::InProgress {
                    step.status = Status::Done;
                    step.finished_at = Some(now);
                }
            }
            if let Some(step) = section.steps.iter().find(|step| step.status.unfinished()) {
                bail!(
                    "{} is still {}: finish, block or cancel it before closing {}",
                    step.id,
                    step.status.word(),
                    section.id
                );
            }
            if section.summary.is_empty() {
                bail!("Closing {} needs a summary of what was done", section.id);
            }
        }
        Status::InProgress | Status::Blocked => {
            bail!("A section is open, done or cancelled; set its steps' status instead");
        }
        Status::Cancelled => {
            let undecided = outstanding(section);
            if !undecided.is_empty() {
                bail!(
                    "{} has docs to close out ({}): give each a decision in `docs` before \
                     cancelling it",
                    section.id,
                    undecided.join(", ")
                );
            }
        }
        Status::Open => {}
    }
    section.status = status;
    Ok(())
}

/// Apply one step write; the step's index and the change line.
fn write_step(section: &mut Section, write: StepWrite, now: u64) -> Result<(usize, String)> {
    if section.status != Status::Open {
        bail!(
            "{} is {}; reopen it before changing its steps",
            section.id,
            section.status.word()
        );
    }
    // An id the section does not know, given with a label, names the step with that label,
    // or else a new step: the server picks its id, so a guessed id costs no retry and the
    // same guess used again reaches the same step.
    let found = write
        .id
        .as_deref()
        .and_then(|id| section.steps.iter().position(|step| step.id == id))
        .or_else(|| {
            let label = write.label.as_deref()?.trim();
            section
                .steps
                .iter()
                .position(|step| step.label.eq_ignore_ascii_case(label))
        });
    let index =
        match (found, write.id.as_deref()) {
            (Some(index), _) => index,
            (None, Some(id)) if write.label.is_none() => {
                let ids = section
                    .steps
                    .iter()
                    .map(|step| step.id.as_str())
                    .collect::<Vec<_>>();
                bail!(
                "No step {id} in {}; its steps are {}. Give one of those ids, or a label to add \
                 a step",
                section.id,
                if ids.is_empty() { "none yet".to_owned() } else { ids.join(", ") }
            )
            }
            (None, _) => {
                if section.steps.len() >= MAX_STEPS {
                    bail!("{} already keeps {MAX_STEPS} steps", section.id);
                }
                let label = write
                    .label
                    .as_deref()
                    .ok_or_else(|| anyhow!("A new step needs a label"))?;
                section.next_step += 1;
                section.steps.push(Step {
                    id: format!("{}.{}", section.id, section.next_step),
                    label: text(label, 3, 240, "A step label")?,
                    status: Status::Open,
                    outcome: String::new(),
                    evidence: Vec::new(),
                    started_at: None,
                    finished_at: None,
                    requests: Vec::new(),
                    closeout: false,
                });
                section.steps.len() - 1
            }
        };
    let new = found.is_none();
    let undecided = outstanding(section);
    let step = &mut section.steps[index];
    // The closeout step finishes only through a decision for every doc.
    if step.closeout {
        match write.status {
            Some(Status::Cancelled) => bail!(
                "{} closes out the section's docs and cannot be cancelled: give each doc a \
                 decision in `docs`, or mark it blocked with an outcome",
                step.id
            ),
            Some(Status::Done) if !undecided.is_empty() => bail!(
                "{} needs {} settled first: decide each doc in `docs` (updated, archived, \
                 deleted, or unchanged with a reason)",
                step.id,
                undecided.join(", ")
            ),
            _ => {}
        }
    }
    if !new {
        if let Some(label) = write.label.as_deref() {
            step.label = text(label, 3, 240, "A step label")?;
        }
    }
    if let Some(outcome) = write.outcome.as_deref() {
        step.outcome = text(&cut(outcome, 240), 0, 240, "A step outcome")?;
    }
    if let Some(ids) = write.evidence {
        step.evidence = evidence(ids)?;
    }
    if let Some(status) = write.status {
        if status == Status::InProgress && step.status != Status::InProgress {
            step.started_at = Some(now);
            step.finished_at = None;
        } else if !status.unfinished() && step.status.unfinished() {
            step.started_at.get_or_insert(now);
            step.finished_at = Some(now);
        } else if status == Status::Open {
            step.finished_at = None;
        }
        step.status = status;
    }
    let line = if new {
        format!("{} added: {}", step.id, step.label)
    } else {
        format!("{} {}", step.id, step.status.word())
    };
    Ok((index, line))
}

/// The paths of `section`'s docs that still need a decision.
fn undecided_docs(section: &Section) -> Vec<String> {
    section
        .docs
        .iter()
        .filter(|doc| doc.decision.is_none())
        .map(|doc| doc.path.clone())
        .collect()
}

/// Add the doc a write names to `section`, or record its decision; the change line.
fn write_doc(section: &mut Section, write: DocWrite) -> Result<String> {
    if section.status != Status::Open {
        bail!(
            "{} is {}; reopen it before changing its docs",
            section.id,
            section.status.word()
        );
    }
    let path = text(&write.path, 1, 500, "A doc path")?;
    let reason = match write.reason.as_deref() {
        Some(reason) => text(&cut(reason, 200), 0, 200, "A doc reason")?,
        None => String::new(),
    };
    if write.decision == Some(Decision::Unchanged) && reason.len() < 3 {
        bail!("Doc {path} marked unchanged needs a reason saying why it still matches the work");
    }
    let index = match section.docs.iter().position(|doc| doc.path == path) {
        Some(index) => index,
        None => {
            let scope = write.scope.as_deref().unwrap_or("app");
            if !DOC_SCOPES.contains(&scope) {
                bail!("A doc scope is one of {}", DOC_SCOPES.join(", "));
            }
            if section.docs.len() >= MAX_DOCS {
                bail!("{} already keeps {MAX_DOCS} docs", section.id);
            }
            section.docs.push(Doc {
                scope: scope.to_owned(),
                path: path.clone(),
                edited: false,
                decision: None,
                reason: String::new(),
            });
            if write.decision.is_none() {
                return Ok(format!("{} doc added: {path}", section.id));
            }
            section.docs.len() - 1
        }
    };
    let Some(decision) = write.decision else {
        return Ok(format!("{} doc already listed: {path}", section.id));
    };
    let doc = &mut section.docs[index];
    doc.decision = Some(decision);
    doc.reason = reason;
    Ok(format!("{} doc {path} {}", section.id, decision.word()))
}

/// Keep `section`'s closeout step in line with its docs: while it has docs, one app-added
/// last step lists them, done once each has a decision and open again when one has none.
fn sync_closeout(section: &mut Section, now: u64) -> Vec<String> {
    let mut changes = Vec::new();
    if section.docs.is_empty() || section.status != Status::Open {
        return changes;
    }
    let docs = undecided_docs(section);
    let full = format!("Close out: docs {}", docs.join(", "));
    // A list too long for a step label becomes counts; the turn-end reminder lists every
    // item from the records (see `closeout_left`), so nothing is lost.
    let label = if docs.is_empty() {
        "Close out: nothing left".to_owned()
    } else if full.chars().count() <= 240 {
        full
    } else {
        format!("Close out: {} docs", docs.len())
    };
    let index = match section.steps.iter().position(|step| step.closeout) {
        Some(index) => index,
        None => {
            section.next_step += 1;
            let id = format!("{}.{}", section.id, section.next_step);
            changes.push(format!("{id} added: {label}"));
            section.steps.push(Step {
                id,
                label: label.clone(),
                status: Status::Open,
                outcome: String::new(),
                evidence: Vec::new(),
                started_at: None,
                finished_at: None,
                requests: Vec::new(),
                closeout: true,
            });
            section.steps.len() - 1
        }
    };
    let mut step = section.steps.remove(index);
    step.label = label;
    let decided = docs.is_empty();
    if decided && step.status != Status::Done {
        step.started_at.get_or_insert(now);
        step.finished_at = Some(now);
        step.status = Status::Done;
        changes.push(format!("{} done", step.id));
    } else if !decided && step.status == Status::Done {
        step.status = Status::Open;
        step.finished_at = None;
        changes.push(format!("{} open", step.id));
    }
    section.steps.push(step);
    changes
}

/// The list after the agent opened (`edited` false) or changed the app doc at `path` at
/// time `now`, recorded on the newest open section with a step in progress (else the newest
/// open one) so its closeout step lists it; `None` when no section is open or nothing changes.
/// A change after a decision clears it, so the doc needs a new one.
///
/// # Errors
/// When the list's revision is exhausted.
pub fn record_doc(
    list: &List,
    path: &str,
    edited: bool,
    now: u64,
) -> Result<Option<(List, Vec<String>)>> {
    let open = |section: &&Section| owned_open(section);
    let Some(id) = list
        .sections
        .iter()
        .filter(open)
        .rev()
        .find(|section| {
            section
                .steps
                .iter()
                .any(|step| step.status == Status::InProgress)
        })
        .or_else(|| list.sections.iter().rev().find(open))
        .map(|section| section.id.clone())
    else {
        return Ok(None);
    };
    let mut next = list.clone();
    let Some(section) = next.sections.iter_mut().find(|section| section.id == id) else {
        return Ok(None);
    };
    let mut changes = Vec::new();
    match section.docs.iter_mut().find(|doc| doc.path == path) {
        Some(doc) => {
            if !edited || (doc.edited && doc.decision.is_none()) {
                return Ok(None);
            }
            doc.edited = true;
            doc.decision = None;
            doc.reason.clear();
            changes.push(format!("{id} doc changed: {path}"));
        }
        None => {
            if section.docs.len() >= MAX_DOCS {
                return Ok(None);
            }
            section.docs.push(Doc {
                scope: "app".to_owned(),
                path: path.to_owned(),
                edited,
                decision: None,
                reason: String::new(),
            });
            let verb = if edited { "changed" } else { "opened" };
            changes.push(format!("{id} doc {verb}: {path}"));
        }
    }
    changes.extend(sync_closeout(section, now));
    next.revision = list
        .revision
        .checked_add(1)
        .ok_or_else(|| anyhow!("Task list revision exhausted"))?;
    Ok(Some((next, changes)))
}

/// What `section`'s closeout step still waits for: its undecided docs.
fn outstanding(section: &Section) -> Vec<String> {
    undecided_docs(section)
}

/// The write that seeds a user-requested section from an approved plan's checklist.
#[must_use]
pub fn plan_section(plan_id: &str, title: &str, notes: &str, labels: &[String]) -> Write {
    Write {
        section: SectionWrite {
            title: Some(title.to_owned()),
            origin: Some(Origin::User),
            notes: (!notes.trim().is_empty()).then(|| notes.to_owned()),
            ..SectionWrite::default()
        },
        steps: labels
            .iter()
            .map(|label| StepWrite {
                label: Some(label.clone()),
                ..StepWrite::default()
            })
            .collect(),
        plan: true,
        plan_id: Some(plan_id.to_owned()),
        ..Write::default()
    }
}

/// The session artifact id of the plan whose checklist `section` keeps current.
#[must_use]
pub fn plan_artifact_id(section: &Section) -> &str {
    section.plan_id.as_deref().unwrap_or("plan")
}

/// Whether a section's execution has begun: one of its steps has started.
fn started(section: &Section) -> bool {
    section.steps.iter().any(|step| step.started_at.is_some())
}

/// The sections a write from `before` to `after` created, started (its first step began)
/// and closed (done or cancelled), as `{"created":[..],"started":[..],"closed":[..]}` with
/// empty lists left out. Compaction finds task boundaries in the history by these marks.
#[must_use]
pub fn marks(before: &List, after: &List) -> Value {
    let (mut created, mut begun, mut closed) = (Vec::new(), Vec::new(), Vec::new());
    for section in &after.sections {
        let old = before.sections.iter().find(|old| old.id == section.id);
        if old.is_none() {
            created.push(section.id.clone());
        }
        if started(section) && !old.is_some_and(started) {
            begun.push(section.id.clone());
        }
        if matches!(section.status, Status::Done | Status::Cancelled)
            && old.is_none_or(|old| old.status == Status::Open)
        {
            closed.push(section.id.clone());
        }
    }
    let mut marks = serde_json::Map::new();
    for (key, ids) in [("created", created), ("started", begun), ("closed", closed)] {
        if !ids.is_empty() {
            marks.insert(key.to_owned(), serde_json::json!(ids));
        }
    }
    Value::Object(marks)
}

/// The section `id` of `list`, if it has one.
#[must_use]
pub fn section<'a>(list: &'a List, id: &str) -> Option<&'a Section> {
    list.sections.iter().find(|section| section.id == id)
}

/// The plan artifact's checklist text for `section`: one numbered line per step, its box
/// showing the status (`x` done, `>` in progress, `!` blocked, `-` cancelled).
#[must_use]
pub fn plan_checklist(section: &Section) -> String {
    section
        .steps
        .iter()
        .enumerate()
        .map(|(index, step)| {
            let mark = match step.status {
                Status::Open => ' ',
                Status::InProgress => '>',
                Status::Blocked => '!',
                Status::Done => 'x',
                Status::Cancelled => '-',
            };
            format!("{}. [{mark}] {}", index + 1, step.label)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The plan artifact `plan` (its title and sections) with its checklist rewritten from its
/// task list `section`, or why it has no checklist to rewrite.
pub fn plan_with_checklist(plan: &Value, section: &Section) -> Result<Value> {
    let mut sections = plan["sections"]
        .as_array()
        .cloned()
        .ok_or_else(|| anyhow!("The plan has no sections"))?;
    let item = sections
        .iter_mut()
        .find(|item| item["label"] == "Checklist")
        .ok_or_else(|| anyhow!("The plan has no checklist"))?;
    item["value"] = Value::String(plan_checklist(section));
    Ok(serde_json::json!({"title":plan["title"],"sections":sections}))
}

/// The task list texts, the live file's when it is valid.
#[must_use]
pub fn texts() -> Value {
    webagent_configuration::live::parsed(TEXTS_FILE, 64 * 1024, |bytes| {
        Ok(serde_json::from_slice::<Value>(bytes)?)
    })
    .or_else(|_| serde_json::from_str(PACKAGED_TEXTS).map_err(anyhow::Error::from))
    .unwrap_or_default()
}

/// User requests one session's labels record keeps; the oldest drop first.
pub const MAX_REQUESTS: usize = 500;
/// Characters of a request's text kept to name it.
const REQUEST_PREVIEW: usize = 80;

/// One counted user request: a message the task list must cite or set aside before a
/// change is made (the task gate).
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct Request {
    /// Its label, `u` and a number that is never reused in the session.
    pub id: String,
    /// The chat message (or run) it came from.
    pub message: String,
    /// Its first words, to name it.
    pub text: String,
    pub at: u64,
    /// An automation or another agent put the message there, so it is never the person's own
    /// word to the critical tool guard.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub automated: bool,
}

/// A session's counted user requests, oldest first.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct Requests {
    pub next: u32,
    pub items: Vec<Request>,
}

impl Requests {
    /// Count message `message` with text `text` as the next request; `false` when it is
    /// already counted.
    pub fn add(&mut self, message: &str, text: &str, at: u64) -> bool {
        if self.items.iter().any(|item| item.message == message) {
            return false;
        }
        self.next += 1;
        let mut preview: String = text
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(REQUEST_PREVIEW)
            .collect();
        if text.chars().count() > REQUEST_PREVIEW {
            preview.push('…');
        }
        self.items.push(Request {
            id: format!("u{}", self.next),
            message: message.to_owned(),
            text: preview,
            at,
            automated: false,
        });
        let skip = self.items.len().saturating_sub(MAX_REQUESTS);
        self.items.drain(..skip);
        true
    }
}

/// Every request label the list cites, in sections or steps.
fn cited(list: &List) -> std::collections::HashSet<&str> {
    list.sections
        .iter()
        .flat_map(|section| {
            section
                .requests
                .iter()
                .chain(section.steps.iter().flat_map(|step| step.requests.iter()))
        })
        .map(String::as_str)
        .collect()
}

/// The requests neither cited by a section or step nor set aside, oldest first.
#[must_use]
pub fn unfiled<'a>(list: &List, requests: &'a Requests) -> Vec<&'a Request> {
    let cited = cited(list);
    requests
        .items
        .iter()
        .filter(|item| {
            !cited.contains(item.id.as_str())
                && !list.set_aside.iter().any(|aside| aside.request == item.id)
        })
        .collect()
}

/// Labels a list cites or sets aside that `requests` does not know, so a write naming a
/// request that was never counted is refused. Only labels new since `before` are checked.
#[must_use]
pub fn unknown_requests(before: &List, after: &List, requests: &Requests) -> Vec<String> {
    let known = |label: &str| requests.items.iter().any(|item| item.id == label);
    let old = cited(before);
    let mut unknown: Vec<String> = cited(after)
        .into_iter()
        .chain(after.set_aside.iter().map(|aside| aside.request.as_str()))
        .filter(|label| !old.contains(label) && !known(label))
        .filter(|label| !before.set_aside.iter().any(|aside| aside.request == *label))
        .map(str::to_owned)
        .collect();
    unknown.sort();
    unknown.dedup();
    unknown
}

/// Requests one filing write cites; older unfiled ones are set aside instead.
const MAX_FILED: usize = MAX_EVIDENCE;

/// What the task gate does with a call that needs it.
#[derive(Debug)]
pub enum Gate {
    /// Every request is cited or set aside.
    Pass,
    /// This server write files the unfiled requests, and the call goes ahead.
    File(Write),
}

/// The task gate for one call that needs it (see [`Gate`]). It never refuses: unfiled
/// requests are cited on the newest open section (the agent may move them in a later
/// write), or on a new section titled from the first one when none is open. With
/// `every_tool` (the gate covers every tool call, not only changes) a newest request that
/// was set aside is cited too, so a request that gets tool calls is always on the list.
/// Unfiled requests beyond the newest [`MAX_FILED`] are earlier messages the turn-end
/// settling missed; they are set aside rather than cited.
#[must_use]
pub fn gate(list: &List, requests: &Requests, every_tool: bool) -> Gate {
    let mut pending = unfiled(list, requests);
    if every_tool {
        if let Some(newest) = requests.items.last().filter(|newest| {
            !cited(list).contains(newest.id.as_str())
                && list
                    .set_aside
                    .iter()
                    .any(|aside| aside.request == newest.id)
        }) {
            pending.push(newest);
        }
    }
    if pending.is_empty() {
        return Gate::Pass;
    }
    let skip = pending.len().saturating_sub(MAX_FILED);
    let set_aside = pending[..skip]
        .iter()
        .map(|item| SetAside {
            request: item.id.clone(),
            reason: "earlier message, answered before this work".to_owned(),
        })
        .collect();
    let filed = &pending[skip..];
    let labels = Some(filed.iter().map(|item| item.id.clone()).collect());
    if let Some(open) = list
        .sections
        .iter()
        .rev()
        .find(|section| owned_open(section))
    {
        return Gate::File(Write {
            section: SectionWrite {
                id: Some(open.id.clone()),
                requests: labels,
                ..SectionWrite::default()
            },
            set_aside,
            ..Write::default()
        });
    }
    let title = filed
        .first()
        .map(|item| item.text.trim_end_matches('…').trim())
        .filter(|title| title.len() >= 3)
        .map_or_else(
            || "Requested work".to_owned(),
            |title| {
                // Section titles are at most 120 bytes; cut at a character boundary.
                let mut cut = String::new();
                for ch in title.chars() {
                    if cut.len() + ch.len_utf8() > 120 {
                        break;
                    }
                    cut.push(ch);
                }
                cut
            },
        );
    Gate::File(Write {
        section: SectionWrite {
            title: Some(title),
            origin: Some(Origin::User),
            requests: labels,
            ..SectionWrite::default()
        },
        set_aside,
        ..Write::default()
    })
}

/// Bytes of the final reply a closed section keeps as its summary.
const SETTLE_SUMMARY: usize = 300;

/// The list after a turn ends at time `now`, and its change lines, or `None` when nothing
/// changes. Requests still unfiled were answered without tool work, so they are set aside.
/// With the final reply `reply` (`None` while the run's own background work continues),
/// open sections whose steps are all done or cancelled (or that have none) are closed as
/// done with the reply's start as their summary, so the agent never spends a step closing
/// them and a later request opens a fresh section. A blocked step keeps its section open:
/// its work is not done. A write the rules refuse is skipped, so settling never fails a
/// turn.
pub fn settle(
    list: &List,
    requests: &Requests,
    reply: Option<&str>,
    now: u64,
) -> Result<Option<(List, Vec<String>)>> {
    let mut writes = Vec::new();
    let unfiled = unfiled(list, requests);
    if !unfiled.is_empty() {
        writes.push(Write {
            set_aside: unfiled
                .iter()
                .map(|item| SetAside {
                    request: item.id.clone(),
                    reason: "answered in the reply".to_owned(),
                })
                .collect(),
            ..Write::default()
        });
    }
    let flat = reply.map(|reply| reply.split_whitespace().collect::<Vec<_>>().join(" "));
    let summary = cut(
        &format!("Answered in the reply: {}", flat.as_deref().unwrap_or("")),
        SETTLE_SUMMARY,
    );
    for section in &list.sections {
        if flat.is_some()
            && owned_open(section)
            && !section
                .steps
                .iter()
                .any(|step| step.status.unfinished() || step.status == Status::Blocked)
        {
            writes.push(Write {
                section: SectionWrite {
                    id: Some(section.id.clone()),
                    status: Some(Status::Done),
                    summary: section.summary.is_empty().then(|| summary.clone()),
                    ..SectionWrite::default()
                },
                ..Write::default()
            });
        }
    }
    if writes.is_empty() {
        return Ok(None);
    }
    let mut next = list.clone();
    let mut changes = Vec::new();
    for write in writes {
        if let Ok((after, lines)) = apply(&next, write, now) {
            next = after;
            changes.extend(lines);
        }
    }
    if changes.is_empty() {
        return Ok(None);
    }
    // One settling is one revision, however many writes it took.
    next.revision = list
        .revision
        .checked_add(1)
        .ok_or_else(|| anyhow!("Task list revision exhausted"))?;
    Ok(Some((next, changes)))
}

/// Steps the agent's write took from `before` to `after` that it marked blocked or
/// cancelled without an outcome saying why; the user's panel edits are not checked.
#[must_use]
pub fn missing_reasons(before: &List, after: &List) -> Vec<String> {
    let mut missing = Vec::new();
    for section in &after.sections {
        let old = before.sections.iter().find(|old| old.id == section.id);
        for step in &section.steps {
            let was = old
                .and_then(|old| old.steps.iter().find(|old| old.id == step.id))
                .map(|old| old.status);
            if matches!(step.status, Status::Blocked | Status::Cancelled)
                && was != Some(step.status)
                && step.outcome.trim().is_empty()
            {
                missing.push(step.id.clone());
            }
        }
    }
    missing
}

/// What a turn ending now leaves undone in `list`, for the turn-end nudge: each open
/// section's steps still open or in progress and, when `worked` (the run made enough tool
/// calls to need steps), each open section with no steps. `None` when nothing is left.
#[must_use]
pub fn left_at_turn_end(list: &List, worked: bool) -> Option<String> {
    let mut parts = Vec::new();
    for section in list.sections.iter().filter(|section| owned_open(section)) {
        if section.steps.is_empty() {
            if worked {
                parts.push(format!(
                    "{} \"{}\" has no steps for the work done",
                    section.id, section.title
                ));
            }
            continue;
        }
        for step in section.steps.iter().filter(|step| step.status.unfinished()) {
            let state = if step.status == Status::InProgress {
                "in progress"
            } else {
                "not started"
            };
            if step.closeout {
                parts.push(format!(
                    "{} \"Close out\" ({state}): {}",
                    step.id,
                    closeout_left(section)
                ));
            } else {
                parts.push(format!("{} \"{}\" ({state})", step.id, step.label));
            }
        }
    }
    (!parts.is_empty()).then(|| parts.join("; "))
}

/// Most Close out items the turn-end reminder lists before pointing to the rest.
const CLOSEOUT_LISTED: usize = 20;

/// Every undecided doc of `section`, read from its records rather than its capped step
/// label, up to [`CLOSEOUT_LISTED`] and then a pointer.
fn closeout_left(section: &Section) -> String {
    let items: Vec<String> = undecided_docs(section)
        .into_iter()
        .map(|doc| format!("doc {doc}"))
        .collect();
    let shown = items
        .iter()
        .take(CLOSEOUT_LISTED)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    match items.len().checked_sub(CLOSEOUT_LISTED) {
        Some(more) if more > 0 => format!(
            "{shown}, +{more} more (task_list_read with section {})",
            section.id
        ),
        _ => shown,
    }
}

/// The turn-end nudge `n` of `of` for the work `left` (see [`left_at_turn_end`]).
#[must_use]
pub fn nudge_text(texts: &Value, left: &str, n: u64, of: u64) -> String {
    text_field(texts, "turn_end_nudge")
        .replace("{n}", &n.to_string())
        .replace("{of}", &of.to_string())
        .replace("{left}", left)
}

/// The line the run status request gets when work is still `left` after `of` nudges.
#[must_use]
pub fn left_after_nudges_text(texts: &Value, left: &str, of: u64) -> String {
    text_field(texts, "closing_left")
        .replace("{of}", &of.to_string())
        .replace("{left}", left)
}

fn text_field(texts: &Value, key: &str) -> String {
    texts[key].as_str().unwrap_or("").trim().to_owned()
}

/// The list as the instructions show it: the heading and rule, then each section with its
/// notes, closing summary and steps (closed sections show only their summary).
#[must_use]
pub fn render_snapshot(list: &List, texts: &Value) -> String {
    let mut lines = vec![
        text_field(texts, "snapshot_heading").replace("{revision}", &list.revision.to_string()),
        text_field(texts, "snapshot_rule"),
    ];
    if list.sections.is_empty() {
        lines.push(text_field(texts, "snapshot_empty"));
    }
    for (section, line) in list.sections.iter().zip(overview(list)) {
        lines.push(line);
        if section.status != Status::Open {
            continue;
        }
        if !section.notes.is_empty() {
            lines.push(format!("  notes: {}", section.notes));
        }
        for step in &section.steps {
            let mut line = format!("  {} [{}] {}", step.id, step.status.word(), step.label);
            if !step.outcome.is_empty() {
                line.push_str(&format!(" → {}", step.outcome));
            }
            lines.push(line);
        }
    }
    lines.retain(|line| !line.is_empty());
    lines.join("\n")
}

/// The one-line task state for each step's guidance message: each open section with its
/// active steps, next open step and open count, or `None` with no open work. It carries no revision, so it
/// changes only when a section or step starts or finishes.
#[must_use]
pub fn step_line(list: &List, texts: &Value) -> Option<String> {
    let parts = list
        .sections
        .iter()
        .filter(|section| owned_open(section))
        .filter_map(|section| {
            let open = section
                .steps
                .iter()
                .filter(|step| step.status.unfinished())
                .count();
            if open == 0 {
                return None;
            }
            let active = section
                .steps
                .iter()
                .filter(|step| step.status == Status::InProgress)
                .map(|step| format!("{} \"{}\"", step.id, step.label))
                .collect::<Vec<_>>();
            // The next step to start, so the agent always sees what comes after this one.
            let next = section
                .steps
                .iter()
                .find(|step| step.status == Status::Open)
                .map(|step| format!(", next {} \"{}\"", step.id, step.label))
                .unwrap_or_default();
            Some(if active.is_empty() {
                format!(
                    "{} \"{}\", {open} open, none in progress{next}",
                    section.id, section.title
                )
            } else {
                format!(
                    "{} \"{}\", {open} open, active {}{next}",
                    section.id,
                    section.title,
                    active.join(", ")
                )
            })
        })
        .collect::<Vec<_>>();
    let template = text_field(texts, "step_line");
    // A section waiting to start after finished work: its first write may fold that work.
    let closed = list
        .sections
        .iter()
        .any(|section| matches!(section.status, Status::Done | Status::Cancelled));
    let waiting = list
        .sections
        .iter()
        .find(|section| owned_open(section) && !section.steps.is_empty() && !started(section));
    let hint = text_field(texts, "fold_hint");
    // A section whose only unfinished step is its Close out: the hint to settle it now, with
    // its docs to decide.
    let closing = list.sections.iter().find(|section| {
        let mut open = section.steps.iter().filter(|step| step.status.unfinished());
        owned_open(section)
            && open.next().is_some_and(|step| step.closeout)
            && open.next().is_none()
    });
    let closeout_hint = text_field(texts, "closeout_hint");
    (!parts.is_empty() && !template.is_empty()).then(|| {
        let mut line = template.replace("{sections}", &parts.join("; "));
        if let Some(section) = waiting.filter(|_| closed && !hint.is_empty()) {
            line.push(' ');
            line.push_str(&hint.replace("{section}", &section.id));
        }
        if let Some(section) = closing.filter(|_| !closeout_hint.is_empty()) {
            line.push(' ');
            line.push_str(&closeout_hint.replace("{section}", &section.id));
        }
        line
    })
}

/// One line per section: id, title, origin, status and step counts.
#[must_use]
pub fn overview(list: &List) -> Vec<String> {
    list.sections
        .iter()
        .map(|section| {
            let done = section
                .steps
                .iter()
                .filter(|step| step.status == Status::Done)
                .count();
            let open = section
                .steps
                .iter()
                .filter(|step| step.status.unfinished())
                .count();
            let mut line = format!(
                "{} {} [{} · {}] {done} done, {open} open",
                section.id,
                section.title,
                match section.origin {
                    Origin::User => "user",
                    Origin::Agent => "agent",
                },
                section.status.word()
            );
            if !section.summary.is_empty() {
                line.push_str(&format!(" · summary: {}", section.summary));
            }
            if section.inherited_from.is_some() {
                line.push_str(" · forked from another chat: its work, read-only here");
            }
            line
        })
        .collect()
}

/// One line per difference from `before` to `after`: sections and steps added, removed
/// or changed (status, label, title, notes, summary or outcome).
#[must_use]
pub fn compare(before: &List, after: &List) -> Vec<String> {
    let mut lines = Vec::new();
    for section in &after.sections {
        let Some(old) = before.sections.iter().find(|old| old.id == section.id) else {
            lines.push(format!("{} added: {}", section.id, section.title));
            for step in &section.steps {
                lines.push(format!(
                    "{} added: {} ({})",
                    step.id,
                    step.label,
                    step.status.word()
                ));
            }
            continue;
        };
        if old.title != section.title {
            lines.push(format!(
                "{} renamed: {} → {}",
                section.id, old.title, section.title
            ));
        }
        if old.status != section.status {
            lines.push(format!(
                "{} {} → {}",
                section.id,
                old.status.word(),
                section.status.word()
            ));
        }
        for (what, was, now) in [
            ("notes", &old.notes, &section.notes),
            ("summary", &old.summary, &section.summary),
        ] {
            if was != now {
                lines.push(format!("{} {what}: {now}", section.id));
            }
        }
        for step in &section.steps {
            let Some(was) = old.steps.iter().find(|was| was.id == step.id) else {
                lines.push(format!(
                    "{} added: {} ({})",
                    step.id,
                    step.label,
                    step.status.word()
                ));
                continue;
            };
            if was.label != step.label {
                lines.push(format!(
                    "{} relabelled: {} → {}",
                    step.id, was.label, step.label
                ));
            }
            if was.status != step.status {
                lines.push(format!(
                    "{} {} → {}",
                    step.id,
                    was.status.word(),
                    step.status.word()
                ));
            }
            if was.outcome != step.outcome {
                lines.push(format!("{} outcome: {}", step.id, step.outcome));
            }
        }
    }
    lines
}

/// Notes limit a history move (Fork, Undo) keeps a section's notes within.
const NOTES_MAX: usize = 1200;

/// Put `note` ahead of a section's own notes.
fn note_ahead(section: &mut Section, note: &str) {
    section.notes = cut(&format!("{note}\n{}", section.notes), NOTES_MAX);
}

/// Whether work on a section, or on one of its steps, may still be wanted.
fn open_work(section: &Section) -> bool {
    let waiting = |status: Status| status.unfinished() || status == Status::Blocked;
    waiting(section.status) || section.steps.iter().any(|step| waiting(step.status))
}

// doc: message-policy#task-list
/// The list a fork starts from or an undo restores, from `list` as it stood at that point:
/// labels `known` no longer holds are dropped, and each section with work still open gets
/// `note` (the work may have gone on elsewhere, so it is checked before it is redone).
/// A fork passes the parent session as `inherited_from`: every section then stays that
/// chat's, read-only history here (#390); an undo passes `None`.
#[must_use]
pub fn carry_over(list: &List, note: &str, known: &Requests, inherited_from: Option<&str>) -> List {
    let labels: std::collections::HashSet<&str> =
        known.items.iter().map(|item| item.id.as_str()).collect();
    let mut list = list.clone();
    for section in &mut list.sections {
        section
            .requests
            .retain(|label| labels.contains(label.as_str()));
        for step in &mut section.steps {
            step.requests
                .retain(|label| labels.contains(label.as_str()));
        }
        if open_work(section) {
            note_ahead(section, note);
        }
        if let Some(parent) = inherited_from {
            section.inherited_from = Some(parent.to_owned());
        }
    }
    list.set_aside
        .retain(|aside| labels.contains(aside.request.as_str()));
    list
}

/// After an undo: each step `current` has done that `restored` does not was finished after
/// the undo point. Undo rewinds the chat, not the work, so its section says so, with the
/// step's evidence, and the agent checks before redoing it.
pub fn note_undone_completions(restored: &mut List, current: &List) {
    for section in &mut restored.sections {
        let Some(now) = current.sections.iter().find(|later| later.id == section.id) else {
            continue;
        };
        let lines: Vec<String> = now
            .steps
            .iter()
            .filter(|step| step.status == Status::Done)
            .filter(|step| {
                !section
                    .steps
                    .iter()
                    .any(|before| before.id == step.id && before.status == Status::Done)
            })
            .map(|step| {
                let evidence = if step.evidence.is_empty() {
                    String::new()
                } else {
                    format!(" (evidence {})", step.evidence.join(", "))
                };
                format!(
                    "{} \"{}\" was done after this point{evidence}; its work may still exist, so verify it before redoing.",
                    step.id, step.label
                )
            })
            .collect();
        if !lines.is_empty() {
            note_ahead(section, &lines.join("\n"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn history_list() -> List {
        serde_json::from_value(serde_json::json!({"revision":3,"next_section":3,"sections":[
            {"id":"s1","title":"Done work","origin":"user","status":"done","steps":[],"next_step":1,"requests":["u1"]},
            {"id":"s2","title":"Open work","origin":"user","status":"in_progress","next_step":3,"requests":["u1","u2"],
             "steps":[{"id":"s2.1","label":"Patch","status":"done"},{"id":"s2.2","label":"Test","status":"open","requests":["u2"]}]}],
            "set_aside":[{"request":"u2","reason":"later"}]})).unwrap()
    }

    #[test]
    fn carry_over_notes_open_work_and_drops_unknown_labels() {
        let mut known = Requests::default();
        known.add("m1", "first", 1);
        let list = carry_over(&history_list(), "Carried over", &known, None);
        assert_eq!(list.sections[0].notes, "");
        assert!(list.sections[1].notes.starts_with("Carried over"));
        assert_eq!(list.sections[1].requests, vec!["u1".to_owned()]);
        assert!(list.sections[1].steps[1].requests.is_empty());
        assert!(list.set_aside.is_empty());
        assert!(list.sections.iter().all(|s| s.inherited_from.is_none()));
    }

    /// #390: a fork keeps the parent's sections as history: no turn-end reminder, no step
    /// line, no writes; its own new section is reminded as usual.
    #[test]
    fn a_fork_does_not_take_over_the_parents_sections() {
        let mut known = Requests::default();
        known.add("m1", "first", 1);
        let mut parent = history_list();
        parent.sections[1].status = Status::Open;
        let owned = carry_over(&parent, "Carried over", &known, None);
        assert!(left_at_turn_end(&owned, true).is_some());
        let fork = carry_over(&parent, "Carried over", &known, Some("parent-sid"));
        assert_eq!(
            fork.sections[1].inherited_from.as_deref(),
            Some("parent-sid")
        );
        assert_eq!(left_at_turn_end(&fork, true), None);
        let texts = serde_json::json!({"step_line":"Open: {sections}"});
        assert!(step_line(&owned, &texts).is_some());
        assert_eq!(step_line(&fork, &texts), None);
        let refused = apply(
            &fork,
            serde_json::from_value(serde_json::json!({"section":{"id":"s2","status":"done"}}))
                .unwrap(),
            1,
        );
        assert!(format!("{:#}", refused.unwrap_err()).contains("forked from (parent-sid)"));
        let (own, _) = apply(
            &fork,
            serde_json::from_value(serde_json::json!({"section":{"title":"My own work"},
                "steps":[{"label":"Do it"}]}))
            .unwrap(),
            1,
        )
        .unwrap();
        // The reminder names the fork's own open step.
        assert!(left_at_turn_end(&own, true).unwrap().contains("\"Do it\""));
    }

    #[test]
    fn undo_notes_steps_finished_after_the_point_with_evidence() {
        let mut restored = history_list();
        restored.sections[1].steps[0].status = Status::InProgress;
        let mut current = history_list();
        current.sections[1].steps[1].status = Status::Done;
        current.sections[1].steps[1].evidence = vec!["r9".into()];
        note_undone_completions(&mut restored, &current);
        let notes = &restored.sections[1].notes;
        assert!(
            notes.contains("s2.1 \"Patch\" was done after this point;"),
            "{notes}"
        );
        assert!(
            notes.contains("s2.2 \"Test\" was done after this point (evidence r9)"),
            "{notes}"
        );
        assert_eq!(restored.sections[0].notes, "");
    }

    fn write(value: serde_json::Value) -> Write {
        serde_json::from_value(value).expect("test write parses")
    }

    #[test]
    fn sections_and_steps_get_stable_ids_and_record_their_times() {
        let (list, changes) = apply(
            &List::default(),
            write(serde_json::json!({"section":{"title":"Fix login"},
                "steps":[{"label":"Reproduce"},{"label":"Patch","status":"in_progress"}]})),
            10,
        )
        .unwrap();
        assert_eq!(list.revision, 1);
        assert_eq!(changes[0], "s1 added: Fix login");
        assert_eq!(list.sections[0].steps[1].id, "s1.2");
        assert_eq!(list.sections[0].steps[1].started_at, Some(10));
        let (list, _) = apply(
            &list,
            write(serde_json::json!({"section":{"id":"s1"},
                "steps":[{"id":"s1.2","status":"done","outcome":"cookie path fixed"}]})),
            20,
        )
        .unwrap();
        let step = &list.sections[0].steps[1];
        assert_eq!((step.started_at, step.finished_at), (Some(10), Some(20)));
        assert_eq!(step.outcome, "cookie path fixed");
    }

    #[test]
    fn empty_summary_leaves_the_section_summary_alone() {
        let (list, _) = apply(
            &List::default(),
            write(
                serde_json::json!({"section":{"title":"Check queue","summary":""},
                "steps":[{"label":"Read board"}]}),
            ),
            1,
        )
        .unwrap();
        assert!(list.sections[0].summary.is_empty());
        let (list, _) = apply(
            &list,
            write(
                serde_json::json!({"section":{"id":"s1","notes":"Board read","summary":""},
                "steps":[{"id":"s1.1","status":"done"}]}),
            ),
            2,
        )
        .unwrap();
        assert_eq!(list.sections[0].steps[0].status, Status::Done);
        assert!(list.sections[0].summary.is_empty());
        let refused = apply(
            &list,
            write(serde_json::json!({"section":{"id":"s1","summary":"Too short"}})),
            3,
        )
        .unwrap_err()
        .to_string();
        assert!(refused.contains("omit `summary`"), "{refused}");
    }

    #[test]
    fn closing_needs_finished_steps_and_a_summary_and_reopening_allows_edits() {
        let (list, _) = apply(
            &List::default(),
            write(serde_json::json!({"section":{"title":"Check queue"},
                "steps":[{"label":"Read board"}]})),
            1,
        )
        .unwrap();
        let close = serde_json::json!({"section":{"id":"s1","status":"done",
            "summary":"Queue was held by another task; released"}});
        let refused = apply(&list, write(close.clone()), 2)
            .unwrap_err()
            .to_string();
        assert!(refused.contains("s1.1 is still open"), "{refused}");
        let (list, _) = apply(
            &list,
            write(serde_json::json!({"section":{"id":"s1"},
                "steps":[{"id":"s1.1","status":"done"}]})),
            3,
        )
        .unwrap();
        let (closed, _) = apply(&list, write(close), 4).unwrap();
        assert_eq!(closed.sections[0].status, Status::Done);
        let edit = serde_json::json!({"section":{"id":"s1"},"steps":[{"label":"More"}]});
        assert!(apply(&closed, write(edit.clone()), 5).is_err());
        let (reopened, _) = apply(
            &closed,
            write(serde_json::json!({"section":{"id":"s1","status":"open"}})),
            6,
        )
        .unwrap();
        assert!(apply(&reopened, write(edit), 7).is_ok());
        // Reopen and change in one write.
        let (both, changes) = apply(
            &closed,
            write(serde_json::json!({"section":{"id":"s1","status":"open"},
                "steps":[{"label":"More"}]})),
            8,
        )
        .unwrap();
        assert_eq!(both.sections[0].status, Status::Open);
        assert_eq!(both.sections[0].steps.len(), 2);
        assert_eq!(
            changes.iter().filter(|c| c.contains("open")).count(),
            1,
            "{changes:?}"
        );
    }

    #[test]
    fn bad_writes_change_nothing() {
        let (list, _) = apply(
            &List::default(),
            write(serde_json::json!({"section":{"title":"Work"},"steps":[{"label":"One"}]})),
            1,
        )
        .unwrap();
        for bad in [
            serde_json::json!({"section":{"id":"s9"}}),
            serde_json::json!({"section":{}}),
            serde_json::json!({"section":{"id":"s1"}}),
            serde_json::json!({"section":{"id":"s1","origin":"user"}}),
            serde_json::json!({"section":{"id":"s1","status":"blocked"}}),
            serde_json::json!({"section":{"id":"s1"},"steps":[{"id":"s1.7"}]}),
            serde_json::json!({"section":{"id":"s1"},"steps":[{"label":"no"}]}),
        ] {
            assert!(apply(&list, write(bad.clone()), 2).is_err(), "{bad}");
        }
        assert!(serde_json::from_value::<Write>(serde_json::json!({"section":{"x":1}})).is_err());
    }

    #[test]
    fn a_write_without_section_id_or_title_names_the_missing_id() {
        let error = apply(
            &List::default(),
            write(serde_json::json!({"section":{},"steps":[{"label":"One"}]})),
            1,
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("give its id"), "{error}");
    }

    #[test]
    fn plan_seeds_a_user_section_and_compare_names_each_change() {
        let labels = vec!["Reproduce".to_owned(), "Patch".to_owned()];
        let (seeded, _) = apply(
            &List::default(),
            plan_section("plan-1", "Plan", "keep v2", &labels),
            1,
        )
        .unwrap();
        assert_eq!(seeded.sections[0].origin, Origin::User);
        assert_eq!(plan_artifact_id(&seeded.sections[0]), "plan-1");
        assert_eq!(seeded.sections[0].notes, "keep v2");
        let (after, _) = apply(
            &seeded,
            write(serde_json::json!({"section":{"id":"s1"},
                "steps":[{"id":"s1.1","status":"done"},{"label":"Verify"}]})),
            2,
        )
        .unwrap();
        assert_eq!(
            compare(&seeded, &after),
            ["s1.1 open → done", "s1.3 added: Verify (open)"]
        );
        assert_eq!(overview(&after), ["s1 Plan [user · open] 1 done, 2 open"]);
        assert!(after.sections[0].plan);
        assert_eq!(
            plan_checklist(&after.sections[0]),
            "1. [x] Reproduce\n2. [ ] Patch\n3. [ ] Verify"
        );
    }

    #[test]
    fn two_plans_keep_their_own_sections_and_older_sections_keep_the_single_plan() {
        let one = vec!["First".to_owned()];
        let two = vec!["Second".to_owned()];
        let (list, _) =
            apply(&List::default(), plan_section("plan-1", "One", "", &one), 1).unwrap();
        let (list, _) = apply(&list, plan_section("plan-2", "Two", "", &two), 2).unwrap();
        let (list, _) = apply(
            &list,
            write(
                serde_json::json!({"section":{"id":"s1"},"steps":[{"id":"s1.1","status":"done"}]}),
            ),
            3,
        )
        .unwrap();
        assert_eq!(plan_artifact_id(&list.sections[0]), "plan-1");
        assert_eq!(plan_artifact_id(&list.sections[1]), "plan-2");
        assert_eq!(plan_checklist(&list.sections[0]), "1. [x] First");
        assert_eq!(plan_checklist(&list.sections[1]), "1. [ ] Second");
        // A section saved before plans were numbered still reads and syncs to `plan`.
        let mut old = serde_json::to_value(&list.sections[0]).unwrap();
        old.as_object_mut().unwrap().remove("plan_id");
        let old: Section = serde_json::from_value(old).unwrap();
        assert!(old.plan);
        assert_eq!(plan_artifact_id(&old), "plan");
    }

    #[test]
    fn marks_name_created_started_and_closed_sections() {
        let (one, _) = apply(
            &List::default(),
            write(serde_json::json!({"section":{"title":"Plan work"},
                "steps":[{"label":"First"}]})),
            1,
        )
        .unwrap();
        assert_eq!(
            marks(&List::default(), &one),
            serde_json::json!({"created":["s1"]})
        );
        let (two, _) = apply(
            &one,
            write(serde_json::json!({"section":{"id":"s1"},
                "steps":[{"id":"s1.1","status":"in_progress"}]})),
            2,
        )
        .unwrap();
        assert_eq!(marks(&one, &two), serde_json::json!({"started":["s1"]}));
        let (three, _) = apply(
            &two,
            write(serde_json::json!({"section":{"id":"s1","status":"done",
                "summary":"First step finished and checked"},
                "steps":[{"id":"s1.1","status":"done"}]})),
            3,
        )
        .unwrap();
        assert_eq!(marks(&two, &three), serde_json::json!({"closed":["s1"]}));
    }

    /// A section waiting to start after a closed one carries the fold hint until it starts.
    #[test]
    fn step_line_offers_the_fold_before_a_new_task_starts() {
        let texts = texts();
        let (one, _) = apply(
            &List::default(),
            write(
                serde_json::json!({"section":{"title":"Old work","status":"done",
                "summary":"Old work finished and checked"},
                "steps":[{"label":"Only step","status":"done"}]}),
            ),
            1,
        )
        .unwrap();
        let (two, _) = apply(
            &one,
            write(serde_json::json!({"section":{"title":"New work"},
                "steps":[{"label":"First"}]})),
            2,
        )
        .unwrap();
        let line = step_line(&two, &texts).unwrap();
        assert!(
            line.contains("Before starting s2") && line.contains("fold_earlier"),
            "{line}"
        );
        let (three, _) = apply(
            &two,
            write(serde_json::json!({"section":{"id":"s2"},
                "steps":[{"id":"s2.1","status":"in_progress"}]})),
            3,
        )
        .unwrap();
        assert!(!step_line(&three, &texts).unwrap().contains("fold_earlier"));
    }

    #[test]
    fn snapshot_and_step_line_follow_the_list() {
        let texts = texts();
        let empty = render_snapshot(&List::default(), &texts);
        assert!(
            empty.contains("revision 0") && empty.contains("No sections yet"),
            "{empty}"
        );
        assert_eq!(step_line(&List::default(), &texts), None);
        let (list, _) = apply(
            &List::default(),
            write(
                serde_json::json!({"section":{"title":"Fix login","notes":"keep Secure"},
                "steps":[{"label":"Reproduce","status":"done","outcome":"path /api"},
                    {"label":"Patch","status":"in_progress"},{"label":"Verify"}]}),
            ),
            1,
        )
        .unwrap();
        let snapshot = render_snapshot(&list, &texts);
        assert!(snapshot.contains("  notes: keep Secure"), "{snapshot}");
        assert!(
            snapshot.contains("  s1.1 [done] Reproduce → path /api"),
            "{snapshot}"
        );
        assert_eq!(
            step_line(&list, &texts).unwrap(),
            "Session tasks: s1 \"Fix login\", 2 open, active s1.2 \"Patch\", next s1.3 \"Verify\"."
        );
        // An outcome edit changes nothing the line shows.
        let (edited, _) = apply(
            &list,
            write(serde_json::json!({"section":{"id":"s1"},
                "steps":[{"id":"s1.1","outcome":"cookie path /api"}]})),
            2,
        )
        .unwrap();
        assert_eq!(step_line(&edited, &texts), step_line(&list, &texts));
    }

    /// Requests get stable labels. The gate never refuses: it files unfiled requests on the
    /// newest open section, or opens one titled from the first, and needs no step in
    /// progress; the turn-end settling sets aside what the reply answered without tools.
    #[test]
    fn the_gate_files_requests_and_the_turn_end_settles_the_rest() {
        let mut requests = Requests::default();
        assert!(requests.add("user:a", "Fix the   login\nredirect please", 1));
        assert!(!requests.add("user:a", "again", 2));
        assert!(requests.add("user:b", "Also check mobile", 3));
        assert_eq!(requests.items[0].id, "u1");
        assert_eq!(requests.items[0].text, "Fix the login redirect please");
        assert_eq!(requests.items[1].id, "u2");

        let empty = List::default();
        let Gate::File(opening) = gate(&empty, &requests, false) else {
            panic!("unfiled requests are filed");
        };
        let (opened, _) = apply(&empty, opening, 10).unwrap();
        assert_eq!(opened.sections[0].title, "Fix the login redirect please");
        assert_eq!(opened.sections[0].requests, vec!["u1", "u2"]);
        assert_eq!(opened.sections[0].origin, Origin::User);
        assert!(opened.sections[0].steps.is_empty());
        // No step in progress is needed.
        assert!(matches!(gate(&opened, &requests, false), Gate::Pass));

        // A follow-up goes on the newest open section.
        requests.add("user:c", "Now the CSS", 20);
        let Gate::File(follow) = gate(&opened, &requests, false) else {
            panic!("a follow-up is filed");
        };
        assert_eq!(follow.section.id.as_deref(), Some("s1"));
        let (followed, _) = apply(&opened, follow, 21).unwrap();
        assert_eq!(followed.sections[0].requests, vec!["u1", "u2", "u3"]);

        // A message answered without tools is set aside when the turn ends.
        requests.add("user:d", "Thanks!", 30);
        // (No reply: the run's background work continues, so its section stays open.)
        let (settled, changes) = settle(&followed, &requests, None, 31).unwrap().unwrap();
        assert_eq!(changes, vec!["u4 set aside: answered in the reply"]);
        assert_eq!(settled.revision, followed.revision + 1);
        assert!(settle(&settled, &requests, None, 32).unwrap().is_none());
        assert!(matches!(gate(&settled, &requests, false), Gate::Pass));
        // When the gate covers every tool, a set-aside newest request getting tool calls is
        // cited instead, which takes it off the set-aside list.
        let Gate::File(recite) = gate(&settled, &requests, true) else {
            panic!("a set-aside newest request is cited for tool work");
        };
        let (recited, _) = apply(&settled, recite, 32).unwrap();
        assert!(recited.set_aside.is_empty());
        assert!(matches!(gate(&recited, &requests, true), Gate::Pass));

        // With no section open, the next request opens a new one.
        let (closed, _) = apply(
            &recited,
            write(serde_json::json!({"section":{"id":"s1","status":"done",
                "summary":"Login redirect and CSS fixed."}})),
            33,
        )
        .unwrap();
        requests.add("user:e", "Add a dark theme", 40);
        let Gate::File(second) = gate(&closed, &requests, false) else {
            panic!("a new request opens a section");
        };
        assert_eq!(second.section.id, None);
        assert_eq!(second.section.title.as_deref(), Some("Add a dark theme"));

        let (unknown, _) = apply(
            &recited,
            write(serde_json::json!({"section":{"id":"s1","requests":["u9"]}})),
            41,
        )
        .unwrap();
        assert_eq!(unknown_requests(&recited, &unknown, &requests), vec!["u9"]);
        assert!(apply(
            &recited,
            write(serde_json::json!({"set_aside":[{"request":"x1","reason":"bad"}]})),
            42
        )
        .is_err());
    }

    /// Only the newest requests are cited by one filing write; older unfiled ones are set
    /// aside, so a backlog never needs another write on the next call.
    #[test]
    fn a_backlog_of_unfiled_requests_is_set_aside_except_the_newest() {
        let mut requests = Requests::default();
        for index in 0..20 {
            requests.add(&format!("user:{index}"), &format!("Message {index}"), index);
        }
        let Gate::File(filing) = gate(&List::default(), &requests, false) else {
            panic!("unfiled requests are filed");
        };
        let (filed, _) = apply(&List::default(), filing, 50).unwrap();
        assert_eq!(filed.sections[0].requests.len(), MAX_FILED);
        assert_eq!(filed.set_aside.len(), 20 - MAX_FILED);
        assert_eq!(filed.sections[0].requests[0], "u5");
        assert!(matches!(gate(&filed, &requests, false), Gate::Pass));
    }

    /// A 65th section takes the place of the oldest closed one, whose requests stay answered;
    /// an open section is never dropped.
    #[test]
    fn a_full_list_drops_its_oldest_closed_section() {
        let mut requests = Requests::default();
        let mut list = List::default();
        for index in 0..MAX_SECTIONS {
            requests.add(&format!("user:{index}"), &format!("Message {index}"), 1);
            let label = format!("u{}", index + 1);
            list = apply(
                &list,
                write(
                    serde_json::json!({"section":{"title":format!("Work {index}"),
                    "requests":[label]}}),
                ),
                1,
            )
            .unwrap()
            .0;
        }
        requests.add("user:new", "One more thing", 2);
        let new = || write(serde_json::json!({"section":{"title":"More work","requests":["u65"]}}));
        // Every section is open: refused, nothing is lost.
        assert!(apply(&list, new(), 2).is_err());
        for id in ["s2", "s3"] {
            list = apply(
                &list,
                write(serde_json::json!({"section":{"id":id,"status":"done",
                    "summary":"Finished and checked."}})),
                2,
            )
            .unwrap()
            .0;
        }
        let (next, changes) = apply(&list, new(), 3).unwrap();
        assert_eq!(changes[0], "s2 left the list (oldest closed section)");
        assert_eq!(next.sections.len(), MAX_SECTIONS);
        assert!(section(&next, "s1").is_some() && section(&next, "s2").is_none());
        assert_eq!(next.set_aside.len(), 1);
        assert_eq!(next.set_aside[0].request, "u2");
        assert!(unfiled(&next, &requests).is_empty());
        assert!(unknown_requests(&list, &next, &requests).is_empty());
        assert!(matches!(gate(&next, &requests, true), Gate::Pass));
    }

    /// The usual slips cost no retry: `in_progress` on a section means open, and a guessed
    /// id for a new titled section gets the server's id.
    #[test]
    fn common_write_slips_are_accepted() {
        let (list, _) = apply(
            &List::default(),
            write(
                serde_json::json!({"section":{"id":"s1","title":"List the files",
                "status":"in_progress"},"steps":[{"label":"Run ls","status":"in_progress"}]}),
            ),
            1,
        )
        .unwrap();
        assert_eq!(list.sections[0].id, "s1");
        assert_eq!(list.sections[0].status, Status::Open);
        let (again, _) = apply(
            &list,
            write(serde_json::json!({"section":{"id":"s7","title":"Another task"}})),
            2,
        )
        .unwrap();
        assert_eq!(again.sections[1].id, "s2");
        assert!(apply(&list, write(serde_json::json!({"section":{"id":"s9"}})), 3).is_err());
        let (same, changes) = apply(
            &list,
            write(
                serde_json::json!({"section":{"id":"s1","status":"in_progress",
                "notes":"keep it short"}}),
            ),
            4,
        )
        .unwrap();
        assert_eq!(same.sections[0].status, Status::Open);
        assert_eq!(changes, vec!["s1 notes updated"]);
        let (planned, _) = apply(
            &list,
            write(serde_json::json!({"section":{"id":"s1"},"steps":[{"label":"Verify","status":"pending"}]})),
            5,
        )
        .unwrap();
        assert_eq!(planned.sections[0].steps[1].status, Status::Open);
    }

    /// The turn end closes open sections with no unfinished step, the reply as summary, in
    /// one revision; a section with an open step stays open.
    #[test]
    fn the_turn_end_closes_finished_sections() {
        let (list, _) = apply(
            &List::default(),
            write(serde_json::json!({"section":{"title":"Quick lookup"}})),
            1,
        )
        .unwrap();
        let (list, _) = apply(
            &list,
            write(serde_json::json!({"section":{"title":"Longer work"},
                "steps":[{"label":"First","status":"done"},{"label":"Second"}]})),
            2,
        )
        .unwrap();
        let (settled, changes) = settle(&list, &Requests::default(), Some("The answer is  42."), 3)
            .unwrap()
            .unwrap();
        assert_eq!(changes, vec!["s1 done"]);
        assert_eq!(settled.revision, list.revision + 1);
        assert_eq!(settled.sections[0].status, Status::Done);
        assert_eq!(
            settled.sections[0].summary,
            "Answered in the reply: The answer is 42."
        );
        assert_eq!(settled.sections[1].status, Status::Open);
        assert!(settle(&settled, &Requests::default(), Some("again"), 4)
            .unwrap()
            .is_none());
        // A long reply is cut, not refused.
        let long = "word ".repeat(200);
        let (cut_list, _) = settle(&list, &Requests::default(), Some(&long), 5)
            .unwrap()
            .unwrap();
        assert!(cut_list.sections[0].summary.len() <= SETTLE_SUMMARY);
        assert!(cut_list.sections[0].summary.ends_with('…'));
    }

    /// Docs the work opened get a last closeout step that only a decision per doc finishes,
    /// and a change after a decision needs a new one.
    #[test]
    fn opened_docs_need_a_closeout_decision_each() {
        let (list, _) = apply(
            &List::default(),
            write(serde_json::json!({"section":{"title":"Fix the swipe"},
                "steps":[{"label":"Edit code","status":"in_progress"}]})),
            1,
        )
        .unwrap();
        let (list, changes) = record_doc(&list, "docs/a.md", false, 2).unwrap().unwrap();
        assert!(changes.contains(&"s1.2 added: Close out: docs docs/a.md".to_owned()));
        assert!(record_doc(&list, "docs/a.md", false, 3).unwrap().is_none());
        // A later step stays ahead of the closeout step.
        let (list, _) = apply(
            &list,
            write(serde_json::json!({"section":{"id":"s1"},"steps":[{"label":"Verify"}]})),
            3,
        )
        .unwrap();
        assert!(list.sections[0].steps.last().unwrap().closeout);
        for refused in [
            serde_json::json!({"section":{"id":"s1"},
                "steps":[{"id":"s1.2","status":"cancelled","outcome":"not needed"}]}),
            serde_json::json!({"section":{"id":"s1"},"steps":[{"id":"s1.2","status":"done"}]}),
            serde_json::json!({"section":{"id":"s1","status":"cancelled"}}),
            serde_json::json!({"section":{"id":"s1"},
                "docs":[{"path":"docs/a.md","decision":"unchanged"}]}),
        ] {
            assert!(apply(&list, write(refused), 4).is_err());
        }
        let (list, _) = apply(
            &list,
            write(serde_json::json!({"section":{"id":"s1"},
                "steps":[{"id":"s1.1","status":"done"},{"id":"s1.3","status":"done"}]})),
            4,
        )
        .unwrap();
        // The turn end leaves the section open while the doc is undecided.
        assert!(settle(&list, &Requests::default(), Some("done"), 5)
            .unwrap()
            .is_none());
        let (list, changes) = apply(
            &list,
            write(
                serde_json::json!({"section":{"id":"s1"},"docs":[{"path":"docs/a.md",
                "decision":"unchanged","reason":"still matches the code"}]}),
            ),
            5,
        )
        .unwrap();
        assert!(changes.contains(&"s1.2 done".to_owned()));
        let (list, changes) = record_doc(&list, "docs/a.md", true, 6).unwrap().unwrap();
        assert!(changes.contains(&"s1.2 open".to_owned()));
        let (list, _) = apply(
            &list,
            write(serde_json::json!({"section":{"id":"s1"},
                "docs":[{"path":"docs/a.md","decision":"updated"}]})),
            7,
        )
        .unwrap();
        let (settled, _) = settle(&list, &Requests::default(), Some("done"), 8)
            .unwrap()
            .unwrap();
        assert_eq!(settled.sections[0].status, Status::Done);
    }

    /// Once only the Close out step is left, the step line asks to settle it now.
    #[test]
    fn the_step_line_asks_for_the_close_out_when_only_it_is_left() {
        let (list, _) = apply(
            &List::default(),
            write(serde_json::json!({"section":{"title":"Build"},
                "steps":[{"label":"Edit","status":"in_progress"}]})),
            1,
        )
        .unwrap();
        let (list, _) = record_doc(&list, "docs/a.md", true, 2).unwrap().unwrap();
        let mut texts = texts();
        texts["closeout_hint"] = serde_json::json!("Close out {section} now.");
        assert!(!step_line(&list, &texts)
            .unwrap()
            .contains("Close out s1 now"));
        let (list, _) = apply(
            &list,
            write(serde_json::json!({"section":{"id":"s1"},
                "steps":[{"id":"s1.1","status":"done","outcome":"edited"}]})),
            3,
        )
        .unwrap();
        let line = step_line(&list, &texts).unwrap();
        assert!(line.contains("Close out s1 now."), "{line}");
        assert!(line.contains("s1"), "{line}");
    }

    /// A Close out list too long for its label is counted there, and the turn-end reminder
    /// still names every item.
    #[test]
    fn the_reminder_lists_closeout_items_the_label_cannot_hold() {
        let (list, _) = apply(
            &List::default(),
            write(serde_json::json!({"section":{"title":"Build"},
                "steps":[{"label":"Edit","status":"in_progress"}]})),
            1,
        )
        .unwrap();
        let mut list = list;
        for n in 1..=16 {
            let path = format!("docs/some/long/folder/name_{n}.md");
            list = record_doc(&list, &path, true, 2).unwrap().unwrap().0;
        }
        let step = list.sections[0].steps.last().unwrap();
        assert_eq!(step.label, "Close out: 16 docs");
        let left = left_at_turn_end(&list, false).unwrap();
        assert!(left.contains("docs/some/long/folder/name_1.md"), "{left}");
        assert!(left.contains("docs/some/long/folder/name_16.md"), "{left}");
    }

    /// A guessed step id with a label adds a step, and an over-long outcome is cut.
    #[test]
    fn guessed_step_ids_and_long_outcomes_are_accepted() {
        let (list, _) = apply(
            &List::default(),
            write(serde_json::json!({"section":{"title":"List files"},
                "steps":[{"id":"st1","label":"Run ls","status":"done",
                    "outcome":"x".repeat(500)}]})),
            1,
        )
        .unwrap();
        assert_eq!(list.sections[0].steps[0].id, "s1.1");
        assert!(list.sections[0].steps[0].outcome.len() <= 240);
        // The same guess again reaches the same step, and closing the section finishes
        // its running step instead of refusing.
        let (list, _) = apply(
            &list,
            write(serde_json::json!({"section":{"title":"Check files"},
                "steps":[{"id":"st1","label":"Run ls","status":"in_progress"}]})),
            2,
        )
        .unwrap();
        let (list, _) = apply(
            &list,
            write(serde_json::json!({"section":{"id":"s2","status":"done",
                "summary":"Listed the workspace files and checked them."},
                "steps":[{"id":"st1","label":"Run ls","outcome":"three files"}]})),
            3,
        )
        .unwrap();
        assert_eq!(list.sections[1].steps.len(), 1);
        assert_eq!(list.sections[1].steps[0].status, Status::Done);
        assert_eq!(list.sections[1].status, Status::Done);
        assert!(apply(
            &list,
            write(
                serde_json::json!({"section":{"id":"s1"},"steps":[{"id":"s1.9","status":"done"}]})
            ),
            2
        )
        .is_err());
    }

    /// A wrong id is refused with the ids that exist, so one retry gets it right.
    #[test]
    fn a_wrong_id_names_the_current_ones() {
        let (list, _) = apply(
            &List::default(),
            write(serde_json::json!({"section":{"title":"Widget access"},
                "steps":[{"label":"Read routes"}]})),
            1,
        )
        .unwrap();
        let error = apply(&list, write(serde_json::json!({"section":{"id":"s4"}})), 2)
            .unwrap_err()
            .to_string();
        assert!(error.contains("No section s4"), "{error}");
        assert!(error.contains("s1 \"Widget access\""), "{error}");
        let error = apply(
            &list,
            write(serde_json::json!({"section":{"id":"s1"},"steps":[{"id":"s1.9"}]})),
            2,
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("its steps are s1.1"), "{error}");
    }

    /// Settling closes a section only when its steps are done or cancelled: a blocked step
    /// keeps it open. A refused settling write is skipped, never an error.
    #[test]
    fn a_blocked_step_keeps_its_section_open_at_turn_end() {
        let (list, _) = apply(
            &List::default(),
            write(serde_json::json!({"section":{"title":"Blocked work"},
                "steps":[{"label":"Needs a key","status":"blocked","outcome":"No API key"}]})),
            1,
        )
        .unwrap();
        let (list, _) = apply(
            &list,
            write(serde_json::json!({"section":{"title":"Finished work"},
                "steps":[{"label":"Done step","status":"done"},
                    {"label":"Dropped step","status":"cancelled","outcome":"Not needed"}]})),
            2,
        )
        .unwrap();
        let (settled, _) = settle(&list, &Requests::default(), Some("Reply text here."), 3)
            .unwrap()
            .unwrap();
        assert_eq!(settled.sections[0].status, Status::Open);
        assert_eq!(settled.sections[1].status, Status::Done);
    }

    /// An agent's blocked or cancelled step needs an outcome; one it already had counts.
    #[test]
    fn stopping_a_step_short_of_done_needs_a_reason() {
        let (list, _) = apply(
            &List::default(),
            write(serde_json::json!({"section":{"title":"Work"},
                "steps":[{"label":"One"},{"label":"Two","outcome":"Waiting on review"}]})),
            1,
        )
        .unwrap();
        let (next, _) = apply(
            &list,
            write(serde_json::json!({"section":{"id":"s1"},"steps":[
                {"id":"s1.1","status":"cancelled"},{"id":"s1.2","status":"blocked"}]})),
            2,
        )
        .unwrap();
        assert_eq!(missing_reasons(&list, &next), vec!["s1.1".to_owned()]);
    }

    /// The turn-end check names unfinished steps, and sections with no steps only after
    /// enough tool work; blocked, done and cancelled steps are not left.
    #[test]
    fn the_turn_end_check_names_the_work_left() {
        let (list, _) = apply(
            &List::default(),
            write(serde_json::json!({"section":{"title":"Release"},"steps":[
                {"label":"Edit","status":"done"},{"label":"Check","status":"in_progress"},
                {"label":"Release"},{"label":"Verify","status":"blocked","outcome":"No browser"}]})),
            1,
        )
        .unwrap();
        let (list, _) = apply(
            &list,
            write(serde_json::json!({"section":{"title":"Question"}})),
            2,
        )
        .unwrap();
        let left = left_at_turn_end(&list, false).unwrap();
        assert_eq!(
            left,
            "s1.2 \"Check\" (in progress); s1.3 \"Release\" (not started)"
        );
        let worked = left_at_turn_end(&list, true).unwrap();
        assert!(
            worked.ends_with("s2 \"Question\" has no steps for the work done"),
            "{worked}"
        );
        let texts = texts();
        let nudge = nudge_text(&texts, &left, 1, 2);
        assert!(nudge.starts_with("Reminder 1 of 2"), "{nudge}");
        assert!(nudge.contains("s1.3 \"Release\""), "{nudge}");
        assert!(left_after_nudges_text(&texts, &left, 2).contains("after 2 reminders"));
        let (done, _) = apply(
            &list,
            write(serde_json::json!({"section":{"id":"s1"},"steps":[
                {"id":"s1.2","status":"done"},{"id":"s1.3","status":"cancelled",
                "outcome":"Released elsewhere"}]})),
            3,
        )
        .unwrap();
        assert!(left_at_turn_end(&done, false).is_none());
    }
}
