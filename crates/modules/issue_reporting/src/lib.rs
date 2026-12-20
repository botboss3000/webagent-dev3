//! Issue Reporting (docs/issue-reporting.md): the installation's shared issue tracker.
//!
//! One database at `<state root>/db/issues.db` holds every feature, entry, occurrence and
//! comment, so what one session notices is visible to administrators and to later sessions.
//! This crate owns the tables, the queries, the duplicate search and the field rules; the
//! tools in `abilities/Core/issue_reporting` only read arguments and shape results.
use anyhow::Result;
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::{QueryBuilder, Row, SqlitePool};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use tokio::sync::Mutex;

/// The tool that submits an entry, records another occurrence or adds a comment.
pub const TOOL_WRITE: &str = "issue_write";
/// The tool that searches entries and reads one with its history (administrator only).
pub const TOOL_READ: &str = "issue_read";
/// The tool that claims, resolves, merges and curates features (administrator only).
pub const TOOL_MANAGE: &str = "issue_manage";

/// The kinds an entry may use, each with its own required fields.
pub const KINDS: &[&str] = &["bug", "improvement", "friction"];
/// The statuses an entry may hold. Validated here, not by the table: the set is workflow
/// state that grows by design, and a table constraint would force a rebuild each time.
pub const STATUSES: &[&str] = &[
    "open",
    "in_progress",
    "deferred",
    "unverified",
    "resolved",
    "wontfix",
    "duplicate",
];
/// The priorities an entry may hold.
pub const PRIORITIES: &[&str] = &["high", "normal", "low"];
/// The status filters `issue_read` accepts; `all` is not a stored status.
pub const STATUS_FILTERS: &[&str] = &[
    "open",
    "in_progress",
    "deferred",
    "unverified",
    "resolved",
    "wontfix",
    "duplicate",
    "all",
];
/// The actions `issue_write` accepts.
pub const WRITE_ACTIONS: &[&str] = &["submit", "occurrence", "comment"];
/// The actions `issue_read` accepts.
pub const READ_ACTIONS: &[&str] = &["search", "get", "calibration"];
/// The relations one entry may hold to another. `suggested` is the machine's word-overlap
/// guess, `same` an administrator-confirmed duplicate that keeps both rows, `regards` points
/// at a row without reopening it (a fix a new report resembles), and `dismissed` records a
/// rejected suggestion so the calibration can see both verdicts.
pub const LINK_KINDS: &[&str] = &["suggested", "same", "regards", "dismissed"];
/// The actions `issue_manage` accepts.
pub const MANAGE_ACTIONS: &[&str] = &[
    "claim",
    "revise",
    "resolve",
    "relate",
    "unlink",
    "verify",
    "set_status",
    "merge",
    "feature_rename",
    "feature_merge",
    "set_priority",
    "resolve_cause",
];
/// The verdicts `resolve_cause` records on one cause of an entry: `resolved` by a fix, or
/// `expected` for a refusal working as designed that should stop counting as a problem.
pub const CAUSE_STATUSES: &[&str] = &["resolved", "expected"];
/// Longest cause key, in characters.
pub const CAUSE_LIMIT: usize = 120;

/// Longest accepted entry title, in bytes.
pub const TITLE_LIMIT: usize = 200;
/// Longest accepted body, detail, symptom, evidence or proposal text, in bytes.
pub const TEXT_LIMIT: usize = 8 * 1024;
/// Longest accepted feature name, in bytes.
pub const FEATURE_LIMIT: usize = 120;
/// Longest accepted error signature, in bytes.
pub const SIGNATURE_LIMIT: usize = 200;
/// Longest accepted comment, in bytes.
pub const COMMENT_LIMIT: usize = 8 * 1024;
/// Longest stored copy of a revised field's previous text, so a revision trail with several
/// large fields still fits the one comment that keeps it.
const REVISE_EXCERPT_LIMIT: usize = 3_600;
/// How often `Issues::open` refreshes the tracker's rolling backup beside the database.
const BACKUP_INTERVAL_SECONDS: u64 = 3_600;
/// Longest accepted occurrence or resolution note, in bytes.
pub const NOTE_LIMIT: usize = 2_000;
/// Longest accepted resolution commit hash, broker release id or claimed broker task id, in bytes.
pub const COMMIT_LIMIT: usize = 200;
/// Entries one `issue_read` search returns at most.
pub const LIST_LIMIT: u64 = 50;
/// Entries one search returns when it names no limit.
pub const DEFAULT_LIST_LIMIT: u64 = 20;
/// Entries the tracker page loads at most.
pub const TABLE_LIMIT: i64 = 5_000;
/// Duplicate candidates one submission reports at most.
pub const MATCH_LIMIT: usize = 5;
/// Text overlap at or above this score counts as a duplicate candidate.
pub const MATCH_SCORE: f64 = 0.34;
/// Feature-name overlap at or above this score is offered as a similar name.
pub const FEATURE_SCORE: f64 = 0.5;
/// The feature friction the app detects on its own is filed under.
pub const DETECTED_FEATURE: &str = "Agent tools";

/// The tables and indexes the issue database needs; applied once per opened database.
const SCHEMA: &str = "\
CREATE TABLE IF NOT EXISTS features(
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  name TEXT NOT NULL COLLATE NOCASE UNIQUE,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS entries(
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  feature_id INTEGER NOT NULL REFERENCES features(id),
  kind TEXT NOT NULL CHECK(kind IN ('bug','improvement','friction')),
  status TEXT NOT NULL DEFAULT 'open',
  priority TEXT NOT NULL DEFAULT 'normal' CHECK(priority IN ('high','normal','low')),
  title TEXT NOT NULL,
  body TEXT NOT NULL,
  detail TEXT NOT NULL DEFAULT '',
  error_signature TEXT NOT NULL DEFAULT '',
  merged_into INTEGER REFERENCES entries(id),
  claimed_by TEXT NOT NULL DEFAULT '',
  claimed_task TEXT NOT NULL DEFAULT '',
  claimed_at INTEGER NOT NULL DEFAULT 0,
  created_by TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL,
  resolution_commit TEXT NOT NULL DEFAULT '',
  resolution_note TEXT NOT NULL DEFAULT '',
  resolved_at INTEGER NOT NULL DEFAULT 0,
  verified_at INTEGER NOT NULL DEFAULT 0,
  verified_by TEXT NOT NULL DEFAULT '',
  verified_commit TEXT NOT NULL DEFAULT '');
CREATE TABLE IF NOT EXISTS occurrences(
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  entry_id INTEGER NOT NULL REFERENCES entries(id),
  session_id TEXT NOT NULL DEFAULT '',
  note TEXT NOT NULL DEFAULT '',
  error_signature TEXT NOT NULL DEFAULT '',
  created_by TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  meta TEXT NOT NULL DEFAULT '{}');
CREATE TABLE IF NOT EXISTS comments(
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  entry_id INTEGER NOT NULL REFERENCES entries(id),
  body TEXT NOT NULL,
  created_by TEXT NOT NULL,
  created_at INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS links(
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  entry_id INTEGER NOT NULL REFERENCES entries(id),
  related_id INTEGER NOT NULL REFERENCES entries(id),
  kind TEXT NOT NULL CHECK(kind IN ('suggested','same','regards','dismissed')),
  score REAL NOT NULL DEFAULT 0,
  created_by TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  UNIQUE(entry_id,related_id));
CREATE TABLE IF NOT EXISTS cause_resolutions(
  entry_id INTEGER NOT NULL REFERENCES entries(id),
  cause TEXT NOT NULL,
  status TEXT NOT NULL,
  commit_ref TEXT NOT NULL DEFAULT '',
  note TEXT NOT NULL DEFAULT '',
  created_by TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  PRIMARY KEY(entry_id,cause));
CREATE INDEX IF NOT EXISTS entries_feature_status ON entries(feature_id,status,updated_at);
CREATE INDEX IF NOT EXISTS entries_signature ON entries(error_signature);
CREATE INDEX IF NOT EXISTS occurrences_entry ON occurrences(entry_id,created_at);
CREATE INDEX IF NOT EXISTS comments_entry ON comments(entry_id,created_at);
CREATE INDEX IF NOT EXISTS links_entry ON links(entry_id,kind);
CREATE INDEX IF NOT EXISTS links_related ON links(related_id,kind);";

/// Databases this process has opened, keyed by their path, so repeat tool calls in a run
/// reuse one pool instead of building a new one.
static POOLS: LazyLock<Mutex<HashMap<PathBuf, SqlitePool>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// `issue_write` arguments; each action reads only the fields it needs.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WriteArgs {
    /// One of [`WRITE_ACTIONS`].
    pub action: String,
    /// `submit`: one of [`KINDS`].
    #[serde(default)]
    pub kind: Option<String>,
    /// `submit`: the feature this belongs to; created by name when it is new.
    #[serde(default)]
    pub feature: Option<String>,
    /// `submit`: one line naming the entry.
    #[serde(default)]
    pub title: Option<String>,
    /// `submit` a bug: what went wrong.
    #[serde(default)]
    pub symptom: Option<String>,
    /// `submit` a bug: how it shows, such as the error text or the steps.
    #[serde(default)]
    pub evidence: Option<String>,
    /// `submit` an improvement: what could change.
    #[serde(default)]
    pub proposed_change: Option<String>,
    /// `submit` an improvement: what the change is worth.
    #[serde(default)]
    pub benefit: Option<String>,
    /// `submit` a friction: what made the work awkward.
    #[serde(default)]
    pub awkward: Option<String>,
    /// `submit` a friction: what it cost.
    #[serde(default)]
    pub cost: Option<String>,
    /// `submit` or `occurrence`: the error text that identifies this failure.
    #[serde(default)]
    pub error_signature: Option<String>,
    /// `submit`: file the entry even when similar entries exist.
    #[serde(default)]
    pub confirm_new: Option<bool>,
    /// `submit`: record another occurrence on entry `#N` instead of filing a new entry.
    #[serde(default)]
    pub add_to: Option<i64>,
    /// `occurrence` or `comment`: the entry number.
    #[serde(default)]
    pub entry: Option<i64>,
    /// `occurrence`: what was seen this time.
    #[serde(default)]
    pub note: Option<String>,
    /// `comment`: the text to append.
    #[serde(default)]
    pub body: Option<String>,
}

/// `issue_read` arguments.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReadArgs {
    /// One of [`READ_ACTIONS`].
    pub action: String,
    /// `search`: text to find in a title, body or detail.
    #[serde(default)]
    pub query: Option<String>,
    /// `search`: only this feature.
    #[serde(default)]
    pub feature: Option<String>,
    /// `search`: only this kind.
    #[serde(default)]
    pub kind: Option<String>,
    /// `search`: one of [`STATUS_FILTERS`]; `all` when omitted.
    #[serde(default)]
    pub status: Option<String>,
    /// `search`: rows to return, 1 to [`LIST_LIMIT`].
    #[serde(default)]
    pub limit: Option<u64>,
    /// `get`: the entry number.
    #[serde(default)]
    pub entry: Option<i64>,
}

/// `issue_manage` arguments; each action reads only the fields it needs.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManageArgs {
    /// One of [`MANAGE_ACTIONS`].
    pub action: String,
    /// `claim`, `resolve`, `set_priority`, `set_status`: the entry numbers to change.
    #[serde(default)]
    pub entries: Option<Vec<i64>>,
    /// `merge`: the duplicate entry number.
    #[serde(default)]
    pub entry: Option<i64>,
    /// `merge`: the canonical entry number to point at.
    #[serde(default)]
    pub into: Option<i64>,
    /// `relate` and `unlink`: the relation kind, one of [`LINK_KINDS`] minus `dismissed`
    /// for `relate` (a dismissal is what `unlink` records).
    #[serde(default)]
    pub kind: Option<String>,
    /// `feature_rename` and `feature_merge`: the feature to rename or fold in.
    #[serde(default)]
    pub feature: Option<String>,
    /// `feature_rename` and `feature_merge`: the new or target feature name.
    #[serde(default)]
    pub name: Option<String>,
    /// `set_priority`: one of [`PRIORITIES`].
    #[serde(default)]
    pub priority: Option<String>,
    /// `resolve`: `resolved` (default), `wontfix` or `unverified`; `set_status`: one of
    /// `open`, `in_progress`, `deferred` or `unverified`.
    #[serde(default)]
    pub status: Option<String>,
    /// `resolve` or `set_status` `unverified`: the note stored on each entry.
    #[serde(default)]
    pub note: Option<String>,
    /// `resolve` or `set_status` `unverified`: the commit hash or broker release id that
    /// delivered the fix; `verify`: the commit the premise was checked against.
    #[serde(default)]
    pub commit: Option<String>,
    /// `revise`: the entry's new one-line title.
    #[serde(default)]
    pub title: Option<String>,
    /// `revise`: the entry's new body text, the kind's first field.
    #[serde(default)]
    pub body: Option<String>,
    /// `revise`: the entry's new detail text, the kind's second field.
    #[serde(default)]
    pub detail: Option<String>,
    /// `revise`: the entry's new error signature.
    #[serde(default)]
    pub error_signature: Option<String>,
    /// `claim`: the broker task id doing the work, recorded with the claim.
    #[serde(default)]
    pub broker_id: Option<String>,
    /// `resolve_cause`: the cause key, as `issue_read` `get` lists it under `causes`.
    #[serde(default)]
    pub cause: Option<String>,
}

/// Why `args` cannot be written, or `None` when they can.
#[must_use]
pub fn check_write(args: &WriteArgs) -> Option<String> {
    match args.action.trim() {
        "submit" => {
            if let Some(entry) = args.add_to {
                if entry < 1 {
                    return Some("add_to must be a positive entry number".to_owned());
                }
                return optional_bounded(
                    args.error_signature.as_deref(),
                    SIGNATURE_LIMIT,
                    "error_signature",
                )
                .or_else(|| optional_bounded(args.note.as_deref(), NOTE_LIMIT, "note"));
            }
            let kind = match args.kind.as_deref().map(str::trim) {
                Some(kind) if KINDS.contains(&kind) => kind,
                Some(other) => {
                    return Some(format!(
                        "kind must be one of {}, not {other}",
                        KINDS.join(", ")
                    ))
                }
                None => return Some(format!("kind is required: one of {}", KINDS.join(", "))),
            };
            bounded(
                args.feature.as_deref().unwrap_or(""),
                FEATURE_LIMIT,
                "feature",
            )
            .or_else(|| bounded(args.title.as_deref().unwrap_or(""), TITLE_LIMIT, "title"))
            .or_else(|| match kind {
                "bug" => bounded(args.symptom.as_deref().unwrap_or(""), TEXT_LIMIT, "symptom")
                    .or_else(|| {
                        bounded(
                            args.evidence.as_deref().unwrap_or(""),
                            TEXT_LIMIT,
                            "evidence",
                        )
                    }),
                "improvement" => bounded(
                    args.proposed_change.as_deref().unwrap_or(""),
                    TEXT_LIMIT,
                    "proposed_change",
                )
                .or_else(|| bounded(args.benefit.as_deref().unwrap_or(""), TEXT_LIMIT, "benefit")),
                _ => bounded(args.awkward.as_deref().unwrap_or(""), TEXT_LIMIT, "awkward")
                    .or_else(|| bounded(args.cost.as_deref().unwrap_or(""), TEXT_LIMIT, "cost")),
            })
            .or_else(|| {
                optional_bounded(
                    args.error_signature.as_deref(),
                    SIGNATURE_LIMIT,
                    "error_signature",
                )
            })
        }
        "occurrence" => match args.entry {
            Some(entry) if entry >= 1 => optional_bounded(args.note.as_deref(), NOTE_LIMIT, "note"),
            Some(_) => Some("entry must be a positive entry number".to_owned()),
            None => Some("entry is required: the entry number this happened to".to_owned()),
        },
        "comment" => match args.entry {
            Some(entry) if entry >= 1 => {
                bounded(args.body.as_deref().unwrap_or(""), COMMENT_LIMIT, "body")
            }
            Some(_) => Some("entry must be a positive entry number".to_owned()),
            None => Some("entry is required: the entry number to comment on".to_owned()),
        },
        other => Some(format!(
            "action must be one of {}, not {other}",
            WRITE_ACTIONS.join(", ")
        )),
    }
}

/// Why `args` cannot be read, or `None` when they can.
#[must_use]
pub fn check_read(args: &ReadArgs) -> Option<String> {
    match args.action.trim() {
        "search" => {
            if let Some(kind) = args.kind.as_deref().map(str::trim) {
                if !KINDS.contains(&kind) {
                    return Some(format!("kind must be one of {}", KINDS.join(", ")));
                }
            }
            if let Some(status) = args.status.as_deref().map(str::trim) {
                if !STATUS_FILTERS.contains(&status) {
                    return Some(format!(
                        "status must be one of {}",
                        STATUS_FILTERS.join(", ")
                    ));
                }
            }
            if let Some(limit) = args.limit {
                if limit < 1 || limit > LIST_LIMIT {
                    return Some(format!("limit must be between 1 and {LIST_LIMIT}"));
                }
            }
            optional_bounded(args.query.as_deref(), TEXT_LIMIT, "query")
                .or_else(|| optional_bounded(args.feature.as_deref(), FEATURE_LIMIT, "feature"))
        }
        "get" => match args.entry {
            Some(entry) if entry >= 1 => None,
            _ => Some("entry must be a positive entry number".to_owned()),
        },
        "calibration" => None,
        other => Some(format!(
            "action must be one of {}, not {other}",
            READ_ACTIONS.join(", ")
        )),
    }
}

/// Why `args` cannot be managed, or `None` when they can.
#[must_use]
pub fn check_manage(args: &ManageArgs) -> Option<String> {
    let entries = args.entries.as_deref().unwrap_or(&[]);
    match args.action.trim() {
        "claim" => required_entries(entries).or_else(|| {
            bounded(
                args.broker_id.as_deref().unwrap_or(""),
                COMMIT_LIMIT,
                "broker_id",
            )
        }),
        "resolve" => required_entries(entries).or_else(|| {
            match args.status.as_deref().unwrap_or("resolved").trim() {
                "resolved" | "wontfix" | "unverified" => {
                    bounded(args.commit.as_deref().unwrap_or(""), COMMIT_LIMIT, "commit")
                        .or_else(|| bounded(args.note.as_deref().unwrap_or(""), NOTE_LIMIT, "note"))
                }
                other => Some(format!(
                    "status must be resolved, unverified or wontfix, not {other}"
                )),
            }
        }),
        "merge" => {
            let entry = args.entry.unwrap_or(0);
            let into = args.into.unwrap_or(0);
            if entry < 1 || into < 1 {
                return Some("entry and into must be positive entry numbers".to_owned());
            }
            if entry == into {
                return Some("entry and into must be different entries".to_owned());
            }
            None
        }
        "revise" => match args.entry {
            Some(entry) if entry >= 1 => {
                let fields = [
                    ("title", args.title.as_deref(), TITLE_LIMIT),
                    ("body", args.body.as_deref(), TEXT_LIMIT),
                    ("detail", args.detail.as_deref(), TEXT_LIMIT),
                    (
                        "error_signature",
                        args.error_signature.as_deref(),
                        SIGNATURE_LIMIT,
                    ),
                    ("feature", args.feature.as_deref(), FEATURE_LIMIT),
                    ("kind", args.kind.as_deref(), TITLE_LIMIT),
                ];
                if fields.iter().all(|(_, value, _)| value.is_none()) {
                    return Some(
                        "revise needs at least one of title, body, detail, error_signature, \
                         feature, kind"
                            .to_owned(),
                    );
                }
                if let Some(kind) = args.kind.as_deref().map(str::trim) {
                    if !KINDS.contains(&kind) {
                        return Some(format!(
                            "kind must be one of {}, not {kind}",
                            KINDS.join(", ")
                        ));
                    }
                }
                fields
                    .iter()
                    .filter_map(|(field, value, limit)| optional_bounded(*value, *limit, field))
                    .next()
            }
            Some(_) => Some("entry must be a positive entry number".to_owned()),
            None => Some("entry is required: the entry to revise".to_owned()),
        },
        "relate" | "unlink" => {
            let entry = args.entry.unwrap_or(0);
            let into = args.into.unwrap_or(0);
            if entry < 1 || into < 1 {
                return Some("entry and into must be positive entry numbers".to_owned());
            }
            if entry == into {
                return Some("entry and into must be different entries".to_owned());
            }
            if args.action.trim() == "unlink" {
                return None;
            }
            match args.kind.as_deref().map(str::trim) {
                Some(kind) if LINK_KINDS.contains(&kind) && kind != "dismissed" => None,
                Some(_) => Some(format!(
                    "kind must be one of {}, not dismissed (unlink records that)",
                    LINK_KINDS.join(", ")
                )),
                None => Some("kind is required: suggested, same or regards".to_owned()),
            }
        }
        "verify" => required_entries(entries)
            .or_else(|| bounded(args.commit.as_deref().unwrap_or(""), COMMIT_LIMIT, "commit")),
        "set_status" => {
            required_entries(entries).or_else(|| match args.status.as_deref().map(str::trim) {
                Some(status) if ["open", "in_progress", "deferred"].contains(&status) => None,
                Some("unverified") => {
                    bounded(args.commit.as_deref().unwrap_or(""), COMMIT_LIMIT, "commit")
                        .or_else(|| optional_bounded(args.note.as_deref(), NOTE_LIMIT, "note"))
                }
                Some(other) => Some(format!(
                    "set_status takes open, in_progress, deferred or unverified, not {other}; \
                     resolve and merge own resolved and wontfix rows"
                )),
                None => {
                    Some("status is required: open, in_progress, deferred or unverified".to_owned())
                }
            })
        }
        "feature_rename" | "feature_merge" => bounded(
            args.feature.as_deref().unwrap_or(""),
            FEATURE_LIMIT,
            "feature",
        )
        .or_else(|| bounded(args.name.as_deref().unwrap_or(""), FEATURE_LIMIT, "name"))
        .or_else(|| {
            let feature = args.feature.as_deref().unwrap_or("").trim();
            let name = args.name.as_deref().unwrap_or("").trim();
            if feature.eq_ignore_ascii_case(name) {
                Some("feature and name must be different feature names".to_owned())
            } else {
                None
            }
        }),
        "resolve_cause" => {
            if args.entry.unwrap_or(0) < 1 {
                return Some("entry is required: the entry the cause belongs to".to_owned());
            }
            match args.status.as_deref().unwrap_or("resolved").trim() {
                "resolved" | "expected" => bounded(
                    args.cause.as_deref().unwrap_or(""),
                    SIGNATURE_LIMIT,
                    "cause",
                )
                .or_else(|| optional_bounded(args.commit.as_deref(), COMMIT_LIMIT, "commit"))
                .or_else(|| optional_bounded(args.note.as_deref(), NOTE_LIMIT, "note")),
                other => Some(format!("status must be resolved or expected, not {other}")),
            }
        }
        "set_priority" => required_entries(entries).or_else(|| {
            match args.priority.as_deref().unwrap_or("").trim() {
                priority if PRIORITIES.contains(&priority) => None,
                other => Some(format!(
                    "priority must be one of {}, not {other}",
                    PRIORITIES.join(", ")
                )),
            }
        }),
        other => Some(format!(
            "action must be one of {}, not {other}",
            MANAGE_ACTIONS.join(", ")
        )),
    }
}

/// Why a non-administrator cannot use `issue_read` or `issue_manage`, or `None` for an
/// administrator. The tool manifests narrow both tools to the administrator tier; this is
/// the second check, made against the caller's live access.
#[must_use]
pub fn check_administrator(administrator: bool) -> Option<String> {
    if administrator {
        None
    } else {
        Some("Only an administrator can search, read or manage the issue tracker".to_owned())
    }
}

/// Why `entries` is not a usable set, or `None` when it is.
fn required_entries(entries: &[i64]) -> Option<String> {
    if entries.is_empty() {
        return Some("entries is required: one or more entry numbers".to_owned());
    }
    if entries.iter().any(|entry| *entry < 1) {
        return Some("entries must be positive entry numbers".to_owned());
    }
    None
}

/// Why `value` cannot be used for `field`, or `None` when it can.
fn bounded(value: &str, limit: usize, field: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty() {
        return Some(format!("{field} must not be empty"));
    }
    if value.len() > limit
        || value
            .chars()
            .any(|character| character.is_control() && character != '\n' && character != '\t')
    {
        return Some(format!(
            "{field} exceeds {limit} bytes or contains control characters"
        ));
    }
    None
}

/// `bounded` for an optional field: absent is accepted.
fn optional_bounded(value: Option<&str>, limit: usize, field: &str) -> Option<String> {
    value.and_then(|text| bounded(text, limit, field))
}

/// The lowercase words of `text` that are at least three characters long.
fn tokens(text: &str) -> BTreeSet<String> {
    text.split(|character: char| !character.is_alphanumeric())
        .filter(|word| word.chars().count() >= 3)
        .map(str::to_lowercase)
        .collect()
}

/// The cause an occurrence's error text points at, so one entry's occurrences group by what
/// actually went wrong. Keeps the text up to its first sentence or clause break, then masks
/// every word holding a digit or a slash, or quoted, as `…` (ids, sizes, paths and values
/// differ between occurrences of one cause). Computed when read, so it covers every
/// occurrence already stored.
#[must_use]
pub fn cause_key(note: &str) -> String {
    let text = note.trim();
    let end = [": ", ". ", "; ", "\n"]
        .iter()
        .filter_map(|mark| text.find(mark))
        .min()
        .unwrap_or(text.len());
    let mut words: Vec<&str> = Vec::new();
    for word in text[..end].trim_end_matches('.').split_whitespace() {
        let masked = word.chars().any(|c| c.is_ascii_digit() || c == '/')
            || word.starts_with(['\'', '"', '`']);
        let word = if masked { "…" } else { word };
        if !(word == "…" && words.last() == Some(&"…")) {
            words.push(word);
        }
    }
    let key = clip(&words.join(" "), CAUSE_LIMIT);
    if key.is_empty() {
        "(no error text)".to_owned()
    } else {
        key
    }
}

/// Jaccard overlap of `a` and `b`'s words, from 0.0 to 1.0.
#[must_use]
pub fn similarity(a: &str, b: &str) -> f64 {
    let a = tokens(a);
    let b = tokens(b);
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let shared = a.intersection(&b).count();
    let union = a.union(&b).count();
    if union == 0 {
        return 0.0;
    }
    f64::from(u32::try_from(shared).unwrap_or(u32::MAX))
        / f64::from(u32::try_from(union).unwrap_or(u32::MAX))
}

/// The shared issue tracker for one state root.
#[derive(Clone)]
pub struct Issues {
    pool: SqlitePool,
}

impl Issues {
    /// Open (or reuse) the issue database under `root`, create its tables, and refresh the
    /// rolling backup when it is stale.
    pub async fn open(root: &Path) -> Result<Self> {
        let directory = root.join("db");
        std::fs::create_dir_all(&directory)?;
        let path = directory.join("issues.db");
        let pool = {
            let mut pools = POOLS.lock().await;
            match pools.get(&path) {
                Some(pool) => pool.clone(),
                None => {
                    let pool = webagent_storage::pool::open_pool(&path, false, false).await?;
                    sqlx::raw_sql(SCHEMA).execute(&pool).await?;
                    // Databases made before occurrence pointers lack the column.
                    let has_meta: i64 = sqlx::query_scalar(
                        "SELECT COUNT(*) FROM pragma_table_info('occurrences') WHERE name='meta'",
                    )
                    .fetch_one(&pool)
                    .await?;
                    if has_meta == 0 {
                        sqlx::raw_sql(
                            "ALTER TABLE occurrences ADD COLUMN meta TEXT NOT NULL DEFAULT '{}'",
                        )
                        .execute(&pool)
                        .await?;
                    }
                    pools.insert(path.clone(), pool.clone());
                    pool
                }
            }
        };
        let issues = Self { pool };
        issues.snapshot_if_stale(&path).await;
        Ok(issues)
    }

    /// Refresh `<db>/issues-backup.db` when it is missing or older than
    /// [`BACKUP_INTERVAL_SECONDS`]. Best effort: a failed or skipped snapshot never fails
    /// the tracker, and the next open retries.
    ///
    /// The database is the system of record and nothing else keeps its history, so this
    /// bounds any loss to the filings of one hour. `VACUUM INTO` refuses to overwrite an
    /// existing file, so the snapshot is staged beside the target and renamed over it; the
    /// state root is the app's own directory, never request input.
    async fn snapshot_if_stale(&self, path: &Path) {
        let backup = path.with_file_name("issues-backup.db");
        let stale = match std::fs::metadata(&backup) {
            Ok(meta) => meta.modified().map_or(true, |at| {
                at.elapsed()
                    .map_or(true, |age| age.as_secs() >= BACKUP_INTERVAL_SECONDS)
            }),
            Err(_) => true,
        };
        if !stale {
            return;
        }
        let staged = path.with_file_name("issues-backup.staging.db");
        let _ = std::fs::remove_file(&staged);
        let statement = format!(
            "VACUUM INTO '{}'",
            staged.to_string_lossy().replace('\'', "''")
        );
        match sqlx::query(&statement).execute(&self.pool).await {
            Ok(_) => {
                let _ = std::fs::rename(&staged, &backup);
            }
            Err(_) => {
                let _ = std::fs::remove_file(&staged);
            }
        }
    }

    /// The feature `name` already stored, whatever its case.
    async fn feature_id(&self, name: &str) -> Result<Option<i64>> {
        Ok(
            sqlx::query_scalar::<_, i64>("SELECT id FROM features WHERE name=?")
                .bind(name.trim())
                .fetch_optional(&self.pool)
                .await?,
        )
    }

    /// Every stored feature name.
    async fn feature_names(&self) -> Result<Vec<String>> {
        Ok(
            sqlx::query_scalar::<_, String>("SELECT name FROM features ORDER BY name")
                .fetch_all(&self.pool)
                .await?,
        )
    }

    /// Stored feature names close to `name`, for the hint a new feature reports.
    async fn similar_features(&self, name: &str) -> Result<Vec<String>> {
        let name = name.trim();
        let mut scored: Vec<(f64, String)> = self
            .feature_names()
            .await?
            .into_iter()
            .filter(|existing| !existing.eq_ignore_ascii_case(name))
            .map(|existing| (similarity(name, &existing), existing))
            .filter(|(score, _)| *score >= FEATURE_SCORE)
            .collect();
        scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
        Ok(scored.into_iter().take(3).map(|(_, name)| name).collect())
    }

    /// The id of feature `name`, creating it when it is new.
    async fn ensure_feature(&self, name: &str) -> Result<i64> {
        let name = name.trim();
        let now = unix_now();
        sqlx::query("INSERT OR IGNORE INTO features(name,created_at,updated_at) VALUES(?,?,?)")
            .bind(name)
            .bind(now)
            .bind(now)
            .execute(&self.pool)
            .await?;
        sqlx::query_scalar::<_, i64>("SELECT id FROM features WHERE name=?")
            .bind(name)
            .fetch_one(&self.pool)
            .await
            .map_err(Into::into)
    }

    /// Open and in-progress entries in `feature_id` that read like `text` or carry the same
    /// error signature, best first.
    async fn duplicate_matches(
        &self,
        feature_id: i64,
        text: &str,
        signature: &str,
    ) -> Result<Vec<Value>> {
        // Every status is searched: open rows can take an occurrence, fixed or closed rows can
        // only be pointed at, and a report that resembles a fixed row is the most useful intake
        // hint there is. The caller decides by the match's `status` and `matched_on`.
        let rows = sqlx::query(
            "SELECT id,title,body,detail,error_signature,kind,status FROM entries
             WHERE feature_id=? ORDER BY id",
        )
        .bind(feature_id)
        .fetch_all(&self.pool)
        .await?;
        let wanted = signature.trim().to_lowercase();
        let mut matches: Vec<(f64, Value)> = Vec::new();
        for row in &rows {
            let stored: String = row.get("error_signature");
            let by_signature = !wanted.is_empty() && wanted == stored.trim().to_lowercase();
            let existing = format!(
                "{} {} {}",
                row.get::<String, _>("title"),
                row.get::<String, _>("body"),
                row.get::<String, _>("detail")
            );
            let score = if by_signature {
                1.0
            } else {
                similarity(text, &existing)
            };
            if score >= MATCH_SCORE {
                matches.push((
                    score,
                    json!({
                        "entry": row.get::<i64, _>("id"),
                        "title": row.get::<String, _>("title"),
                        "kind": row.get::<String, _>("kind"),
                        "status": row.get::<String, _>("status"),
                        "score": score,
                        "matched_on": if by_signature {"error_signature"} else {"text"},
                    }),
                ));
            }
        }
        matches.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
        Ok(matches
            .into_iter()
            .take(MATCH_LIMIT)
            .map(|(_, candidate)| candidate)
            .collect())
    }

    /// Submit `args` as a new entry, or record another occurrence on `add_to`.
    /// `None` means `add_to` names no stored entry.
    pub async fn submit(&self, args: &WriteArgs, sid: &str, user: &str) -> Result<Option<Value>> {
        if let Some(entry) = args.add_to {
            let note = args.note.as_deref().unwrap_or("");
            let signature = args.error_signature.as_deref().unwrap_or("");
            return Ok(self
                .occurrence(entry, note, signature, sid, user)
                .await?
                .map(|occurrence| {
                    json!({
                        "created": false,
                        "entry": entry,
                        "occurrence": occurrence["occurrence"].clone(),
                    })
                }));
        }
        let feature = args.feature.as_deref().unwrap_or("").trim();
        let kind = args.kind.as_deref().unwrap_or("").trim();
        let title = args.title.as_deref().unwrap_or("").trim();
        let (body, detail) = kind_text(args);
        let body = body.trim();
        let detail = detail.trim();
        let signature = args.error_signature.as_deref().unwrap_or("").trim();
        let similar = self.similar_features(feature).await?;
        let feature_id = self.ensure_feature(feature).await?;
        let text = format!("{title} {body} {detail}");
        let matches = self.duplicate_matches(feature_id, &text, signature).await?;
        // Deterministic first: an exact signature match against a live row is the same
        // failure, so it becomes an occurrence there and no second row is filed. A filer
        // who disagrees passes confirm_new, which files a separate row linked to it.
        let signature_hit = matches.iter().find(|hit| {
            hit["matched_on"] == "error_signature"
                && matches!(hit["status"].as_str().unwrap_or(""), "open" | "in_progress")
        });
        if args.confirm_new != Some(true) {
            if let Some(hit) = signature_hit {
                let entry = hit["entry"].as_i64().unwrap_or_default();
                let occurrence = self
                    .occurrence(
                        entry,
                        "Filed again with the same error signature",
                        signature,
                        sid,
                        user,
                    )
                    .await?;
                return Ok(Some(json!({
                    "created": false, "entry": entry,
                    "occurrence": occurrence.map(|found| found["occurrence"].clone()),
                    "matched_on": "error_signature", "matched": hit.clone(),
                })));
            }
        }
        let now = unix_now();
        let inserted = sqlx::query(
            "INSERT INTO entries(feature_id,kind,status,priority,title,body,detail,
                 error_signature,created_by,created_at,updated_at)
             VALUES(?,?,'open','normal',?,?,?,?,?,?,?)",
        )
        .bind(feature_id)
        .bind(kind)
        .bind(title)
        .bind(body)
        .bind(detail)
        .bind(signature)
        .bind(user)
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await?;
        let entry = inserted.last_insert_rowid();
        // The filing session is the first occurrence, so the chat's Issues panel lists it.
        self.occurrence(entry, "Filed", signature, sid, user)
            .await?;
        // Every fuzzy match becomes a link on the new row: `suggested` for rows still
        // being worked, `regards` for closed ones (a fix a new report resembles is the
        // most useful intake hint there is, and it never reopens the fixed row).
        let mut related: Vec<Value> = Vec::new();
        for hit in &matches {
            if Some(hit) == signature_hit {
                // The confirmed separate row keeps a tie to the row it duplicated.
                continue;
            }
            let status = hit["status"].as_str().unwrap_or("");
            let kind = if matches!(status, "resolved" | "wontfix" | "duplicate" | "unverified") {
                "regards"
            } else {
                "suggested"
            };
            let target = hit["entry"].as_i64().unwrap_or_default();
            let score = hit["score"].as_f64().unwrap_or(0.0);
            sqlx::query(
                "INSERT INTO links(entry_id,related_id,kind,score,created_by,created_at)
                 VALUES(?,?,?,?,?,?) ON CONFLICT(entry_id,related_id) DO NOTHING",
            )
            .bind(entry)
            .bind(target)
            .bind(kind)
            .bind(score)
            .bind(user)
            .bind(now)
            .execute(&self.pool)
            .await?;
            related.push(json!({
                "entry": target, "title": hit["title"].clone(), "status": status,
                "kind": kind, "score": score, "matched_on": hit["matched_on"].clone(),
            }));
        }
        if let Some(hit) = signature_hit {
            let target = hit["entry"].as_i64().unwrap_or_default();
            sqlx::query(
                "INSERT INTO links(entry_id,related_id,kind,score,created_by,created_at)
                 VALUES(?,?, 'suggested',1.0,?,?) ON CONFLICT(entry_id,related_id) DO NOTHING",
            )
            .bind(entry)
            .bind(target)
            .bind(user)
            .bind(now)
            .execute(&self.pool)
            .await?;
            related.push(json!({
                "entry": target, "title": hit["title"].clone(),
                "status": hit["status"].clone(), "kind": "suggested",
                "score": 1.0, "matched_on": "error_signature",
            }));
        }
        Ok(Some(json!({
            "created": true, "entry": entry, "feature": feature, "kind": kind,
            "related": related, "similar_features": similar,
        })))
    }

    /// Record another occurrence of `entry`; `None` when no entry has that number.
    pub async fn occurrence(
        &self,
        entry: i64,
        note: &str,
        signature: &str,
        sid: &str,
        user: &str,
    ) -> Result<Option<Value>> {
        self.occurrence_with(entry, note, signature, &json!({}), sid, user)
            .await
    }

    /// [`Self::occurrence`] with `meta`, the content-free pointers detection records
    /// (docs/issue-reporting.md, "Occurrence pointers").
    async fn occurrence_with(
        &self,
        entry: i64,
        note: &str,
        signature: &str,
        meta: &Value,
        sid: &str,
        user: &str,
    ) -> Result<Option<Value>> {
        let exists = sqlx::query_scalar::<_, i64>("SELECT id FROM entries WHERE id=?")
            .bind(entry)
            .fetch_optional(&self.pool)
            .await?;
        if exists.is_none() {
            return Ok(None);
        }
        let now = unix_now();
        let inserted = sqlx::query(
            "INSERT INTO occurrences(entry_id,session_id,note,error_signature,created_by,created_at,meta)
             VALUES(?,?,?,?,?,?,?)",
        )
        .bind(entry)
        .bind(sid)
        .bind(note.trim())
        .bind(signature.trim())
        .bind(user)
        .bind(now)
        .bind(if meta.is_object() { meta.to_string() } else { "{}".to_owned() })
        .execute(&self.pool)
        .await?;
        touch(&self.pool, entry, now).await?;
        Ok(Some(json!({
            "entry": entry,
            "occurrence": inserted.last_insert_rowid(),
        })))
    }

    /// Append `body` as a comment on `entry`; `None` when no entry has that number.
    pub async fn comment(&self, entry: i64, body: &str, user: &str) -> Result<Option<Value>> {
        let exists = sqlx::query_scalar::<_, i64>("SELECT id FROM entries WHERE id=?")
            .bind(entry)
            .fetch_optional(&self.pool)
            .await?;
        if exists.is_none() {
            return Ok(None);
        }
        let now = unix_now();
        let inserted = sqlx::query(
            "INSERT INTO comments(entry_id,body,created_by,created_at) VALUES(?,?,?,?)",
        )
        .bind(entry)
        .bind(body.trim())
        .bind(user)
        .bind(now)
        .execute(&self.pool)
        .await?;
        touch(&self.pool, entry, now).await?;
        Ok(Some(json!({
            "entry": entry,
            "comment": inserted.last_insert_rowid(),
        })))
    }

    /// Stored entries matching `args`, newest update first.
    pub async fn search(&self, args: &ReadArgs) -> Result<Value> {
        let status = args.status.as_deref().unwrap_or("all").trim();
        let limit = i64::try_from(args.limit.unwrap_or(DEFAULT_LIST_LIMIT).min(LIST_LIMIT))
            .unwrap_or(DEFAULT_LIST_LIMIT as i64);
        let mut builder = QueryBuilder::new(
            "SELECT e.id,e.title,e.kind,e.status,e.priority,e.error_signature,
                 e.created_at,e.updated_at,f.name AS feature,
                 (SELECT COUNT(*) FROM occurrences o WHERE o.entry_id=e.id) AS occurrences
             FROM entries e JOIN features f ON f.id=e.feature_id WHERE 1=1",
        );
        if status != "all" {
            builder.push(" AND e.status=").push_bind(status);
        }
        if let Some(feature) = args
            .feature
            .as_deref()
            .map(str::trim)
            .filter(|feature| !feature.is_empty())
        {
            builder.push(" AND f.name=").push_bind(feature);
        }
        if let Some(kind) = args
            .kind
            .as_deref()
            .map(str::trim)
            .filter(|kind| !kind.is_empty())
        {
            builder.push(" AND e.kind=").push_bind(kind);
        }
        if let Some(query) = args
            .query
            .as_deref()
            .map(str::trim)
            .filter(|query| !query.is_empty())
        {
            let pattern = format!("%{query}%");
            builder
                .push(" AND (e.title LIKE ")
                .push_bind(pattern.clone())
                .push(" OR e.body LIKE ")
                .push_bind(pattern.clone())
                .push(" OR e.detail LIKE ")
                .push_bind(pattern)
                .push(")");
        }
        builder
            .push(" ORDER BY e.updated_at DESC, e.id DESC LIMIT ")
            .push_bind(limit);
        let rows = builder.build().fetch_all(&self.pool).await?;
        let entries: Vec<Value> = rows
            .iter()
            .map(|row| {
                json!({
                    "entry": row.get::<i64, _>("id"),
                    "title": row.get::<String, _>("title"),
                    "kind": row.get::<String, _>("kind"),
                    "status": row.get::<String, _>("status"),
                    "priority": row.get::<String, _>("priority"),
                    "feature": row.get::<String, _>("feature"),
                    "error_signature": row.get::<String, _>("error_signature"),
                    "occurrences": row.get::<i64, _>("occurrences"),
                    "updated_at": row.get::<i64, _>("updated_at"),
                })
            })
            .collect();
        Ok(json!({
            "filter": {
                "status": status,
                "feature": args.feature,
                "kind": args.kind,
                "query": args.query,
            },
            "count": entries.len(),
            "entries": entries,
        }))
    }

    /// Entry `entry` with its occurrences and comments, or `None` when it does not exist.
    pub async fn get(&self, entry: i64) -> Result<Option<Value>> {
        let row = sqlx::query(
            "SELECT e.id,e.kind,e.status,e.priority,e.title,e.body,e.detail,
                 e.error_signature,e.merged_into,e.claimed_by,e.claimed_task,e.claimed_at,
                 e.resolution_commit,e.resolution_note,
                 e.verified_at,e.verified_by,e.verified_commit,
                 e.created_by,e.created_at,e.updated_at,e.resolved_at,f.name AS feature
             FROM entries e JOIN features f ON f.id=e.feature_id WHERE e.id=?",
        )
        .bind(entry)
        .fetch_optional(&self.pool)
        .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        let occurrences = sqlx::query(
            "SELECT id,session_id,note,error_signature,created_by,created_at,meta FROM occurrences
             WHERE entry_id=? ORDER BY id",
        )
        .bind(entry)
        .fetch_all(&self.pool)
        .await?
        .iter()
        .map(|row| {
            json!({
                "occurrence": row.get::<i64, _>("id"),
                "session_id": row.get::<String, _>("session_id"),
                "note": row.get::<String, _>("note"),
                "error_signature": row.get::<String, _>("error_signature"),
                "created_by": row.get::<String, _>("created_by"),
                "created_at": row.get::<i64, _>("created_at"),
                "meta": serde_json::from_str::<Value>(&row.get::<String, _>("meta"))
                    .unwrap_or_else(|_| json!({})),
            })
        })
        .collect::<Vec<_>>();
        let comments = sqlx::query(
            "SELECT id,body,created_by,created_at FROM comments WHERE entry_id=? ORDER BY id",
        )
        .bind(entry)
        .fetch_all(&self.pool)
        .await?
        .iter()
        .map(|row| {
            json!({
                "comment": row.get::<i64, _>("id"),
                "body": row.get::<String, _>("body"),
                "created_by": row.get::<String, _>("created_by"),
                "created_at": row.get::<i64, _>("created_at"),
            })
        })
        .collect::<Vec<_>>();
        // Both directions: a row's cluster includes links pointing at it, not just the
        // ones it points out with, and the direction tells which side filed last.
        let links = sqlx::query(
            "SELECT l.kind,l.score,l.created_by,l.created_at,
                 CASE WHEN l.entry_id=? THEN 'to' ELSE 'from' END AS direction,
                 o.id AS other,o.title AS other_title,o.status AS other_status
             FROM links l
             JOIN entries o
               ON o.id = CASE WHEN l.entry_id=? THEN l.related_id ELSE l.entry_id END
             WHERE l.entry_id=? OR l.related_id=? ORDER BY l.created_at",
        )
        .bind(entry)
        .bind(entry)
        .bind(entry)
        .bind(entry)
        .fetch_all(&self.pool)
        .await?
        .iter()
        .map(|row| {
            json!({
                "kind": row.get::<String, _>("kind"),
                "score": row.get::<f64, _>("score"),
                "direction": row.get::<String, _>("direction"),
                "other": row.get::<i64, _>("other"),
                "other_title": row.get::<String, _>("other_title"),
                "other_status": row.get::<String, _>("other_status"),
                "created_by": row.get::<String, _>("created_by"),
                "created_at": row.get::<i64, _>("created_at"),
            })
        })
        .collect::<Vec<_>>();
        let causes = self.causes(entry, &occurrences).await?;
        Ok(Some(json!({
            "entry": {
                "entry": row.get::<i64, _>("id"),
                "feature": row.get::<String, _>("feature"),
                "kind": row.get::<String, _>("kind"),
                "status": row.get::<String, _>("status"),
                "priority": row.get::<String, _>("priority"),
                "title": row.get::<String, _>("title"),
                "body": row.get::<String, _>("body"),
                "detail": row.get::<String, _>("detail"),
                "error_signature": row.get::<String, _>("error_signature"),
                "merged_into": row.get::<Option<i64>, _>("merged_into"),
                "claimed_by": row.get::<String, _>("claimed_by"),
                "claimed_task": row.get::<String, _>("claimed_task"),
                "claimed_at": row.get::<i64, _>("claimed_at"),
                "created_by": row.get::<String, _>("created_by"),
                "created_at": row.get::<i64, _>("created_at"),
                "updated_at": row.get::<i64, _>("updated_at"),
                "resolution_commit": row.get::<String, _>("resolution_commit"),
                "resolution_note": row.get::<String, _>("resolution_note"),
                "resolved_at": row.get::<i64, _>("resolved_at"),
                "verified_at": row.get::<i64, _>("verified_at"),
                "verified_by": row.get::<String, _>("verified_by"),
                "verified_commit": row.get::<String, _>("verified_commit"),
            },
            "causes": causes,
            "occurrences": occurrences,
            "comments": comments,
            "links": links,
        })))
    }

    /// `entry`'s occurrences grouped by [`cause_key`], most frequent first, each with its
    /// count, first and last time, one example note and its `resolve_cause` verdict. A
    /// resolved or expected cause seen again afterwards reports `since_resolution` and
    /// `came_back: true`: the fix did not cover it. The filing occurrence is left out.
    async fn causes(&self, entry: i64, occurrences: &[Value]) -> Result<Vec<Value>> {
        let verdicts: HashMap<String, (String, String, String, i64)> = sqlx::query(
            "SELECT cause,status,commit_ref,note,created_at FROM cause_resolutions
             WHERE entry_id=?",
        )
        .bind(entry)
        .fetch_all(&self.pool)
        .await?
        .iter()
        .map(|row| {
            (
                row.get::<String, _>("cause"),
                (
                    row.get::<String, _>("status"),
                    row.get::<String, _>("commit_ref"),
                    row.get::<String, _>("note"),
                    row.get::<i64, _>("created_at"),
                ),
            )
        })
        .collect();
        // (count, first, last, example, seen after the verdict)
        let mut groups: Vec<(String, i64, i64, i64, String, i64)> = Vec::new();
        for item in occurrences {
            let note = item["note"].as_str().unwrap_or("");
            if note == "Filed" {
                continue;
            }
            let at = item["created_at"].as_i64().unwrap_or(0);
            let key = cause_key(note);
            let after = verdicts.get(&key).map_or(0, |v| i64::from(at > v.3));
            match groups.iter_mut().find(|group| group.0 == key) {
                Some(group) => {
                    group.1 += 1;
                    group.2 = group.2.min(at);
                    group.3 = group.3.max(at);
                    group.5 += after;
                }
                None => groups.push((key, 1, at, at, clip(note, 300), after)),
            }
        }
        groups.sort_by(|a, b| b.1.cmp(&a.1).then(b.3.cmp(&a.3)));
        Ok(groups
            .into_iter()
            .map(|(key, count, first, last, example, after)| {
                let verdict = verdicts.get(&key);
                json!({
                    "cause": key,
                    "count": count,
                    "first_at": first,
                    "last_at": last,
                    "example": example,
                    "status": verdict.map_or("open", |v| v.0.as_str()),
                    "commit": verdict.map_or("", |v| v.1.as_str()),
                    "note": verdict.map_or("", |v| v.2.as_str()),
                    "resolved_at": verdict.map_or(0, |v| v.3),
                    "since_resolution": after,
                    "came_back": after > 0,
                })
            })
            .collect())
    }

    /// Record `status` (`resolved` or `expected`) on cause `cause` of `entry`, replacing an
    /// earlier verdict. Refused when no occurrence of the entry has that cause, so a typo
    /// cannot mark a cause nobody saw.
    pub async fn resolve_cause(
        &self,
        entry: i64,
        cause: &str,
        status: &str,
        commit: &str,
        note: &str,
        user: &str,
    ) -> Result<Value> {
        let notes: Vec<String> =
            sqlx::query_scalar("SELECT note FROM occurrences WHERE entry_id=?")
                .bind(entry)
                .fetch_all(&self.pool)
                .await?;
        let cause = cause.trim();
        if !notes.iter().any(|note| cause_key(note) == cause) {
            return Ok(json!({
                "action": "resolve_cause", "entry": entry, "cause": cause, "recorded": false,
                "reason": "no occurrence of this entry has that cause; copy it from get's causes",
            }));
        }
        let now = unix_now();
        sqlx::query(
            "INSERT INTO cause_resolutions(entry_id,cause,status,commit_ref,note,created_by,created_at)
             VALUES(?,?,?,?,?,?,?)
             ON CONFLICT(entry_id,cause) DO UPDATE SET status=excluded.status,
               commit_ref=excluded.commit_ref,note=excluded.note,
               created_by=excluded.created_by,created_at=excluded.created_at",
        )
        .bind(entry)
        .bind(cause)
        .bind(status)
        .bind(commit.trim())
        .bind(note.trim())
        .bind(user)
        .bind(now)
        .execute(&self.pool)
        .await?;
        touch(&self.pool, entry, now).await?;
        Ok(json!({
            "action": "resolve_cause", "entry": entry, "cause": cause,
            "status": status, "recorded": true,
        }))
    }

    /// The calibration table for [`MATCH_SCORE`]: for each feature, its links grouped by
    /// kind with counts and average similarity, so an administrator can see whether the
    /// suggestion threshold separates confirmed from dismissed matches well.
    pub async fn calibration(&self) -> Result<Value> {
        let rows = sqlx::query(
            "SELECT f.name AS feature,l.kind,COUNT(*) AS count,AVG(l.score) AS average
             FROM links l JOIN entries e ON e.id=l.entry_id
             JOIN features f ON f.id=e.feature_id
             GROUP BY f.name,l.kind ORDER BY f.name,l.kind",
        )
        .fetch_all(&self.pool)
        .await?;
        let features: Vec<Value> = rows
            .iter()
            .map(|row| {
                json!({
                    "feature": row.get::<String, _>("feature"),
                    "kind": row.get::<String, _>("kind"),
                    "count": row.get::<i64, _>("count"),
                    "average_score": row.get::<f64, _>("average"),
                })
            })
            .collect();
        Ok(json!({"match_score": MATCH_SCORE, "features": features}))
    }

    /// Claim the open entries in `entries` for `user`.
    pub async fn claim(&self, entries: &[i64], task: &str, user: &str) -> Result<Value> {
        let now = unix_now();
        let mut claimed = Vec::new();
        let mut skipped = Vec::new();
        for entry in entries {
            let changed = sqlx::query(
                "UPDATE entries SET status='in_progress',claimed_by=?,claimed_task=?,
                 claimed_at=?,updated_at=? WHERE id=? AND status='open'",
            )
            .bind(user)
            .bind(task.trim())
            .bind(now)
            .bind(now)
            .bind(entry)
            .execute(&self.pool)
            .await?;
            if changed.rows_affected() > 0 {
                claimed.push(*entry);
            } else {
                skipped.push(*entry);
            }
        }
        Ok(json!({"action": "claim", "claimed": claimed, "skipped": skipped}))
    }

    /// Move the open, in-progress or unverified entries in `entries` to `status`
    /// (`resolved`, `wontfix` or `unverified`) with `commit` and `note`. An unverified fix
    /// stays unresolved (`resolved_at` 0) until it is later resolved.
    pub async fn resolve(
        &self,
        entries: &[i64],
        status: &str,
        commit: &str,
        note: &str,
    ) -> Result<Value> {
        let now = unix_now();
        let resolved_at = if status == "unverified" { 0 } else { now };
        let mut resolved = Vec::new();
        let mut skipped = Vec::new();
        let mut skip_reasons = Vec::new();
        for entry in entries {
            let changed = sqlx::query(
                "UPDATE entries SET status=?,resolution_commit=?,resolution_note=?,
                 resolved_at=?,updated_at=? WHERE id=? AND status IN ('open','in_progress','unverified')",
            )
            .bind(status)
            .bind(commit.trim())
            .bind(note.trim())
            .bind(resolved_at)
            .bind(now)
            .bind(entry)
            .execute(&self.pool)
            .await?;
            if changed.rows_affected() > 0 {
                resolved.push(*entry);
            } else {
                skipped.push(*entry);
                skip_reasons.push(json!({"entry": entry, "reason": self.resolve_skip_reason(*entry).await?}));
            }
        }
        Ok(json!({
            "action": "resolve",
            "status": status,
            "resolved": resolved,
            "skipped": skipped,
            "skip_reasons": skip_reasons,
        }))
    }

    /// Say why resolve left an entry unchanged: it does not exist or is already closed.
    async fn resolve_skip_reason(&self, entry: i64) -> Result<String> {
        let status: Option<String> = sqlx::query_scalar("SELECT status FROM entries WHERE id=?")
            .bind(entry)
            .fetch_optional(&self.pool)
            .await?;
        Ok(match status {
            None => format!("No entry is numbered {entry}"),
            Some(status) => format!(
                "already {status}; resolve takes open, in_progress or unverified entries, so its note was not stored"
            ),
        })
    }

    /// Mark duplicate `entry` as merged into canonical `into`.
    pub async fn merge(&self, entry: i64, into: i64, user: &str) -> Result<Value> {
        let source = sqlx::query_scalar::<_, i64>("SELECT feature_id FROM entries WHERE id=?")
            .bind(entry)
            .fetch_optional(&self.pool)
            .await?;
        let Some(source) = source else {
            return Ok(json!({"action": "merge", "merged": false,
                "reason": format!("No entry is numbered {entry}")}));
        };
        let target = sqlx::query_scalar::<_, i64>("SELECT feature_id FROM entries WHERE id=?")
            .bind(into)
            .fetch_optional(&self.pool)
            .await?;
        let Some(target) = target else {
            return Ok(json!({"action": "merge", "merged": false,
                "reason": format!("No entry is numbered {into}")}));
        };
        if source != target {
            return Ok(json!({"action": "merge", "merged": false,
                "reason": "Entries must share a feature before one is merged into the other"}));
        }
        let now = unix_now();
        sqlx::query("UPDATE entries SET status='duplicate',merged_into=?,updated_at=? WHERE id=?")
            .bind(into)
            .bind(now)
            .bind(entry)
            .execute(&self.pool)
            .await?;
        sqlx::query("INSERT INTO comments(entry_id,body,created_by,created_at) VALUES(?,?,?,?)")
            .bind(entry)
            .bind(format!("Merged into #{into}"))
            .bind(user)
            .bind(now)
            .execute(&self.pool)
            .await?;
        Ok(json!({
            "action": "merge",
            "merged": true,
            "entry": entry,
            "into": into,
        }))
    }

    /// Replace an open entry's title, body, detail or error signature, or refile any entry
    /// (closed ones too) under another feature or kind, keeping each replaced text as a
    /// comment so a correction never erases what it changed.
    ///
    /// `revised: false` with a reason when the entry is missing, a closed entry is given
    /// text fields, or every given field already holds that value.
    pub async fn revise(&self, entry: i64, args: &ManageArgs, user: &str) -> Result<Value> {
        let row = sqlx::query(
            "SELECT e.title,e.body,e.detail,e.error_signature,e.status,e.kind,e.feature_id,
                     f.name AS feature
                 FROM entries e JOIN features f ON f.id=e.feature_id WHERE e.id=?",
        )
        .bind(entry)
        .fetch_optional(&self.pool)
        .await?;
        let Some(row) = row else {
            return Ok(json!({"action":"revise","revised":false,
                "reason":format!("No entry is numbered {entry}")}));
        };
        let status: String = row.get("status");
        let rewords = args.title.is_some()
            || args.body.is_some()
            || args.detail.is_some()
            || args.error_signature.is_some();
        if status != "open" && status != "in_progress" && rewords {
            return Ok(json!({"action":"revise","revised":false,
                "reason":format!("entry {entry} is {status}: a closed entry can only be refiled with feature or kind; its title, body, detail and error_signature stay as closed")}));
        }
        let previous = [
            ("title", row.get::<String, _>("title")),
            ("body", row.get::<String, _>("body")),
            ("detail", row.get::<String, _>("detail")),
            ("error_signature", row.get::<String, _>("error_signature")),
            ("kind", row.get::<String, _>("kind")),
            ("feature", row.get::<String, _>("feature")),
        ];
        let next = [
            ("title", args.title.as_deref()),
            ("body", args.body.as_deref()),
            ("detail", args.detail.as_deref()),
            ("error_signature", args.error_signature.as_deref()),
            ("kind", args.kind.as_deref()),
            ("feature", args.feature.as_deref()),
        ];
        // Only fields whose value actually changes are stored, and each previous text is
        // capped by excerpt() so a trail with several large fields still fits one comment.
        let changed: Vec<(&str, &str, &str)> = previous
            .iter()
            .zip(next.iter())
            .filter_map(|((field, was), (_, becomes))| {
                (*becomes)
                    .map(str::trim)
                    .filter(|value| !value.is_empty() && *value != *was)
                    .map(|value| (*field, was.as_str(), value))
            })
            .collect();
        if changed.is_empty() {
            return Ok(json!({"action":"revise","revised":false,
                "reason":"every given field already holds that value"}));
        }
        let names: Vec<&str> = changed.iter().map(|(field, _, _)| *field).collect();
        let mut trail = format!("Revised {}.", names.join(", "));
        for (field, was, _) in &changed {
            trail.push_str(&format!(
                "\nPrevious {field}: {}",
                excerpt(was, REVISE_EXCERPT_LIMIT)
            ));
        }
        let find = |field: &str| {
            changed
                .iter()
                .find(|(name, _, _)| *name == field)
                .map(|(_, _, value)| *value)
        };
        // A new feature name is created like a submission's, so moving an entry needs no
        // separate feature step.
        let feature_id = match find("feature") {
            Some(name) => self.ensure_feature(name).await?,
            None => row.get::<i64, _>("feature_id"),
        };
        let now = unix_now();
        sqlx::query(
            "UPDATE entries SET title=?,body=?,detail=?,error_signature=?,kind=?,feature_id=?,
             updated_at=? WHERE id=?",
        )
        .bind(find("title").unwrap_or(previous[0].1.as_str()))
        .bind(find("body").unwrap_or(previous[1].1.as_str()))
        .bind(find("detail").unwrap_or(previous[2].1.as_str()))
        .bind(find("error_signature").unwrap_or(previous[3].1.as_str()))
        .bind(find("kind").unwrap_or(previous[4].1.as_str()))
        .bind(feature_id)
        .bind(now)
        .bind(entry)
        .execute(&self.pool)
        .await?;
        let inserted = sqlx::query(
            "INSERT INTO comments(entry_id,body,created_by,created_at) VALUES(?,?,?,?)",
        )
        .bind(entry)
        .bind(trail)
        .bind(user)
        .bind(now)
        .execute(&self.pool)
        .await?;
        Ok(json!({"action":"revise","entry":entry,"revised":true,
            "changed":names,"comment":inserted.last_insert_rowid()}))
    }

    /// Link `entry` to `into` with `kind`, replacing the pair's existing link when there is
    /// one so a verdict never forks into two rows. Cross-feature links are allowed: a
    /// symptom may genuinely belong to another area. The score a suggestion carried is
    /// kept, so the calibration still sees what the machine offered.
    pub async fn relate(&self, entry: i64, into: i64, kind: &str, user: &str) -> Result<Value> {
        let known = sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM entries WHERE id IN (?,?)")
            .bind(entry)
            .bind(into)
            .fetch_one(&self.pool)
            .await?;
        if known < 2 {
            return Ok(json!({"action":"relate","related":false,
                "reason":format!("No entry is numbered {entry} or {into}")}));
        }
        let now = unix_now();
        let replaced = sqlx::query(
            "UPDATE links SET kind=?, created_by=?, created_at=?
             WHERE (entry_id=? AND related_id=?) OR (entry_id=? AND related_id=?)",
        )
        .bind(kind)
        .bind(user)
        .bind(now)
        .bind(entry)
        .bind(into)
        .bind(into)
        .bind(entry)
        .execute(&self.pool)
        .await?;
        if replaced.rows_affected() == 0 {
            sqlx::query(
                "INSERT INTO links(entry_id,related_id,kind,score,created_by,created_at)
                 VALUES(?,?,?,0,?,?)",
            )
            .bind(entry)
            .bind(into)
            .bind(kind)
            .bind(user)
            .bind(now)
            .execute(&self.pool)
            .await?;
        }
        Ok(json!({"action":"relate","entry":entry,"into":into,"kind":kind,"related":true}))
    }

    /// Record the dismissal of the pair's link as `dismissed` instead of deleting it, so
    /// the calibration sees both verdicts. `unlinked: false` when the pair had no link.
    pub async fn unlink(&self, entry: i64, into: i64, user: &str) -> Result<Value> {
        let now = unix_now();
        let updated = sqlx::query(
            "UPDATE links SET kind='dismissed', created_by=?, created_at=?
             WHERE (entry_id=? AND related_id=?) OR (entry_id=? AND related_id=?)",
        )
        .bind(user)
        .bind(now)
        .bind(entry)
        .bind(into)
        .bind(into)
        .bind(entry)
        .execute(&self.pool)
        .await?;
        Ok(json!({"action":"unlink","entry":entry,"into":into,
            "unlinked":updated.rows_affected()>0}))
    }

    /// Stamp each entry in `entries` with the latest verification: who checked the premise,
    /// when, and against which commit. Evidence about a premise, so the status never moves;
    /// a `note`, when given, becomes a comment on every verified entry.
    pub async fn verify(
        &self,
        entries: &[i64],
        commit: &str,
        note: &str,
        user: &str,
    ) -> Result<Value> {
        let now = unix_now();
        let mut verified: Vec<i64> = Vec::new();
        let mut skipped: Vec<i64> = Vec::new();
        for entry in entries {
            let result = sqlx::query(
                "UPDATE entries SET verified_at=?, verified_by=?, verified_commit=?, updated_at=?
                 WHERE id=? AND status IN ('open','in_progress','deferred')",
            )
            .bind(now)
            .bind(user)
            .bind(commit)
            .bind(now)
            .bind(entry)
            .execute(&self.pool)
            .await?;
            if result.rows_affected() > 0 {
                verified.push(*entry);
                if !note.trim().is_empty() {
                    self.comment(*entry, note, user).await?;
                }
            } else {
                skipped.push(*entry);
            }
        }
        Ok(json!({"action":"verify","commit":commit,"verified":verified,"skipped":skipped}))
    }

    /// Move each entry in `entries` to a workflow `status` an administrator parks,
    /// unparks or marks as an unverified fix; resolve and merge own the closed states and
    /// their fields. Moving to `unverified` requires `commit` and stores it with `note`
    /// while leaving `resolved_at` unset until a later resolve confirms the fix.
    pub async fn set_status(&self, entries: &[i64], status: &str) -> Result<Value> {
        self.set_status_with(entries, status, "", "").await
    }

    /// `set_status` carrying the commit and note needed by the `unverified` state.
    pub async fn set_status_with(
        &self,
        entries: &[i64],
        status: &str,
        commit: &str,
        note: &str,
    ) -> Result<Value> {
        let now = unix_now();
        let mut moved: Vec<i64> = Vec::new();
        let mut skipped: Vec<i64> = Vec::new();
        for entry in entries {
            let result = if status == "unverified" {
                sqlx::query(
                    "UPDATE entries SET status='unverified',resolution_commit=?,resolution_note=?,
                     resolved_at=0,updated_at=? WHERE id=? AND status IN ('open','in_progress')",
                )
                .bind(commit.trim())
                .bind(note.trim())
                .bind(now)
                .bind(entry)
                .execute(&self.pool)
                .await?
            } else {
                sqlx::query("UPDATE entries SET status=?, updated_at=? WHERE id=?")
                    .bind(status)
                    .bind(now)
                    .bind(entry)
                    .execute(&self.pool)
                    .await?
            };
            if result.rows_affected() > 0 {
                moved.push(*entry);
            } else {
                skipped.push(*entry);
            }
        }
        Ok(json!({"action":"set_status","status":status,"moved":moved,"skipped":skipped}))
    }

    /// Rename feature `feature` to `name`.
    pub async fn feature_rename(&self, feature: &str, name: &str) -> Result<Value> {
        let Some(id) = self.feature_id(feature).await? else {
            return Ok(json!({"renamed": false,
                "reason": format!("No feature is named {}", feature.trim())}));
        };
        if self.feature_id(name).await?.is_some() {
            return Ok(json!({"renamed": false,
                "reason": format!("A feature is already named {}", name.trim())}));
        }
        let now = unix_now();
        sqlx::query("UPDATE features SET name=?,updated_at=? WHERE id=?")
            .bind(name.trim())
            .bind(now)
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(json!({
            "renamed": true,
            "feature": feature.trim(),
            "name": name.trim(),
        }))
    }

    /// Fold feature `feature` into feature `name`, moving every entry.
    pub async fn feature_merge(&self, feature: &str, name: &str) -> Result<Value> {
        let Some(source) = self.feature_id(feature).await? else {
            return Ok(json!({"feature_merged": false,
                "reason": format!("No feature is named {}", feature.trim())}));
        };
        let Some(target) = self.feature_id(name).await? else {
            return Ok(json!({"feature_merged": false,
                "reason": format!("No feature is named {}", name.trim())}));
        };
        if source == target {
            return Ok(json!({"feature_merged": false,
                "reason": "feature and name must be different feature names"}));
        }
        let now = unix_now();
        let moved = sqlx::query("UPDATE entries SET feature_id=?,updated_at=? WHERE feature_id=?")
            .bind(target)
            .bind(now)
            .bind(source)
            .execute(&self.pool)
            .await?
            .rows_affected();
        sqlx::query("DELETE FROM features WHERE id=?")
            .bind(source)
            .execute(&self.pool)
            .await?;
        Ok(json!({
            "feature_merged": true,
            "from": feature.trim(),
            "into": name.trim(),
            "entries": moved,
        }))
    }

    /// Set the priority of every stored entry in `entries`.
    pub async fn set_priority(&self, entries: &[i64], priority: &str) -> Result<Value> {
        let now = unix_now();
        let mut updated = Vec::new();
        let mut skipped = Vec::new();
        for entry in entries {
            let changed = sqlx::query("UPDATE entries SET priority=?,updated_at=? WHERE id=?")
                .bind(priority)
                .bind(now)
                .bind(entry)
                .execute(&self.pool)
                .await?;
            if changed.rows_affected() > 0 {
                updated.push(*entry);
            } else {
                skipped.push(*entry);
            }
        }
        Ok(json!({
            "action": "set_priority",
            "priority": priority,
            "updated": updated,
            "skipped": skipped,
        }))
    }

    /// Run `issue_manage` action `args` (already checked with [`check_manage`]) as `user`:
    /// the one place the tool and the tracker page change entries.
    pub async fn manage(&self, args: &ManageArgs, user: &str) -> Result<Value> {
        let entries = args.entries.as_deref().unwrap_or(&[]);
        match args.action.trim() {
            "claim" => {
                self.claim(entries, args.broker_id.as_deref().unwrap_or(""), user)
                    .await
            }
            "resolve" => {
                let status = args.status.as_deref().map(str::trim).unwrap_or("resolved");
                let commit = args.commit.as_deref().unwrap_or("");
                let note = args.note.as_deref().unwrap_or("");
                self.resolve(entries, status, commit, note).await
            }
            "merge" => {
                self.merge(
                    args.entry.unwrap_or_default(),
                    args.into.unwrap_or_default(),
                    user,
                )
                .await
            }
            "revise" => {
                self.revise(args.entry.unwrap_or_default(), args, user)
                    .await
            }
            "relate" => {
                self.relate(
                    args.entry.unwrap_or_default(),
                    args.into.unwrap_or_default(),
                    args.kind.as_deref().unwrap_or("suggested"),
                    user,
                )
                .await
            }
            "unlink" => {
                self.unlink(
                    args.entry.unwrap_or_default(),
                    args.into.unwrap_or_default(),
                    user,
                )
                .await
            }
            "verify" => {
                self.verify(
                    entries,
                    args.commit.as_deref().unwrap_or(""),
                    args.note.as_deref().unwrap_or(""),
                    user,
                )
                .await
            }
            "set_status" => {
                self.set_status_with(
                    entries,
                    args.status.as_deref().unwrap_or("open").trim(),
                    args.commit.as_deref().unwrap_or(""),
                    args.note.as_deref().unwrap_or(""),
                )
                .await
            }
            "feature_rename" => {
                self.feature_rename(
                    args.feature.as_deref().unwrap_or(""),
                    args.name.as_deref().unwrap_or(""),
                )
                .await
            }
            "feature_merge" => {
                self.feature_merge(
                    args.feature.as_deref().unwrap_or(""),
                    args.name.as_deref().unwrap_or(""),
                )
                .await
            }
            "set_priority" => {
                self.set_priority(entries, args.priority.as_deref().unwrap_or("normal").trim())
                    .await
            }
            "resolve_cause" => {
                self.resolve_cause(
                    args.entry.unwrap_or_default(),
                    args.cause.as_deref().unwrap_or(""),
                    args.status.as_deref().unwrap_or("resolved").trim(),
                    args.commit.as_deref().unwrap_or(""),
                    args.note.as_deref().unwrap_or(""),
                    user,
                )
                .await
            }
            other => Err(anyhow::anyhow!("Unknown issue_manage action {other}")),
        }
    }

    /// Every entry with its feature, occurrence and comment counts, latest activity first
    /// (at most [`TABLE_LIMIT`]), for the tracker page; the page sorts and filters them.
    pub async fn table(&self) -> Result<Value> {
        let rows = sqlx::query(
            "SELECT e.id,e.kind,e.status,e.priority,e.title,e.error_signature,e.merged_into,
                 e.claimed_by,e.claimed_task,e.resolution_commit,e.created_by,e.created_at,
                 e.updated_at,e.resolved_at,f.name AS feature,
                 (SELECT COUNT(*) FROM occurrences o WHERE o.entry_id=e.id) AS occurrences,
                 (SELECT COUNT(*) FROM comments c WHERE c.entry_id=e.id) AS comments
             FROM entries e JOIN features f ON f.id=e.feature_id
             ORDER BY e.updated_at DESC, e.id DESC LIMIT ?",
        )
        .bind(TABLE_LIMIT)
        .fetch_all(&self.pool)
        .await?;
        let entries: Vec<Value> = rows
            .iter()
            .map(|row| {
                json!({
                    "entry": row.get::<i64, _>("id"),
                    "feature": row.get::<String, _>("feature"),
                    "kind": row.get::<String, _>("kind"),
                    "status": row.get::<String, _>("status"),
                    "priority": row.get::<String, _>("priority"),
                    "title": row.get::<String, _>("title"),
                    "error_signature": row.get::<String, _>("error_signature"),
                    "merged_into": row.get::<Option<i64>, _>("merged_into"),
                    "claimed_by": row.get::<String, _>("claimed_by"),
                    "claimed_task": row.get::<String, _>("claimed_task"),
                    "resolution_commit": row.get::<String, _>("resolution_commit"),
                    "created_by": row.get::<String, _>("created_by"),
                    "created_at": row.get::<i64, _>("created_at"),
                    "updated_at": row.get::<i64, _>("updated_at"),
                    "resolved_at": row.get::<i64, _>("resolved_at"),
                    "occurrences": row.get::<i64, _>("occurrences"),
                    "comments": row.get::<i64, _>("comments"),
                })
            })
            .collect();
        Ok(json!({"entries": entries, "limit": TABLE_LIMIT}))
    }

    /// File friction the app detected in session `sid` (an administrator's run): the open
    /// or in-progress entry with the same signature `key` gets another occurrence; otherwise
    /// a new friction entry under [`DETECTED_FEATURE`] opens with this first occurrence.
    /// Find-or-create and the occurrence run in one `BEGIN IMMEDIATE` transaction, so
    /// concurrent filings of one signature share a single entry.
    pub async fn file_detected(
        &self,
        key: &str,
        evidence: &str,
        meta: &Value,
        sid: &str,
        user: &str,
    ) -> Result<Value> {
        let key = clip(key.trim(), SIGNATURE_LIMIT);
        let evidence = clip(evidence.trim(), NOTE_LIMIT);
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let existing = sqlx::query_scalar::<_, i64>(
            "SELECT id FROM entries WHERE error_signature=? AND status IN ('open','in_progress')
             ORDER BY id LIMIT 1",
        )
        .bind(&key)
        .fetch_optional(&mut *tx)
        .await?;
        let now = unix_now();
        let (entry, created) = match existing {
            Some(entry) => (entry, false),
            None => {
                sqlx::query(
                    "INSERT OR IGNORE INTO features(name,created_at,updated_at) VALUES(?,?,?)",
                )
                .bind(DETECTED_FEATURE)
                .bind(now)
                .bind(now)
                .execute(&mut *tx)
                .await?;
                let feature_id =
                    sqlx::query_scalar::<_, i64>("SELECT id FROM features WHERE name=?")
                        .bind(DETECTED_FEATURE)
                        .fetch_one(&mut *tx)
                        .await?;
                let inserted = sqlx::query(
                    "INSERT INTO entries(feature_id,kind,status,priority,title,body,detail,
                         error_signature,created_by,created_at,updated_at)
                     VALUES(?,'friction','open','normal',?,?,?,?,?,?,?)",
                )
                .bind(feature_id)
                .bind(clip(&key, TITLE_LIMIT))
                .bind(format!("Detected by the app in a tool result: {key}"))
                .bind(&evidence)
                .bind(&key)
                .bind(user)
                .bind(now)
                .bind(now)
                .execute(&mut *tx)
                .await?;
                (inserted.last_insert_rowid(), true)
            }
        };
        sqlx::query(
            "INSERT INTO occurrences(entry_id,session_id,note,error_signature,created_by,created_at,meta)
             VALUES(?,?,?,?,?,?,?)",
        )
        .bind(entry)
        .bind(sid)
        .bind(&evidence)
        .bind(&key)
        .bind(user)
        .bind(now)
        .bind(if meta.is_object() { meta.to_string() } else { "{}".to_owned() })
        .execute(&mut *tx)
        .await?;
        sqlx::query("UPDATE entries SET updated_at=? WHERE id=?")
            .bind(now)
            .bind(entry)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(json!({"entry": entry, "created": created}))
    }

    /// Entries with an occurrence in session `sid`, latest activity first, for the chat's
    /// Issues panel.
    pub async fn session_entries(&self, sid: &str) -> Result<Value> {
        let rows = sqlx::query(
            "SELECT e.id,e.title,e.kind,e.status,e.priority,f.name AS feature,
                 (SELECT COUNT(*) FROM occurrences o WHERE o.entry_id=e.id AND o.session_id=?)
                     AS here,
                 (SELECT COUNT(*) FROM occurrences o WHERE o.entry_id=e.id) AS occurrences
             FROM entries e JOIN features f ON f.id=e.feature_id
             WHERE e.id IN (SELECT entry_id FROM occurrences WHERE session_id=?)
             ORDER BY e.updated_at DESC, e.id DESC LIMIT 100",
        )
        .bind(sid)
        .bind(sid)
        .fetch_all(&self.pool)
        .await?;
        let entries: Vec<Value> = rows
            .iter()
            .map(|row| {
                json!({
                    "entry": row.get::<i64, _>("id"),
                    "title": row.get::<String, _>("title"),
                    "kind": row.get::<String, _>("kind"),
                    "status": row.get::<String, _>("status"),
                    "priority": row.get::<String, _>("priority"),
                    "feature": row.get::<String, _>("feature"),
                    "here": row.get::<i64, _>("here"),
                    "occurrences": row.get::<i64, _>("occurrences"),
                })
            })
            .collect();
        Ok(json!({"entries": entries}))
    }
}

/// `text` cut to at most `max` bytes on a character boundary.
fn clip(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_owned();
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

/// The body and detail columns for `args.kind`.
fn kind_text(args: &WriteArgs) -> (&str, &str) {
    match args.kind.as_deref().unwrap_or("") {
        "improvement" => (
            args.proposed_change.as_deref().unwrap_or(""),
            args.benefit.as_deref().unwrap_or(""),
        ),
        "friction" => (
            args.awkward.as_deref().unwrap_or(""),
            args.cost.as_deref().unwrap_or(""),
        ),
        _ => (
            args.symptom.as_deref().unwrap_or(""),
            args.evidence.as_deref().unwrap_or(""),
        ),
    }
}

/// Note that entry `entry` changed at `now`.
async fn touch(pool: &SqlitePool, entry: i64, now: i64) -> Result<()> {
    sqlx::query("UPDATE entries SET updated_at=? WHERE id=?")
        .bind(now)
        .bind(entry)
        .execute(pool)
        .await?;
    Ok(())
}

/// Seconds since the Unix epoch, the form every timestamp column uses.
fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| i64::try_from(elapsed.as_secs()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

/// `text` whole when it is short enough to store, else its first `limit` characters with the
/// full length named, so a revision trail always fits the comment that keeps it.
fn excerpt(text: &str, limit: usize) -> String {
    let count = text.chars().count();
    if count <= limit {
        return text.to_owned();
    }
    let cut: String = text.chars().take(limit).collect();
    format!("{cut} … ({count} characters, truncated)")
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    async fn tracker() -> (tempfile::TempDir, Issues) {
        let root = tempfile::tempdir().unwrap();
        let issues = Issues::open(root.path()).await.unwrap();
        (root, issues)
    }

    fn submission(kind: &str, title: &str, feature: &str) -> WriteArgs {
        WriteArgs {
            action: "submit".to_owned(),
            kind: Some(kind.to_owned()),
            feature: Some(feature.to_owned()),
            title: Some(title.to_owned()),
            symptom: Some("The chat opens halfway down the transcript".to_owned()),
            evidence: Some("Opening a saved chat and reloading shows the same offset".to_owned()),
            proposed_change: Some("Remember the last read position".to_owned()),
            benefit: Some("A reader returns to where they left".to_owned()),
            awkward: Some("Every reload needs a manual scroll".to_owned()),
            cost: Some("Two extra calls per reload".to_owned()),
            ..WriteArgs::default()
        }
    }

    fn only_entry(value: &Value) -> i64 {
        value["entry"].as_i64().unwrap()
    }

    #[tokio::test]
    async fn the_schema_has_the_features_entries_occurrences_and_comments_tables() {
        let (_root, issues) = tracker().await;
        let names: Vec<String> =
            sqlx::query_scalar("SELECT name FROM sqlite_master WHERE type='table'")
                .fetch_all(&issues.pool)
                .await
                .unwrap();
        for table in ["features", "entries", "occurrences", "comments", "links"] {
            assert!(
                names.iter().any(|name| name == table),
                "{table} in {names:?}"
            );
        }
    }

    #[tokio::test]
    async fn a_similar_bug_files_its_own_row_with_a_suggested_link() {
        let (_root, issues) = tracker().await;
        let first = issues
            .submit(
                &submission("bug", "Chat scroll jumps at load", "Chat scrolling"),
                "s1",
                "admin",
            )
            .await
            .unwrap()
            .unwrap();
        let first_id = only_entry(&first);
        assert_eq!(first["created"], true);
        let again = issues
            .submit(
                &submission("bug", "Chat scroll jumps at load again", "Chat scrolling"),
                "s2",
                "admin",
            )
            .await
            .unwrap()
            .unwrap();
        // A word-overlap match no longer blocks the filing: the similar row is its own
        // entry, related to the first by a suggested link that carries the score.
        assert_eq!(again["created"], true);
        assert_ne!(again["entry"], first_id);
        assert_eq!(again["related"][0]["entry"], first_id);
        assert_eq!(again["related"][0]["kind"], "suggested");
        assert_eq!(again["related"][0]["matched_on"], "text");
        assert!(
            again["related"][0]["score"].as_f64().unwrap() >= MATCH_SCORE,
            "the link keeps the similarity that suggested it"
        );
        let stored = issues
            .get(again["entry"].as_i64().unwrap())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(stored["links"][0]["kind"], "suggested");
        assert_eq!(stored["links"][0]["direction"], "to");
        assert_eq!(stored["links"][0]["other"], first_id);
        // The first row sees the same link from the other direction.
        let first_view = issues.get(first_id).await.unwrap().unwrap();
        assert_eq!(first_view["links"][0]["direction"], "from");
        assert_eq!(first_view["links"][0]["other"], again["entry"]);
    }

    #[tokio::test]
    async fn a_fuzzy_match_on_a_resolved_row_becomes_a_regards_link_without_reopening() {
        let (_root, issues) = tracker().await;
        let first = issues
            .submit(
                &submission("bug", "Chat scroll jumps at load", "Chat scrolling"),
                "s1",
                "admin",
            )
            .await
            .unwrap()
            .unwrap();
        let first_id = only_entry(&first);
        let resolved = issues
            .manage(
                &ManageArgs {
                    action: "resolve".to_owned(),
                    entries: Some(vec![first_id]),
                    status: Some("resolved".to_owned()),
                    commit: Some("abc123".to_owned()),
                    note: Some("Fixed".to_owned()),
                    ..ManageArgs::default()
                },
                "admin",
            )
            .await
            .unwrap();
        assert_eq!(resolved["resolved"], json!([first_id]));
        let later = issues
            .submit(
                &submission("bug", "Chat scroll jumps at load again", "Chat scrolling"),
                "s2",
                "admin",
            )
            .await
            .unwrap()
            .unwrap();
        // A report that resembles a fixed row links regards to it; the fixed row stays
        // resolved and the new report is its own open row.
        assert_eq!(later["created"], true);
        assert_eq!(later["related"][0]["entry"], first_id);
        assert_eq!(later["related"][0]["kind"], "regards");
        let fixed = issues.get(first_id).await.unwrap().unwrap();
        assert_eq!(fixed["entry"]["status"], "resolved");
        assert_eq!(fixed["entry"]["resolution_commit"], "abc123");
    }

    #[tokio::test]
    async fn a_shared_error_signature_is_a_duplicate_whatever_the_words() {
        let (_root, issues) = tracker().await;
        let mut first = submission("bug", "Settings crash on save", "Settings");
        first.error_signature = Some("panic: index out of bounds".to_owned());
        let filed = issues.submit(&first, "s1", "admin").await.unwrap().unwrap();
        let mut second = submission("bug", "Save button throws", "Settings");
        second.error_signature = Some("panic: index out of bounds".to_owned());
        let matched = issues
            .submit(&second, "s2", "admin")
            .await
            .unwrap()
            .unwrap();
        // The deterministic rule: an exact signature match on a live row appends its
        // occurrence instead of filing a second row, whatever the title says.
        assert_eq!(matched["created"], false);
        assert_eq!(matched["entry"], only_entry(&filed));
        assert_eq!(matched["matched_on"], "error_signature");
        let stored = issues.get(only_entry(&filed)).await.unwrap().unwrap();
        assert_eq!(stored["occurrences"].as_array().unwrap().len(), 2);
        // A filer who disagrees passes confirm_new: the separate row keeps a suggested
        // link to the row it duplicated, at the certainty the signature carries.
        second.confirm_new = Some(true);
        let separate = issues
            .submit(&second, "s3", "admin")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(separate["created"], true);
        assert_ne!(separate["entry"], only_entry(&filed));
        assert_eq!(separate["related"][0]["entry"], only_entry(&filed));
        assert_eq!(separate["related"][0]["kind"], "suggested");
        assert_eq!(separate["related"][0]["score"], 1.0);
    }

    #[tokio::test]
    async fn relate_and_unlink_turn_verdicts_into_link_kinds() {
        let (_root, issues) = tracker().await;
        let first = issues
            .submit(
                &submission("bug", "Chat scroll jumps at load", "Chat scrolling"),
                "s1",
                "admin",
            )
            .await
            .unwrap()
            .unwrap();
        let second = issues
            .submit(
                &submission("bug", "Chat scroll jumps at load again", "Chat scrolling"),
                "s2",
                "admin",
            )
            .await
            .unwrap()
            .unwrap();
        let (first_id, second_id) = (only_entry(&first), only_entry(&second));
        let related = issues
            .manage(
                &ManageArgs {
                    action: "relate".to_owned(),
                    entry: Some(second_id),
                    into: Some(first_id),
                    kind: Some("same".to_owned()),
                    ..ManageArgs::default()
                },
                "admin",
            )
            .await
            .unwrap();
        assert_eq!(related["kind"], "same");
        // The upgrade keeps the score the suggestion carried, for the calibration.
        let stored = issues.get(second_id).await.unwrap().unwrap();
        assert_eq!(stored["links"][0]["kind"], "same");
        assert!(stored["links"][0]["score"].as_f64().unwrap() >= MATCH_SCORE);
        // Relating the pair in the other direction replaces, never forks.
        let reversed = issues
            .manage(
                &ManageArgs {
                    action: "relate".to_owned(),
                    entry: Some(first_id),
                    into: Some(second_id),
                    kind: Some("same".to_owned()),
                    ..ManageArgs::default()
                },
                "admin",
            )
            .await
            .unwrap();
        assert_eq!(reversed["related"], true);
        let after = issues.get(second_id).await.unwrap().unwrap();
        assert_eq!(after["links"].as_array().unwrap().len(), 1);
        // A dismissal is recorded, not deleted, so the calibration sees both verdicts.
        let dismissed = issues
            .manage(
                &ManageArgs {
                    action: "unlink".to_owned(),
                    entry: Some(second_id),
                    into: Some(first_id),
                    ..ManageArgs::default()
                },
                "admin",
            )
            .await
            .unwrap();
        assert_eq!(dismissed["unlinked"], true);
        let ended = issues.get(second_id).await.unwrap().unwrap();
        assert_eq!(ended["links"][0]["kind"], "dismissed");
        let calibration = issues.calibration().await.unwrap();
        assert_eq!(calibration["match_score"], MATCH_SCORE);
        assert!(
            calibration["features"]
                .as_array()
                .unwrap()
                .iter()
                .any(|row| row["kind"] == "dismissed"),
            "the dismissed verdict is visible in the calibration table"
        );
    }

    #[tokio::test]
    async fn verify_stamps_open_entries_and_skips_closed_ones() {
        let (_root, issues) = tracker().await;
        let filed = issues
            .submit(
                &submission("bug", "Chat scroll jumps at load", "Chat scrolling"),
                "s1",
                "admin",
            )
            .await
            .unwrap()
            .unwrap();
        let entry = only_entry(&filed);
        let stamped = issues
            .manage(
                &ManageArgs {
                    action: "verify".to_owned(),
                    entries: Some(vec![entry]),
                    commit: Some("5d1b2b9".to_owned()),
                    note: Some("Checked against scheduler.py settle()".to_owned()),
                    ..ManageArgs::default()
                },
                "admin",
            )
            .await
            .unwrap();
        assert_eq!(stamped["verified"], json!([entry]));
        let stored = issues.get(entry).await.unwrap().unwrap();
        assert_eq!(stored["entry"]["verified_commit"], "5d1b2b9");
        assert_eq!(stored["entry"]["verified_by"], "admin");
        assert!(stored["entry"]["verified_at"].as_i64().unwrap() > 0);
        assert!(
            stored["comments"]
                .as_array()
                .unwrap()
                .iter()
                .any(|comment| comment["body"]
                    .as_str()
                    .unwrap()
                    .contains("scheduler.py settle()")),
            "the verification note becomes a comment"
        );
        let resolved = issues
            .manage(
                &ManageArgs {
                    action: "resolve".to_owned(),
                    entries: Some(vec![entry]),
                    status: Some("resolved".to_owned()),
                    commit: Some("abc123".to_owned()),
                    note: Some("Fixed".to_owned()),
                    ..ManageArgs::default()
                },
                "admin",
            )
            .await
            .unwrap();
        assert_eq!(resolved["resolved"], json!([entry]));
        let again = issues
            .manage(
                &ManageArgs {
                    action: "verify".to_owned(),
                    entries: Some(vec![entry]),
                    commit: Some("later".to_owned()),
                    ..ManageArgs::default()
                },
                "admin",
            )
            .await
            .unwrap();
        // A resolved row carries its own proof; verification is for unresolved premises.
        assert_eq!(again["verified"], json!([]));
        assert_eq!(again["skipped"], json!([entry]));
    }

    #[tokio::test]
    async fn set_status_parks_and_unparks_entries() {
        let (_root, issues) = tracker().await;
        let filed = issues
            .submit(
                &submission(
                    "improvement",
                    "Remember the read position",
                    "Chat scrolling",
                ),
                "s1",
                "admin",
            )
            .await
            .unwrap()
            .unwrap();
        let entry = only_entry(&filed);
        let parked = issues
            .manage(
                &ManageArgs {
                    action: "set_status".to_owned(),
                    entries: Some(vec![entry]),
                    status: Some("deferred".to_owned()),
                    ..ManageArgs::default()
                },
                "admin",
            )
            .await
            .unwrap();
        assert_eq!(parked["moved"], json!([entry]));
        assert_eq!(
            issues.get(entry).await.unwrap().unwrap()["entry"]["status"],
            "deferred"
        );
        let back = issues
            .manage(
                &ManageArgs {
                    action: "set_status".to_owned(),
                    entries: Some(vec![entry]),
                    status: Some("open".to_owned()),
                    ..ManageArgs::default()
                },
                "admin",
            )
            .await
            .unwrap();
        assert_eq!(back["moved"], json!([entry]));
        assert_eq!(
            issues.get(entry).await.unwrap().unwrap()["entry"]["status"],
            "open"
        );
        // The closed states stay with resolve and merge.
        assert!(check_manage(&ManageArgs {
            action: "set_status".to_owned(),
            entries: Some(vec![entry]),
            status: Some("resolved".to_owned()),
            ..ManageArgs::default()
        })
        .is_some());
    }

    #[tokio::test]
    async fn add_to_records_an_occurrence_instead_of_a_second_entry() {
        let (_root, issues) = tracker().await;
        let filed = issues
            .submit(
                &submission("bug", "Chat scroll jumps at load", "Chat scrolling"),
                "s1",
                "admin",
            )
            .await
            .unwrap()
            .unwrap();
        let entry = only_entry(&filed);
        let added = issues
            .submit(
                &WriteArgs {
                    action: "submit".to_owned(),
                    add_to: Some(entry),
                    note: Some("Seen again after opening two chats.".to_owned()),
                    error_signature: Some("panic: index out of bounds".to_owned()),
                    ..WriteArgs::default()
                },
                "s2",
                "admin",
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(added["created"], false);
        let read = issues.get(entry).await.unwrap().unwrap();
        // The filing session is the first occurrence; the one added here follows it.
        assert_eq!(read["occurrences"].as_array().unwrap().len(), 2);
        assert_eq!(read["occurrences"][0]["note"], "Filed");
        assert_eq!(
            read["occurrences"][1]["note"],
            "Seen again after opening two chats."
        );
        assert_eq!(
            read["occurrences"][1]["error_signature"],
            "panic: index out of bounds"
        );
    }

    #[tokio::test]
    async fn concurrent_detected_filings_share_one_entry() {
        let (_root, issues) = tracker().await;
        let issues = std::sync::Arc::new(issues);
        let filings: Vec<_> = (0..8)
            .map(|n| {
                let issues = issues.clone();
                tokio::spawn(async move {
                    issues
                        .file_detected("race: same key", "x", &json!({}), &format!("s{n}"), "admin")
                        .await
                        .unwrap()
                })
            })
            .collect();
        let mut entries = BTreeSet::new();
        let mut created = 0;
        for filing in filings {
            let result = filing.await.unwrap();
            entries.insert(result["entry"].as_i64().unwrap());
            created += usize::from(result["created"] == true);
        }
        assert_eq!(entries.len(), 1);
        assert_eq!(created, 1);
        let entry = issues
            .get(*entries.first().unwrap())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(entry["occurrences"].as_array().unwrap().len(), 8);
    }

    #[tokio::test]
    async fn detected_friction_files_once_and_counts_each_session() {
        let (_root, issues) = tracker().await;
        let key = "file_read: one result paged 3+ times";
        let first = issues
            .file_detected(key, "pages 3", &json!({}), "s1", "admin")
            .await
            .unwrap();
        assert_eq!(first["created"], true);
        let again = issues
            .file_detected(key, "pages 4", &json!({}), "s2", "admin")
            .await
            .unwrap();
        assert_eq!(again["created"], false);
        assert_eq!(again["entry"], first["entry"]);
        let entry = issues.get(only_entry(&first)).await.unwrap().unwrap();
        assert_eq!(entry["entry"]["kind"], "friction");
        assert_eq!(entry["entry"]["feature"], DETECTED_FEATURE);
        assert_eq!(entry["occurrences"].as_array().unwrap().len(), 2);
        let listed = issues.session_entries("s2").await.unwrap();
        assert_eq!(listed["entries"][0]["entry"], first["entry"]);
        assert_eq!(listed["entries"][0]["here"], 1);
        assert_eq!(listed["entries"][0]["occurrences"], 2);
        assert!(issues.session_entries("s3").await.unwrap()["entries"]
            .as_array()
            .unwrap()
            .is_empty());
        // A resolved entry is not reopened: the same friction files a new one.
        issues
            .resolve(&[only_entry(&first)], "resolved", "abc123", "fixed")
            .await
            .unwrap();
        let later = issues
            .file_detected(key, "pages 3", &json!({}), "s4", "admin")
            .await
            .unwrap();
        assert_eq!(later["created"], true);
    }

    #[tokio::test]
    async fn the_table_lists_every_entry_and_manage_runs_the_tool_actions() {
        let (_root, issues) = tracker().await;
        let first = issues
            .file_detected(
                "file_read: one result paged 3+ times",
                "pages 3",
                &json!({}),
                "s1",
                "admin",
            )
            .await
            .unwrap();
        issues
            .file_detected("build failed", "notice", &json!({}), "s1", "admin")
            .await
            .unwrap();
        let table = issues.table().await.unwrap();
        assert_eq!(table["entries"].as_array().unwrap().len(), 2);
        assert_eq!(table["entries"][1]["occurrences"], 1);
        assert_eq!(table["entries"][1]["feature"], DETECTED_FEATURE);
        let args = ManageArgs {
            action: "set_priority".to_owned(),
            entries: Some(vec![only_entry(&first)]),
            priority: Some("high".to_owned()),
            ..ManageArgs::default()
        };
        assert!(check_manage(&args).is_none());
        issues.manage(&args, "admin").await.unwrap();
        let resolve = ManageArgs {
            action: "resolve".to_owned(),
            entries: Some(vec![only_entry(&first)]),
            status: Some("wontfix".to_owned()),
            note: Some("Paging is expected here".to_owned()),
            commit: Some("none".to_owned()),
            ..ManageArgs::default()
        };
        assert!(check_manage(&resolve).is_none());
        issues.manage(&resolve, "admin").await.unwrap();
        let entry = issues.get(only_entry(&first)).await.unwrap().unwrap();
        assert_eq!(entry["entry"]["priority"], "high");
        assert_eq!(entry["entry"]["status"], "wontfix");
    }

    #[tokio::test]
    async fn comments_are_append_only() {
        let (_root, issues) = tracker().await;
        let filed = issues
            .submit(
                &submission("bug", "Chat scroll jumps at load", "Chat scrolling"),
                "s1",
                "admin",
            )
            .await
            .unwrap()
            .unwrap();
        let entry = only_entry(&filed);
        assert!(issues
            .comment(entry, "First look.", "admin")
            .await
            .unwrap()
            .is_some());
        assert!(issues
            .comment(entry, "Second look.", "admin")
            .await
            .unwrap()
            .is_some());
        let read = issues.get(entry).await.unwrap().unwrap();
        let comments = read["comments"].as_array().unwrap();
        assert_eq!(comments.len(), 2);
        assert_eq!(comments[0]["body"], "First look.");
        assert_eq!(comments[1]["body"], "Second look.");
    }

    #[tokio::test]
    async fn features_are_created_by_name_with_similar_name_hints() {
        let (_root, issues) = tracker().await;
        issues
            .submit(
                &submission("bug", "Chat scroll jumps at load", "Chat scrolling"),
                "s1",
                "admin",
            )
            .await
            .unwrap();
        let mut second = submission(
            "improvement",
            "Chat could remember the place",
            "Chat scrolling bugs",
        );
        second.confirm_new = Some(true);
        let filed = issues
            .submit(&second, "s2", "admin")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(filed["created"], true);
        assert!(filed["similar_features"]
            .as_array()
            .unwrap()
            .iter()
            .any(|name| name == "Chat scrolling"));
        let features: Vec<String> = sqlx::query_scalar("SELECT name FROM features ORDER BY name")
            .fetch_all(&issues.pool)
            .await
            .unwrap();
        assert_eq!(features, ["Chat scrolling", "Chat scrolling bugs"]);
    }

    #[test]
    fn only_an_administrator_may_search_or_manage() {
        assert!(check_administrator(true).is_none());
        assert!(check_administrator(false)
            .unwrap()
            .contains("Only an administrator"));
    }

    #[tokio::test]
    async fn resolving_many_closes_only_the_named_entries() {
        let (_root, issues) = tracker().await;
        let mut first = submission("bug", "Chat scroll jumps at load", "Chat scrolling");
        first.confirm_new = Some(true);
        let mut second = submission("bug", "Composer hides the last line", "Composer");
        second.confirm_new = Some(true);
        let mut third = submission("friction", "Every save needs two clicks", "Settings");
        third.confirm_new = Some(true);
        let one = only_entry(&issues.submit(&first, "s1", "admin").await.unwrap().unwrap());
        let two = only_entry(
            &issues
                .submit(&second, "s1", "admin")
                .await
                .unwrap()
                .unwrap(),
        );
        let three = only_entry(&issues.submit(&third, "s1", "admin").await.unwrap().unwrap());
        let resolved = issues
            .resolve(
                &[one, two],
                "resolved",
                "release-9ec59589",
                "Fixed in the composer pass.",
            )
            .await
            .unwrap();
        assert_eq!(resolved["resolved"], json!([one, two]));
        let read = issues.get(one).await.unwrap().unwrap();
        assert_eq!(read["entry"]["status"], "resolved");
        assert_eq!(read["entry"]["resolution_commit"], "release-9ec59589");
        assert_eq!(
            read["entry"]["resolution_note"],
            "Fixed in the composer pass."
        );
        assert_eq!(
            issues.get(two).await.unwrap().unwrap()["entry"]["status"],
            "resolved"
        );
        assert_eq!(
            issues.get(three).await.unwrap().unwrap()["entry"]["status"],
            "open"
        );
        let claimed = issues
            .claim(&[three], "issue-reporting-task-1", "admin")
            .await
            .unwrap();
        assert_eq!(claimed["claimed"], json!([three]));
        let read_three = issues.get(three).await.unwrap().unwrap();
        assert_eq!(
            read_three["entry"]["claimed_task"],
            "issue-reporting-task-1"
        );
        assert_eq!(read_three["entry"]["claimed_by"], "admin");
        let after = issues
            .claim(&[one], "issue-reporting-task-1", "admin")
            .await
            .unwrap();
        assert_eq!(after["skipped"], json!([one]));
    }

    #[tokio::test]
    async fn merging_marks_the_duplicate_and_points_at_the_canonical_entry() {
        let (_root, issues) = tracker().await;
        let mut first = submission("bug", "Chat scroll jumps at load", "Chat scrolling");
        first.confirm_new = Some(true);
        let mut second = submission("bug", "Chat scroll jumps at load again", "Chat scrolling");
        second.confirm_new = Some(true);
        let canonical = only_entry(&issues.submit(&first, "s1", "admin").await.unwrap().unwrap());
        let duplicate = only_entry(
            &issues
                .submit(&second, "s2", "admin")
                .await
                .unwrap()
                .unwrap(),
        );
        let merged = issues.merge(duplicate, canonical, "admin").await.unwrap();
        assert_eq!(merged["merged"], true);
        let read = issues.get(duplicate).await.unwrap().unwrap();
        assert_eq!(read["entry"]["status"], "duplicate");
        assert_eq!(read["entry"]["merged_into"], canonical);
        assert!(read["comments"][0]["body"]
            .as_str()
            .unwrap()
            .contains(&format!("#{canonical}")));
    }

    #[tokio::test]
    async fn feature_rename_and_feature_merge_move_the_entries() {
        let (_root, issues) = tracker().await;
        let mut first = submission("bug", "Chat scroll jumps at load", "Alpha");
        first.confirm_new = Some(true);
        let entry = only_entry(&issues.submit(&first, "s1", "admin").await.unwrap().unwrap());
        let renamed = issues.feature_rename("Alpha", "Beta").await.unwrap();
        assert_eq!(renamed["renamed"], true);
        let beta = issues
            .search(&ReadArgs {
                action: "search".to_owned(),
                feature: Some("Beta".to_owned()),
                ..ReadArgs::default()
            })
            .await
            .unwrap();
        assert_eq!(beta["count"], 1);
        let mut second = submission("bug", "Composer hides the last line", "Gamma");
        second.confirm_new = Some(true);
        let second_entry = only_entry(
            &issues
                .submit(&second, "s2", "admin")
                .await
                .unwrap()
                .unwrap(),
        );
        let folded = issues.feature_merge("Gamma", "Beta").await.unwrap();
        assert_eq!(folded["feature_merged"], true);
        assert_eq!(folded["entries"], 1);
        assert_eq!(
            issues.get(second_entry).await.unwrap().unwrap()["entry"]["feature"],
            "Beta"
        );
        assert_eq!(
            issues.get(entry).await.unwrap().unwrap()["entry"]["feature"],
            "Beta"
        );
    }

    #[tokio::test]
    async fn revise_replaces_the_text_and_keeps_the_previous_words_as_a_comment() {
        let (_root, issues) = tracker().await;
        let filed = issues
            .submit(
                &submission("bug", "Chat scroll jumps at load", "Chat scrolling"),
                "s1",
                "admin",
            )
            .await
            .unwrap()
            .unwrap();
        let entry = only_entry(&filed);
        let revised = issues
            .manage(
                &ManageArgs {
                    action: "revise".to_owned(),
                    entry: Some(entry),
                    title: Some("Chat scroll jumps at load and after compaction".to_owned()),
                    ..ManageArgs::default()
                },
                "admin",
            )
            .await
            .unwrap();
        assert_eq!(revised["revised"], true);
        assert_eq!(revised["changed"][0], "title");
        let stored = issues.get(entry).await.unwrap().unwrap();
        assert_eq!(
            stored["entry"]["title"],
            "Chat scroll jumps at load and after compaction"
        );
        // The body the kind needed is untouched: only the named field changed.
        assert_eq!(
            stored["entry"]["body"],
            "The chat opens halfway down the transcript"
        );
        let comments = stored["comments"].as_array().unwrap();
        assert_eq!(comments.len(), 1);
        let trail = comments[0]["body"].as_str().unwrap();
        assert!(trail.contains("Revised title."));
        assert!(trail.contains("Previous title: Chat scroll jumps at load"));
    }

    #[tokio::test]
    async fn revise_refuses_closed_entries_and_unchanged_values() {
        let (_root, issues) = tracker().await;
        let filed = issues
            .submit(
                &submission("bug", "Chat scroll jumps at load", "Chat scrolling"),
                "s1",
                "admin",
            )
            .await
            .unwrap()
            .unwrap();
        let entry = only_entry(&filed);
        let same = issues
            .manage(
                &ManageArgs {
                    action: "revise".to_owned(),
                    entry: Some(entry),
                    title: Some("Chat scroll jumps at load".to_owned()),
                    ..ManageArgs::default()
                },
                "admin",
            )
            .await
            .unwrap();
        assert_eq!(same["revised"], false);
        assert_eq!(same["reason"], "every given field already holds that value");
        let resolved = issues
            .manage(
                &ManageArgs {
                    action: "resolve".to_owned(),
                    entries: Some(vec![entry]),
                    status: Some("resolved".to_owned()),
                    commit: Some("4d5e6f".to_owned()),
                    note: Some("Fixed".to_owned()),
                    ..ManageArgs::default()
                },
                "admin",
            )
            .await
            .unwrap();
        assert_eq!(resolved["resolved"], json!([entry]));
        let closed = issues
            .manage(
                &ManageArgs {
                    action: "revise".to_owned(),
                    entry: Some(entry),
                    title: Some("A new title".to_owned()),
                    ..ManageArgs::default()
                },
                "admin",
            )
            .await
            .unwrap();
        assert_eq!(closed["revised"], false);
        assert!(closed["reason"]
            .as_str()
            .unwrap()
            .contains("a closed entry can only be refiled with feature or kind"));
    }

    #[test]
    fn revise_needs_one_bounded_field_and_a_positive_entry() {
        let nothing = check_manage(&ManageArgs {
            action: "revise".to_owned(),
            entry: Some(1),
            ..ManageArgs::default()
        });
        assert_eq!(
            nothing,
            Some(
                "revise needs at least one of title, body, detail, error_signature, feature, kind"
                    .to_owned()
            )
        );
        assert!(check_manage(&ManageArgs {
            action: "revise".to_owned(),
            entry: Some(1),
            title: Some("A corrected title".to_owned()),
            ..ManageArgs::default()
        })
        .is_none());
        assert_eq!(
            check_manage(&ManageArgs {
                action: "revise".to_owned(),
                title: Some("A corrected title".to_owned()),
                ..ManageArgs::default()
            }),
            Some("entry is required: the entry to revise".to_owned())
        );
        let oversized = "x".repeat(TITLE_LIMIT + 1);
        assert!(check_manage(&ManageArgs {
            action: "revise".to_owned(),
            entry: Some(1),
            title: Some(oversized),
            ..ManageArgs::default()
        })
        .is_some());
    }

    #[tokio::test]
    async fn open_refreshes_an_hourly_backup_beside_the_database() {
        let root = tempfile::tempdir().unwrap();
        let issues = Issues::open(root.path()).await.unwrap();
        let backup = root.path().join("db/issues-backup.db");
        assert!(backup.is_file(), "the first open takes a snapshot");
        issues
            .submit(
                &submission("bug", "Backup runs on open", "Chat scrolling"),
                "s1",
                "admin",
            )
            .await
            .unwrap();
        // A missing backup is stale, so the next open takes a snapshot with the entry.
        std::fs::remove_file(&backup).unwrap();
        Issues::open(root.path()).await.unwrap();
        assert!(backup.is_file());
        let options = sqlx::sqlite::SqliteConnectOptions::new().filename(&backup);
        let snapshot = sqlx::SqlitePool::connect_with(options).await.unwrap();
        let stored: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM entries")
            .fetch_one(&snapshot)
            .await
            .unwrap();
        snapshot.close().await;
        assert_eq!(stored, 1, "the backup holds what the tracker held");
        assert!(
            !root.path().join("db/issues-backup.staging.db").is_file(),
            "the staged snapshot was renamed away"
        );
    }

    #[test]
    fn checks_require_the_fields_each_kind_and_action_needs() {
        assert!(check_write(&submission("bug", "A title", "Chat")).is_none());
        assert!(check_write(&submission("improvement", "A title", "Chat")).is_none());
        assert!(check_write(&submission("friction", "A title", "Chat")).is_none());
        let mut no_evidence = submission("bug", "A title", "Chat");
        no_evidence.evidence = None;
        assert!(check_write(&no_evidence).is_some());
        let mut no_benefit = submission("improvement", "A title", "Chat");
        no_benefit.benefit = None;
        assert!(check_write(&no_benefit).is_some());
        let mut no_cost = submission("friction", "A title", "Chat");
        no_cost.cost = None;
        assert!(check_write(&no_cost).is_some());
        let mut unknown = submission("message", "A title", "Chat");
        unknown.kind = Some("message".to_owned());
        assert!(check_write(&unknown).is_some());
        assert!(check_write(&WriteArgs {
            action: "occurrence".to_owned(),
            ..WriteArgs::default()
        })
        .is_some());
        assert!(check_manage(&ManageArgs {
            action: "resolve".to_owned(),
            entries: Some(vec![1]),
            note: Some("Fixed".to_owned()),
            ..ManageArgs::default()
        })
        .is_some());
        assert!(check_manage(&ManageArgs {
            action: "claim".to_owned(),
            entries: Some(vec![1]),
            ..ManageArgs::default()
        })
        .is_some());
        assert!(similarity("chat scroll jumps", "chat scroll jumps again") > MATCH_SCORE);
        assert!(similarity("chat", "settings") < MATCH_SCORE);
    }

    #[tokio::test]
    async fn resolve_unverified_records_the_fix_without_claiming_resolution() {
        let (_root, issues) = tracker().await;
        let filed = issues
            .submit(
                &submission("bug", "Chat scroll jumps at load", "Chat scrolling"),
                "s1",
                "admin",
            )
            .await
            .unwrap()
            .unwrap();
        let entry = only_entry(&filed);
        let missing = ManageArgs {
            action: "resolve".to_owned(),
            entries: Some(vec![entry]),
            status: Some("unverified".to_owned()),
            note: Some("Released".to_owned()),
            ..ManageArgs::default()
        };
        assert!(check_manage(&missing).is_some());
        let args = ManageArgs {
            action: "resolve".to_owned(),
            entries: Some(vec![entry]),
            status: Some("unverified".to_owned()),
            commit: Some("10ef8fa0".to_owned()),
            note: Some("Released, awaiting device check".to_owned()),
            ..ManageArgs::default()
        };
        assert!(check_manage(&args).is_none());
        let moved = issues.manage(&args, "admin").await.unwrap();
        assert_eq!(moved["status"], "unverified");
        assert_eq!(moved["resolved"], json!([entry]));
        let stored = issues.get(entry).await.unwrap().unwrap();
        assert_eq!(stored["entry"]["status"], "unverified");
        assert_eq!(stored["entry"]["resolution_commit"], "10ef8fa0");
        assert_eq!(
            stored["entry"]["resolution_note"],
            "Released, awaiting device check"
        );
        assert_eq!(stored["entry"]["resolved_at"], 0);
        let listed = issues
            .search(&ReadArgs {
                action: "search".to_owned(),
                status: Some("unverified".to_owned()),
                ..ReadArgs::default()
            })
            .await
            .unwrap();
        assert_eq!(listed["count"], 1);
        assert_eq!(listed["entries"][0]["entry"], entry);
        assert_eq!(
            issues
                .search(&ReadArgs {
                    action: "search".to_owned(),
                    status: Some("resolved".to_owned()),
                    ..ReadArgs::default()
                })
                .await
                .unwrap()["count"],
            0
        );
        // Premise verification skips the fixed-but-unverified row.
        let verified = issues
            .manage(
                &ManageArgs {
                    action: "verify".to_owned(),
                    entries: Some(vec![entry]),
                    commit: Some("10ef8fa0".to_owned()),
                    ..ManageArgs::default()
                },
                "admin",
            )
            .await
            .unwrap();
        assert_eq!(verified["verified"], json!([]));
        assert_eq!(verified["skipped"], json!([entry]));
        // Only a later resolve after confirmation sets resolved_at.
        let confirmed = ManageArgs {
            action: "resolve".to_owned(),
            entries: Some(vec![entry]),
            status: Some("resolved".to_owned()),
            commit: Some("10ef8fa0".to_owned()),
            note: Some("Confirmed on device".to_owned()),
            ..ManageArgs::default()
        };
        assert!(check_manage(&confirmed).is_none());
        let done = issues.manage(&confirmed, "admin").await.unwrap();
        assert_eq!(done["resolved"], json!([entry]));
        let stored = issues.get(entry).await.unwrap().unwrap();
        assert_eq!(stored["entry"]["status"], "resolved");
        assert_eq!(stored["entry"]["resolution_note"], "Confirmed on device");
        assert!(stored["entry"]["resolved_at"].as_i64().unwrap() > 0);
    }

    #[tokio::test]
    async fn set_status_unverified_records_commit_and_new_reports_link_regards() {
        let (_root, issues) = tracker().await;
        let filed = issues
            .submit(
                &submission("bug", "Chat scroll jumps at load", "Chat scrolling"),
                "s1",
                "admin",
            )
            .await
            .unwrap()
            .unwrap();
        let entry = only_entry(&filed);
        assert!(check_manage(&ManageArgs {
            action: "set_status".to_owned(),
            entries: Some(vec![entry]),
            status: Some("unverified".to_owned()),
            ..ManageArgs::default()
        })
        .is_some());
        let args = ManageArgs {
            action: "set_status".to_owned(),
            entries: Some(vec![entry]),
            status: Some("unverified".to_owned()),
            commit: Some("abc123".to_owned()),
            note: Some("Shipped without reproduction".to_owned()),
            ..ManageArgs::default()
        };
        assert!(check_manage(&args).is_none());
        let moved = issues.manage(&args, "admin").await.unwrap();
        assert_eq!(moved["moved"], json!([entry]));
        let stored = issues.get(entry).await.unwrap().unwrap();
        assert_eq!(stored["entry"]["status"], "unverified");
        assert_eq!(stored["entry"]["resolution_commit"], "abc123");
        assert_eq!(
            stored["entry"]["resolution_note"],
            "Shipped without reproduction"
        );
        assert_eq!(stored["entry"]["resolved_at"], 0);
        // A new similar report points regards at the unverified fix, not suggested.
        let later = issues
            .submit(
                &submission("bug", "Chat scroll jumps at load again", "Chat scrolling"),
                "s2",
                "admin",
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(later["created"], true);
        assert_eq!(later["related"][0]["entry"], entry);
        assert_eq!(later["related"][0]["kind"], "regards");
        // Reopening is still possible with set_status, and resolved stays with resolve.
        let reopened = issues
            .manage(
                &ManageArgs {
                    action: "set_status".to_owned(),
                    entries: Some(vec![entry]),
                    status: Some("open".to_owned()),
                    ..ManageArgs::default()
                },
                "admin",
            )
            .await
            .unwrap();
        assert_eq!(reopened["moved"], json!([entry]));
        assert_eq!(
            issues.get(entry).await.unwrap().unwrap()["entry"]["status"],
            "open"
        );
        assert!(check_manage(&ManageArgs {
            action: "set_status".to_owned(),
            entries: Some(vec![entry]),
            status: Some("resolved".to_owned()),
            ..ManageArgs::default()
        })
        .is_some());
    }

    #[test]
    fn cause_keys_mask_ids_and_keep_the_first_clause() {
        assert_eq!(cause_key("No open note 4e983c4a58c4"), "No open note …");
        assert_eq!(cause_key("bytes 9679"), "bytes …");
        assert_eq!(
            cause_key("Broker-only change is not installed: build_deploy would rebuild"),
            "Broker-only change is not installed"
        );
        assert_eq!(cause_key("read /code/a.rs 12 failed"), "read … failed");
        assert_eq!(cause_key("  "), "(no error text)");
    }

    #[tokio::test]
    async fn causes_group_occurrences_and_show_a_cause_that_came_back() {
        let (_root, issues) = tracker().await;
        let first = issues
            .file_detected(
                "t: x",
                "job 1a2b not found",
                &json!({"tool": "t", "run_id": "r1", "call_id": "c1"}),
                "s1",
                "u",
            )
            .await
            .unwrap();
        let entry = only_entry(&first);
        issues
            .file_detected("t: x", "job 9f9f not found", &json!({}), "s2", "u")
            .await
            .unwrap();
        issues
            .file_detected("t: x", "bytes 9000", &json!({}), "s3", "u")
            .await
            .unwrap();
        let read = issues.get(entry).await.unwrap().unwrap();
        assert_eq!(read["causes"][0]["cause"], "job … not found");
        assert_eq!(read["causes"][0]["count"], 2);
        assert_eq!(read["occurrences"][0]["meta"]["call_id"], "c1");
        assert_eq!(read["occurrences"][1]["meta"], json!({}));
        assert_eq!(read["causes"][1]["status"], "open");
        let refused = issues
            .resolve_cause(entry, "never seen", "resolved", "", "", "u")
            .await
            .unwrap();
        assert_eq!(refused["recorded"], false);
        issues
            .resolve_cause(entry, "job … not found", "resolved", "abc123", "fixed", "u")
            .await
            .unwrap();
        let read = issues.get(entry).await.unwrap().unwrap();
        assert_eq!(read["causes"][0]["status"], "resolved");
        assert_eq!(read["causes"][0]["came_back"], false);
        // A later occurrence of the same cause shows the fix did not cover it.
        sqlx::query("UPDATE occurrences SET created_at=created_at-20")
            .execute(&issues.pool)
            .await
            .unwrap();
        sqlx::query("UPDATE cause_resolutions SET created_at=created_at-10")
            .execute(&issues.pool)
            .await
            .unwrap();
        issues
            .file_detected("t: x", "job 7777 not found", &json!({}), "s4", "u")
            .await
            .unwrap();
        let read = issues.get(entry).await.unwrap().unwrap();
        assert_eq!(read["causes"][0]["since_resolution"], 1);
        assert_eq!(read["causes"][0]["came_back"], true);
    }

    #[tokio::test]
    async fn revise_moves_one_entry_to_another_feature_and_kind() {
        let (_root, issues) = tracker().await;
        let entry = only_entry(
            &issues
                .submit(&submission("bug", "Agent stops early", "broker"), "s", "u")
                .await
                .unwrap()
                .unwrap(),
        );
        let args = ManageArgs {
            action: "revise".to_owned(),
            entry: Some(entry),
            feature: Some("Agent behaviour".to_owned()),
            kind: Some("friction".to_owned()),
            ..ManageArgs::default()
        };
        assert!(check_manage(&args).is_none());
        let reply = issues.revise(entry, &args, "u").await.unwrap();
        assert_eq!(reply["revised"], true);
        let read = issues.get(entry).await.unwrap().unwrap();
        assert_eq!(read["entry"]["feature"], "Agent behaviour");
        assert_eq!(read["entry"]["kind"], "friction");
        assert!(check_manage(&ManageArgs {
            kind: Some("story".to_owned()),
            ..args
        })
        .is_some());
    }

    #[tokio::test]
    async fn revise_refiles_a_closed_entry_but_keeps_its_text() {
        let (_root, issues) = tracker().await;
        let entry = only_entry(
            &issues
                .submit(&submission("bug", "Agent stops early", "broker"), "s", "u")
                .await
                .unwrap()
                .unwrap(),
        );
        issues.resolve(&[entry], "resolved", "abc", "fixed").await.unwrap();
        let refile = ManageArgs {
            action: "revise".to_owned(),
            entry: Some(entry),
            feature: Some("Agent behaviour".to_owned()),
            ..ManageArgs::default()
        };
        assert_eq!(issues.revise(entry, &refile, "u").await.unwrap()["revised"], true);
        let read = issues.get(entry).await.unwrap().unwrap();
        assert_eq!(read["entry"]["feature"], "Agent behaviour");
        assert_eq!(read["entry"]["status"], "resolved");
        let reword = ManageArgs {
            title: Some("New title".to_owned()),
            ..refile
        };
        let refused = issues.revise(entry, &reword, "u").await.unwrap();
        assert_eq!(refused["revised"], false);
        assert!(refused["reason"].as_str().unwrap().contains("closed"));
    }

    #[tokio::test]
    async fn resolve_says_why_it_skipped_an_entry() {
        let (_root, issues) = tracker().await;
        let entry = only_entry(
            &issues
                .submit(&submission("bug", "Agent stops early", "broker"), "s", "u")
                .await
                .unwrap()
                .unwrap(),
        );
        issues.resolve(&[entry], "resolved", "abc", "fixed").await.unwrap();
        let again = issues
            .resolve(&[entry, 99999], "resolved", "def", "docs only")
            .await
            .unwrap();
        assert_eq!(again["skipped"], json!([entry, 99999]));
        let reasons = again["skip_reasons"].as_array().unwrap();
        assert!(reasons[0]["reason"].as_str().unwrap().contains("already resolved"));
        assert!(reasons[1]["reason"].as_str().unwrap().contains("No entry"));
    }
}
