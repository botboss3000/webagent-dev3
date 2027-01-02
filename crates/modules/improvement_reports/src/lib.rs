//! Friction detection (docs/issue-reporting.md): the app notices friction in tool
//! results (refusals, failures, empty searches, slow calls, very big results, stale builds);
//! the engine files each hit in the issue tracker, which opens an entry for it at once or
//! after repeats. Plain measurements (corrected calls, paging, rereads, results cut short, long
//! steps, a shell command's own exit code) are not friction and make no hit. The report,
//! draft and settle rules below served the retired Improvement Reports ability and are no
//! longer called. Every rule here is pure.
use anyhow::{anyhow, bail, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// The ability's id, and the key of its settings in an agent's ability settings.
pub const ID: &str = "improvement_reports";
/// The tool that drafts and settles entries.
pub const TOOL: &str = "improvement_write";
/// Entries one session keeps; later new kinds are dropped.
const MAX_ENTRIES: usize = 32;
/// Evidence snippets one entry keeps.
const MAX_EVIDENCE: usize = 8;
/// Call ids one entry keeps for compaction retention.
const MAX_CALLS: usize = 8;
/// Recalls of the same cut result in one run that count as friction: the cut was too small (#462 rule).
const RECALLS_BEFORE_FRICTION: u64 = 3;
/// The words of the section close refusal ([`blocking`]); a result saying them is the
/// reports' own gate, not friction.
const GATE_REFUSAL: &str = "cannot close while its improvement reports are unsettled";
/// The folder a proposed spec must be in.
pub const SPEC_FOLDER: &str = "docs/improvements/";

/// The ability's settings for one agent; a missing value takes its default.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    /// Whether the app records friction at all (off by default).
    pub enabled: bool,
    /// Tool calls the agent has after detection before the draft is overdue.
    pub draft_calls: u64,
    /// Turn-end reminders while entries are unsettled.
    pub turn_end_nudges: u64,
    /// Evidence bytes one entry keeps across its snippets.
    pub evidence_bytes: usize,
    /// What the agent does with friction it proposes to fix.
    pub instructions: String,
    empty_searches: u64,
    wait_seconds: u64,
    result_bytes: u64,
}

impl Settings {
    /// The settings in `value` (the agent's `improvement_reports` ability settings).
    #[must_use]
    pub fn from_value(value: &Value) -> Self {
        let number = |key: &str, default: u64| {
            value[key]
                .as_u64()
                .or_else(|| {
                    value[key]
                        .as_str()
                        .and_then(|text| text.trim().parse().ok())
                })
                .unwrap_or(default)
        };
        Self {
            enabled: value["enabled"] == true,
            draft_calls: number("draft_calls", 3),
            turn_end_nudges: number("turn_end_nudges", 2),
            evidence_bytes: usize::try_from(number("evidence_bytes", 2048)).unwrap_or(2048),
            instructions: value["instructions"]
                .as_str()
                .map_or(DEFAULT_INSTRUCTIONS, str::trim)
                .to_owned(),
            empty_searches: number("empty_searches", 3),
            wait_seconds: number("wait_seconds", 60),
            result_bytes: number("result_bytes", 32 * 1024),
        }
    }
}

/// The improvement instructions when the owner set none.
pub const DEFAULT_INSTRUCTIONS: &str = "Write each proposed improvement as a spec in \
    docs/improvements (see its README), extending an existing topic when one fits.";

/// Where an entry stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// Seen; no draft yet.
    #[default]
    Detected,
    /// The agent wrote its one-line proposal.
    Drafted,
    /// Settled with an outcome.
    Settled,
}

/// How an entry was settled.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// A spec was written; the note is its path under `docs/improvements/`.
    Proposed,
    /// Nothing to improve; the note says why.
    Expected,
    /// An existing spec covers it; the note is its path.
    Duplicate,
}

impl Outcome {
    fn word(self) -> &'static str {
        match self {
            Self::Proposed => "proposed",
            Self::Expected => "expected",
            Self::Duplicate => "duplicate",
        }
    }
}

/// One kind of friction (`tool: kind`) the session ran into.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct Entry {
    /// `r1`, `r2`, …
    pub id: String,
    pub key: String,
    pub count: u32,
    #[serde(default)]
    pub status: Status,
    /// The session's tool-call count when it was first seen.
    pub seen_at: u64,
    /// Snippets of what the tool results said, newest last.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<String>,
    /// History call ids of the counted results, kept whole by compaction until settled.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub calls: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub draft: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<Outcome>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
    /// The task list section open when it was first seen; closing that section waits for
    /// the entry to settle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section: Option<String>,
}

/// A session's report entries and its tool-call count.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct Reports {
    #[serde(default)]
    pub entries: Vec<Entry>,
    #[serde(default)]
    pub next: u32,
    /// Tool calls counted since the first entry, for the draft window.
    #[serde(default)]
    pub calls: u64,
}

/// The storage key of session `sid`'s reports.
#[must_use]
pub fn key(sid: &str) -> String {
    format!("session_improvements:{sid}")
}

/// The chat's Improvements panel (`GET /sessions/{sid}/improvements`): session reports as
/// stored under [`key`], newest first, each with its tool and kind split out and its newest
/// evidence; `settled` counts settled reports. Unreadable or missing data shows none.
#[must_use]
pub fn panel(stored: Option<Value>) -> Value {
    let reports: Reports = stored
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default();
    let settled = reports
        .entries
        .iter()
        .filter(|entry| entry.status == Status::Settled)
        .count();
    let rows: Vec<Value> = reports
        .entries
        .iter()
        .rev()
        .map(|entry| {
            let (tool, kind) = entry
                .key
                .split_once(": ")
                .unwrap_or(("", entry.key.as_str()));
            json!({
                "id": entry.id,
                "tool": tool,
                "kind": kind,
                "count": entry.count,
                "status": entry.status,
                "draft": entry.draft,
                "outcome": entry.outcome.map(Outcome::word),
                "note": entry.note,
                "section": entry.section,
                "evidence": entry.evidence.iter().rev().take(3).collect::<Vec<_>>(),
            })
        })
        .collect();
    json!({"reports": rows, "settled": settled, "total": reports.entries.len()})
}

/// The storage key of failed-build friction waiting for session `sid`'s next flush.
#[must_use]
pub fn pending_key(sid: &str) -> String {
    format!("improvement_pending:{sid}")
}

/// When a hit with no entry yet opens one (docs/issue-reporting.md, "When the app files").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Open {
    /// The first hit.
    AtOnce,
    /// Friction: repeats from several chats within a week.
    Friction,
    /// A refusal: the same one in several different chats within a day.
    AcrossChats,
}

/// One friction occurrence ready to record: its key, the call that showed it and a snippet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub key: String,
    pub call: Option<String>,
    pub evidence: String,
    /// The error text a refusal or failure gave, from which the tracker derives the cause
    /// its entry is keyed by; empty for anything else.
    pub cause: String,
    /// The priority a new entry gets: `high`, `normal` or `low`.
    pub priority: &'static str,
    /// When a new entry opens ([`Open`]); the engine maps it to the tracker's rule.
    pub open: Open,
    /// Content-free facts about the call ([`facts`]): tool, action, error code, broker
    /// task and job ids, duration. Never arguments or result text.
    pub meta: Value,
}

/// Longest id or name kept in a hit's facts.
const FACT_LIMIT: usize = 80;

/// `value` when it is a short token of letters, digits and `_-.:` (an id or an enum
/// value), else nothing: free text could carry user content, so it is never kept.
fn token(value: &Value) -> Option<String> {
    let text = value.as_str()?.trim();
    (!text.is_empty()
        && text.len() <= FACT_LIMIT
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_-.:".contains(c)))
    .then(|| text.to_owned())
}

/// The content-free facts of tool call `name` with `args` and `result`, for an
/// investigator to find the call (docs/issue-reporting.md, "Occurrence pointers").
fn facts(name: &str, args: &Value, result: &Value) -> Value {
    let mut meta = serde_json::Map::new();
    meta.insert("tool".into(), json!(name));
    let picks = [
        ("action", &args["action"]),
        ("status", &result["status"]),
        ("error_kind", &result["error_kind"]),
        ("broker_id", &args["broker_id"]),
        ("task_id", &args["task_id"]),
        ("job_id", &result["job_id"]),
        ("job_id", &result["output"]["job_id"]),
        ("job_id", &args["job_id"]),
    ];
    for (field, value) in picks {
        if !meta.contains_key(field) {
            if let Some(text) = token(value) {
                meta.insert(field.into(), json!(text));
            }
        }
    }
    if let Some(ms) = result["elapsed_ms"].as_u64() {
        meta.insert("elapsed_ms".into(), json!(ms));
    }
    Value::Object(meta)
}

/// Cut `text` to at most `max` characters on one line.
fn cut(text: &str, max: usize) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= max {
        line
    } else {
        let mut short: String = line.chars().take(max.saturating_sub(1)).collect();
        short.push('…');
        short
    }
}

/// Whether a tool result is the user's own choice or the repeat guard doing its job, not
/// friction: a call skipped because the user wrote first, a possible duplicate held, a call
/// the user denied, an approval left to expire, a browser call while they had the app closed
/// (also when the run then went on in the server browser), or one they stopped, did not allow or
/// kept the tab from.
pub fn user_side(result: &Value) -> bool {
    let kind = result["error_kind"].as_str().unwrap_or("");
    match result["status"].as_str().unwrap_or("") {
        "not_run" => true,
        "held" => matches!(kind, "possible_duplicate" | "repeat_reason_required"),
        "denied" => matches!(kind, "user_denied" | "approval_expired" | "repeat_declined"),
        "failed" => {
            result["app_closed"] == true
                || result["moved_to"] == "server"
                || matches!(
                    kind,
                    "page_held"
                        | "page_not_agreed"
                        | "extension_taken_over"
                        | "extension_not_agreed"
                        | "browser_cancelled"
                )
        }
        _ => false,
    }
}

#[cfg(test)]
mod user_side_tests {
    use super::user_side;
    use serde_json::json;

    #[test]
    fn user_choices_and_held_repeats_are_not_friction() {
        assert!(user_side(&json!({"status":"failed","app_closed":true})));
        assert!(user_side(&json!({"status":"failed","moved_to":"server"})));
        assert!(!user_side(&json!({"status":"failed"})));
        for (kind, theirs) in [
            ("page_held", true),
            ("page_not_agreed", true),
            ("extension_taken_over", true),
            ("extension_no_tab", false),
            ("browser_cancelled", true),
            ("page_engine", false),
        ] {
            let result = json!({"status":"failed","error_kind":kind});
            assert_eq!(user_side(&result), theirs, "{kind}");
        }
        for (status, kind) in [
            ("not_run", ""),
            ("held", "possible_duplicate"),
            ("held", "repeat_reason_required"),
            ("denied", "user_denied"),
            ("denied", "approval_expired"),
            ("denied", "repeat_declined"),
        ] {
            assert!(
                user_side(&json!({"status":status,"error_kind":kind})),
                "{status} {kind}"
            );
        }
        for result in [
            json!({"status":"denied","output":"Execution mode is not permitted"}),
            json!({"status":"error","error_kind":"outcome_unknown"}),
            json!({"status":"held","error_kind":"other"}),
        ] {
            assert!(!user_side(&result), "{result}");
        }
    }
}

/// The error text of a tool result: its error, message or reason.
fn error_text(result: &Value) -> Option<&str> {
    // Never `output` (#462 rule): that is the tool's own result text, which can hold content.
    ["error", "message", "reason"]
        .iter()
        .find_map(|field| result[*field].as_str().filter(|text| !text.is_empty()))
}

/// What a tool result said, for evidence: its error text with the call's values masked, cut
/// short. Never the result's output or the whole result: a tracker entry holds no tool output.
fn said(result: &Value, args: &Value) -> String {
    error_text(result).map_or_else(String::new, |text| cut(&mask_arguments(text, args), 300))
}

/// `text` with every value the call sent, and every key inside a nested value, replaced by
/// `…` where it stands as a whole word: refusals repeat names and paths from the arguments,
/// which must not reach an entry's key and would split one cause per value.
fn mask_arguments(text: &str, args: &Value) -> String {
    fn collect<'a>(value: &'a Value, nested: bool, found: &mut Vec<&'a str>) {
        match value {
            Value::String(text) => found.push(text.trim()),
            Value::Array(items) => items.iter().for_each(|item| collect(item, true, found)),
            Value::Object(fields) => {
                for (key, item) in fields {
                    if nested {
                        found.push(key);
                    }
                    collect(item, true, found);
                }
            }
            _ => {}
        }
    }
    let mut values = Vec::new();
    collect(args, false, &mut values);
    values.retain(|value| value.chars().count() >= 2);
    // Longest first, so a value inside another one does not split it.
    values.sort_unstable_by_key(|value| std::cmp::Reverse(value.len()));
    let mut text = text.to_owned();
    for value in values {
        let mut masked = String::with_capacity(text.len());
        let mut rest = text.as_str();
        while let Some(at) = rest.find(value) {
            let (before, after) = (&rest[..at], &rest[at + value.len()..]);
            masked.push_str(before);
            let whole = !masked.ends_with(char::is_alphanumeric)
                && !after.starts_with(char::is_alphanumeric);
            masked.push_str(if whole { "…" } else { value });
            rest = after;
        }
        masked.push_str(rest);
        text = masked;
    }
    text
}

/// The priority of a new entry for error kind `kind`, and whether its first hit opens one:
/// an uncertain effect, an unreadable file or a refused size stops work the first time.
fn weight(kind: &str, refused: bool) -> (&'static str, Open) {
    match kind {
        "outcome_unknown" => ("high", Open::AtOnce),
        "read_failed" | "too_large" => ("normal", Open::AtOnce),
        // A refusal tells the agent what to do; only many different chats making the same
        // mistake in a day point at the tool's own description (docs/issue-reporting.md).
        _ if refused => ("normal", Open::AcrossChats),
        _ => ("normal", Open::Friction),
    }
}

/// The friction events tool result `result` shows for the pending call on `run`, updating
/// the run's streak of empty searches.
pub fn events(run: &mut Value, result: &Value) -> Vec<Value> {
    let Some(name) = run["pending"]["name"].as_str().map(str::to_owned) else {
        return Vec::new();
    };
    let call = run["pending"]["call_id"].clone();
    let args = match &run["pending"]["arguments"] {
        Value::String(text) => serde_json::from_str(text).unwrap_or(Value::Null),
        Value::Null => run["pending"]["args"].clone(),
        other => other.clone(),
    };
    let status = result["status"].as_str().unwrap_or("");
    let meta = facts(&name, &args, result);
    let mut events = Vec::new();
    if matches!(status, "rejected" | "error")
        && ["output", "error"].iter().any(|field| {
            result[*field]
                .as_str()
                .is_some_and(|text| text.contains(GATE_REFUSAL))
        })
    {
        return events;
    }
    if user_side(result) {
        return events;
    }
    let keyed = |key: String, events: &mut Vec<Value>| {
        // Token waste is about the size or the pattern, never the text (#462 rule).
        events.push(json!({"key":key,"call":call,"said":"","meta":meta}));
    };
    if matches!(
        status,
        "rejected" | "failed" | "error" | "not_run" | "held" | "denied"
    ) {
        let error_kind = result["error_kind"]
            .as_str()
            .filter(|kind| !kind.is_empty());
        // A non-zero exit is usually the shell command's own answer.
        if error_kind.is_some() || name != "shell" || status != "failed" {
            let kind = error_kind.unwrap_or(status);
            // `cause` stays empty when the result has no error text, is a program's own output
            // or comes from an outside MCP server: those could carry user content, so they are
            // evidence, never a key.
            let foreign = (status == "failed" && error_kind.is_none()) || name.starts_with("mcp_");
            let text = error_text(result).filter(|_| !foreign).unwrap_or("");
            let cause = cut(&mask_arguments(text, &args), 300);
            events.push(json!({"key":format!("{name}: {kind}"),"call":call,
                "said":said(result, &args),"cause":cause,"kind":kind,
                "refused":status == "rejected","meta":meta}));
        }
    }
    // Token waste: the result's full size, a cut result paged back, a whole-file rewrite
    // for a small change.
    let bytes = result["output"]["full_output_bytes"]
        .as_u64()
        .unwrap_or_else(|| result.to_string().len() as u64);
    events.push(json!({"metric":"bytes","tool":name,"n":bytes,"call":call,"meta":meta}));
    // Paging back a cut result is the designed way to read it; only the same call recalled a
    // third time in one run says its cut is too small.
    if let Some(recalled) = args["tool_call_id"]
        .as_str()
        .filter(|_| name == "recall_compacted")
    {
        if !run["friction_recalls"].is_object() {
            run["friction_recalls"] = json!({});
        }
        let seen = run["friction_recalls"][recalled].as_u64().unwrap_or(0) + 1;
        run["friction_recalls"][recalled] = json!(seen);
        if seen == RECALLS_BEFORE_FRICTION {
            keyed(
                "recall_compacted: the same cut result paged back 3 times".into(),
                &mut events,
            );
        }
    }
    if name == "file_write" && status == "success" {
        let receipt = &result["output"]["write_receipt"];
        let before = receipt["lines_before"].as_u64().unwrap_or(0);
        let changed = receipt["diff_summary"]["added"].as_u64().unwrap_or(0)
            + receipt["diff_summary"]["removed"].as_u64().unwrap_or(0);
        if receipt["mode"] == "replace" && before >= 40 && changed * 4 < before {
            keyed(
                "file_write: whole file rewritten for a small change".into(),
                &mut events,
            );
        }
    }
    if name == "file_search" && status == "success" {
        let empty = result["output"]
            .as_str()
            .is_some_and(|output| output.is_empty() || output.starts_with("No matches"));
        let streak = if empty {
            run["friction_empty"].as_u64().unwrap_or(0) + 1
        } else {
            0
        };
        run["friction_empty"] = json!(streak);
        if empty {
            events.push(json!({"metric":"empty","tool":name,"n":streak,"call":call,"meta":meta}));
        }
    }
    if let Some(ms) = result["elapsed_ms"].as_u64() {
        events.push(json!({"metric":"wait","tool":name,"n":ms / 1000,"call":call,"meta":meta}));
    }
    events
}

/// Turn noted friction `events` and pending build keys `builds` into hits, comparing
/// metrics with the thresholds in `settings`: a streak counts once, when it reaches its
/// threshold; every slow call and oversized result counts.
#[must_use]
pub fn hits(events: &[Value], builds: &Value, settings: &Settings) -> Vec<Hit> {
    let limits = [
        ("empty", settings.empty_searches),
        ("wait", settings.wait_seconds),
        ("bytes", settings.result_bytes),
    ];
    let mut hits = Vec::new();
    for event in events {
        let call = event["call"].as_str().map(str::to_owned);
        if let Some(key) = event["key"].as_str() {
            let (priority, open) = weight(
                event["kind"].as_str().unwrap_or(""),
                event["refused"].as_bool().unwrap_or(false),
            );
            hits.push(Hit {
                key: key.to_owned(),
                call,
                evidence: event["said"].as_str().unwrap_or("").to_owned(),
                cause: event["cause"].as_str().unwrap_or("").to_owned(),
                priority,
                open,
                meta: event["meta"].clone(),
            });
            continue;
        }
        let (Some(metric), Some(n)) = (event["metric"].as_str(), event["n"].as_u64()) else {
            continue;
        };
        let Some(&(_, limit)) = limits.iter().find(|(name, _)| *name == metric) else {
            continue;
        };
        let each = matches!(metric, "wait" | "bytes");
        if (each && n < limit) || (!each && n != limit) {
            continue;
        }
        let tool = event["tool"].as_str().unwrap_or("tool");
        let key = match metric {
            "empty" => format!("{tool}: {limit} empty searches in a row"),
            "bytes" => format!("{tool}: result over {limit} bytes"),
            _ => format!("{tool}: call over {limit}s"),
        };
        hits.push(Hit {
            key,
            call,
            evidence: format!("{metric} {n}"),
            cause: String::new(),
            priority: if metric == "bytes" { "low" } else { "normal" },
            open: if metric == "bytes" {
                Open::AtOnce
            } else {
                Open::Friction
            },
            meta: event["meta"].clone(),
        });
    }
    // Builds come last, so the ids [`preview`] gave the tool results' own hits hold.
    hits.extend(
        builds
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|key| key.as_str())
            .map(|key| Hit {
                key: key.to_owned(),
                call: None,
                evidence: "Reported by the build's background notice".into(),
                cause: String::new(),
                priority: "normal",
                open: Open::Friction,
                meta: Value::Null,
            }),
    );
    hits
}

/// The line that tells the agent report `id` opened for `key`.
fn opened_line(id: &str, key: &str, settings: &Settings) -> String {
    format!(
        "Friction recorded: {key}; report {id} opened. Add a one-line draft with {TOOL} \
         (report \"{id}\", draft) within {} tool calls, then settle it before its task \
         section ends.",
        settings.draft_calls
    )
}

/// What a tool result needs to know of the session's reports to name the ones it opens:
/// the next id and the kinds already recorded. The engine keeps it on the run between
/// flushes, so the line joins the result itself.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct Known {
    #[serde(default)]
    pub next: u32,
    #[serde(default)]
    pub keys: Vec<String>,
}

/// The [`Known`] view of `reports`.
#[must_use]
pub fn known(reports: &Reports) -> Known {
    Known {
        next: reports.next,
        keys: reports.entries.iter().map(|e| e.key.clone()).collect(),
    }
}

/// The lines for the reports `hits` will open when [`record`] runs at the next flush, with
/// the same ids, noting them in `known` so a later result in the same step opens no twin.
pub fn preview(known: &mut Known, hits: &[Hit], settings: &Settings) -> Vec<String> {
    let mut lines = Vec::new();
    for hit in hits {
        let key = cut(&hit.key, 120);
        if known.keys.contains(&key) || known.keys.len() >= MAX_ENTRIES {
            continue;
        }
        known.next += 1;
        lines.push(opened_line(&format!("r{}", known.next), &key, settings));
        known.keys.push(key);
    }
    lines
}

/// Record `hits` in `reports`: a new kind opens an entry linked to task list `section`, a
/// known one counts again (a settled one stays settled). Returns `(id, line)` for the
/// agent, one per new entry.
pub fn record(
    reports: &mut Reports,
    hits: &[Hit],
    settings: &Settings,
    section: Option<&str>,
) -> Vec<(String, String)> {
    let mut opened = Vec::new();
    for hit in hits {
        let key = cut(&hit.key, 120);
        let index = if let Some(index) = reports.entries.iter().position(|e| e.key == key) {
            let entry = &mut reports.entries[index];
            entry.count = entry.count.saturating_add(1);
            index
        } else {
            if reports.entries.len() >= MAX_ENTRIES {
                continue;
            }
            reports.next += 1;
            let id = format!("r{}", reports.next);
            opened.push((id.clone(), opened_line(&id, &key, settings)));
            reports.entries.push(Entry {
                id,
                key,
                count: 1,
                status: Status::Detected,
                seen_at: reports.calls,
                evidence: Vec::new(),
                calls: Vec::new(),
                draft: String::new(),
                outcome: None,
                note: String::new(),
                section: section.map(str::to_owned),
            });
            reports.entries.len() - 1
        };
        let entry = &mut reports.entries[index];
        if entry.status == Status::Settled {
            continue;
        }
        if let Some(call) = &hit.call {
            if !entry.calls.contains(call) && entry.calls.len() < MAX_CALLS {
                entry.calls.push(call.clone());
            }
        }
        let snippet = cut(&hit.evidence, 300);
        let used: usize = entry.evidence.iter().map(String::len).sum();
        if !snippet.is_empty()
            && !entry.evidence.contains(&snippet)
            && entry.evidence.len() < MAX_EVIDENCE
            && used + snippet.len() <= settings.evidence_bytes
        {
            entry.evidence.push(snippet);
        }
    }
    opened
}

/// Count one tool call for the draft window.
pub fn count_call(reports: &mut Reports) {
    reports.calls = reports.calls.saturating_add(1);
}

/// The arguments of `improvement_write`.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Write {
    /// The entry id (`r1`).
    pub report: String,
    /// A one-line proposal: what the fix could be.
    #[serde(default)]
    pub draft: Option<String>,
    #[serde(default)]
    pub settle: Option<Outcome>,
    /// For `proposed` and `duplicate`, the spec path; for `expected`, why.
    #[serde(default)]
    pub note: Option<String>,
}

/// Apply `write` to `reports`; the change line.
///
/// # Errors
/// An unknown report, an empty write, a bad draft or note, or a proposed/duplicate spec
/// path outside `docs/improvements/`.
pub fn write(reports: &mut Reports, write: Write) -> Result<String> {
    let ids = || {
        reports
            .entries
            .iter()
            .map(|e| format!("{} {}", e.id, e.key))
            .collect::<Vec<_>>()
            .join("; ")
    };
    let known = ids();
    let entry = reports
        .entries
        .iter_mut()
        .find(|entry| entry.id == write.report.trim())
        .ok_or_else(|| {
            anyhow!(
                "No report {}; this session's reports are: {}",
                write.report,
                if known.is_empty() { "none" } else { &known }
            )
        })?;
    if write.draft.is_none() && write.settle.is_none() {
        bail!("Give a draft, a settle outcome with a note, or both");
    }
    let mut changed = Vec::new();
    if let Some(draft) = write.draft.as_deref() {
        let draft = cut(draft, 300);
        if draft.chars().count() < 10 {
            bail!("A draft is one line of 10 to 300 characters: what the fix could be");
        }
        entry.draft = draft;
        if entry.status == Status::Detected {
            entry.status = Status::Drafted;
        }
        changed.push("drafted".to_owned());
    }
    if let Some(outcome) = write.settle {
        let note = cut(write.note.as_deref().unwrap_or(""), 300);
        match outcome {
            Outcome::Proposed | Outcome::Duplicate => {
                let path = note.trim_start_matches('/');
                if !path.starts_with(SPEC_FOLDER) || !path.ends_with(".md") || path.contains("..") {
                    bail!(
                        "settle \"{}\" needs note = the spec's path under {SPEC_FOLDER} \
                         (for example {SPEC_FOLDER}file-search-budget.md); write or extend \
                         the spec first",
                        outcome.word()
                    );
                }
            }
            Outcome::Expected => {
                if note.chars().count() < 10 {
                    bail!("settle \"expected\" needs note = why this is not a problem");
                }
            }
        }
        if entry.draft.is_empty() {
            entry.draft = note.clone();
        }
        entry.outcome = Some(outcome);
        entry.note = note;
        entry.status = Status::Settled;
        changed.push(outcome.word().to_owned());
    }
    Ok(format!(
        "{} {}: {}",
        entry.id,
        changed.join(", "),
        entry.key
    ))
}

/// Entries still to settle, each as `id key (Nx)`.
#[must_use]
pub fn unsettled(reports: &Reports) -> Vec<String> {
    reports
        .entries
        .iter()
        .filter(|entry| entry.status != Status::Settled)
        .map(|entry| format!("{} {} ({}x)", entry.id, entry.key, entry.count))
        .collect()
}

/// History call ids compaction keeps whole: those of unsettled entries.
#[must_use]
pub fn retained_calls(reports: &Reports) -> Vec<String> {
    reports
        .entries
        .iter()
        .filter(|entry| entry.status != Status::Settled)
        .flat_map(|entry| entry.calls.iter().cloned())
        .collect()
}

/// The report steps for this model call's guidance: one line per unsettled entry, with its
/// evidence and whether its draft is overdue; `compacting` adds the ask to draft now.
#[must_use]
pub fn steps(reports: &Reports, settings: &Settings, compacting: bool) -> Option<String> {
    let open: Vec<&Entry> = reports
        .entries
        .iter()
        .filter(|entry| entry.status != Status::Settled)
        .collect();
    if open.is_empty() {
        return None;
    }
    let mut lines = vec![format!(
        "Improvement reports to settle with {TOOL} before their task section closes, or \
         this turn ends when there is none ({}):",
        settings.instructions
    )];
    let mut overdue = false;
    for entry in open {
        let state = match entry.status {
            Status::Detected
                if reports.calls.saturating_sub(entry.seen_at) >= settings.draft_calls =>
            {
                overdue = true;
                "draft overdue".to_owned()
            }
            Status::Detected => "needs a draft".to_owned(),
            _ => format!("drafted: {}", entry.draft),
        };
        let evidence = entry
            .evidence
            .last()
            .map_or(String::new(), |text| format!("; evidence: {text}"));
        let section = entry
            .section
            .as_ref()
            .map_or(String::new(), |id| format!(", before {id} closes"));
        lines.push(format!(
            "- Report {}: {} ({}x{section}), {state}{evidence}",
            entry.id, entry.key, entry.count
        ));
    }
    if overdue {
        lines.push(format!(
            "Add the overdue drafts now with {TOOL}: one line each on what the fix could be."
        ));
    }
    if compacting {
        lines.push(
            "History is being compacted: draft every open report now so nothing is lost."
                .to_owned(),
        );
    }
    Some(lines.join("\n"))
}

/// The task list's sections as the reports see them: the one new friction joins
/// (`current`: the newest open section with work in progress, else the newest open one)
/// and those still at work (`busy`: open, with a step left besides the closeout step).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sections {
    pub current: Option<String>,
    pub busy: Vec<String>,
}

/// [`Sections`] of a stored task list document's `list` (crates/modules/chat task_list).
#[must_use]
pub fn sections(list: &Value) -> Sections {
    let unfinished = |status: &Value| matches!(status.as_str(), Some("open" | "in_progress"));
    let mut found = Sections::default();
    let mut working = None;
    for section in list["sections"].as_array().into_iter().flatten() {
        let Some(id) = section["id"].as_str() else {
            continue;
        };
        if !unfinished(&section["status"]) {
            continue;
        }
        let steps = section["steps"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        if steps.iter().any(|step| step["status"] == "in_progress") {
            working = Some(id.to_owned());
        }
        found.current = Some(id.to_owned());
        if steps
            .iter()
            .any(|step| unfinished(&step["status"]) && step["closeout"] != true)
        {
            found.busy.push(id.to_owned());
        }
    }
    if working.is_some() {
        found.current = working;
    }
    found
}

/// Unsettled entries that are due now: their section ended, is ending (no step left but
/// its closeout) or they have none. Entries of a section in `busy` wait for its end.
#[must_use]
pub fn due(reports: &Reports, busy: &[String]) -> Vec<String> {
    reports
        .entries
        .iter()
        .filter(|entry| entry.status != Status::Settled)
        .filter(|entry| entry.section.as_ref().is_none_or(|id| !busy.contains(id)))
        .map(|entry| format!("{} {} ({}x)", entry.id, entry.key, entry.count))
        .collect()
}

/// The refusal for a task list write that closes `closing` sections while entries linked
/// to them are unsettled, or `None`.
#[must_use]
pub fn blocking(reports: &Reports, closing: &[String]) -> Option<String> {
    let open: Vec<String> = reports
        .entries
        .iter()
        .filter(|entry| entry.status != Status::Settled)
        .filter(|entry| {
            entry
                .section
                .as_ref()
                .is_some_and(|id| closing.contains(id))
        })
        .map(|entry| format!("{} {}", entry.id, entry.key))
        .collect();
    (!open.is_empty()).then(|| {
        format!(
            "{} {GATE_REFUSAL}: {}. Settle each \
             first with {TOOL} (report, settle \"proposed\" with the spec path under \
             {SPEC_FOLDER}, \"duplicate\" with the existing spec's path, or \"expected\" \
             with why), then close the section.",
            closing.join(", "),
            open.join("; ")
        )
    })
}

/// The turn-end reminder `n` of the configured count for the [`due`] entries of `reports`
/// (sections in `busy` still at work), or `None`.
#[must_use]
pub fn nudge(reports: &Reports, settings: &Settings, n: u64, busy: &[String]) -> Option<String> {
    let left = due(reports, busy);
    if left.is_empty() || n > settings.turn_end_nudges {
        return None;
    }
    Some(format!(
        "Reminder {n} of {}: improvement reports are still open: {}. Before ending the turn, \
         settle each with {TOOL}: write or extend the spec ({}) and settle \"proposed\" with \
         its path, \"duplicate\" with the existing spec's path, or \"expected\" with why.",
        settings.turn_end_nudges,
        left.join(", "),
        settings.instructions
    ))
}

#[cfg(test)]
mod tests;
