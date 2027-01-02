//! Issue Reporting (docs/issue-reporting.md): the installation's shared issue tracker.
//!
//! One database at `<state root>/db/issues.db` holds every feature, entry, occurrence and
//! comment, so what one session notices is visible to administrators and to later sessions.
//! This crate owns the tables, the queries, the duplicate search and the field rules; the
//! tools in `abilities/Core/issue_reporting` only read arguments and shape results.
use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{QueryBuilder, Row, SqliteConnection, SqlitePool};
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
/// The table's kind rule: [`KINDS`] and [`proposals::KIND`], which only the proposal route files.
pub(crate) const KIND_RULE: &str =
    "CHECK(kind IN ('bug','improvement','friction','ability_proposal'))";
/// The statuses an entry may hold. Validated here, not by the table: the set is workflow
/// state that grows by design, and a table constraint would force a rebuild each time.
pub const STATUSES: &[&str] = &[
    "open",
    "in_progress",
    "needs_review",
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
    "needs_review",
    "deferred",
    "unverified",
    "resolved",
    "wontfix",
    "duplicate",
    "all",
];
/// The actions `issue_write` accepts.
pub const WRITE_ACTIONS: &[&str] = &["submit", "occurrence", "comment"];

/// A write's answer to someone who is not an administrator, who may not read the tracker:
/// entry numbers and link kinds, never another entry's title, text or status. An occurrence on
/// entry `occurrence_of` answers the same whether or not that entry exists, so nobody can read
/// the tracker by trying numbers.
pub fn reporter_answer(written: Option<Value>, occurrence_of: Option<i64>) -> Option<Value> {
    if let Some(entry) = occurrence_of {
        return Some(json!({
            "entry": entry,
            "note": format!("Recorded on entry #{entry} if it exists."),
        }));
    }
    let written = written?;
    let mut answer = serde_json::Map::new();
    for key in [
        "created",
        "entry",
        "occurrence",
        "feature",
        "kind",
        "similar_features",
        "matched_on",
    ] {
        if !written[key].is_null() {
            answer.insert(key.to_owned(), written[key].clone());
        }
    }
    if let Some(related) = written["related"].as_array() {
        let related: Vec<Value> = related
            .iter()
            .map(|link| {
                json!({"entry": link["entry"], "kind": link["kind"], "score": link["score"],
                    "matched_on": link["matched_on"]})
            })
            .collect();
        answer.insert("related".to_owned(), Value::Array(related));
    }
    Some(Value::Object(answer))
}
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
    "touch",
    "release",
    "set_lease",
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
    "clear_tool_text",
];
/// The verdicts `resolve_cause` records on one cause of an entry: `resolved` by a fix, or
/// `expected` for a refusal working as designed that should stop counting as a problem.
pub const CAUSE_STATUSES: &[&str] = &["resolved", "expected"];
/// Longest cause key, in bytes.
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
/// Longest note a person adds to a report they filed with one press, in characters.
pub const REPORT_NOTE_LIMIT: usize = 1000;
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
/// Hits a detected problem needs before it opens an entry, when one hit is not enough.
pub const OPEN_HITS: i64 = 5;
/// Chats those hits must come from.
pub const OPEN_SESSIONS: i64 = 3;
/// Days within which they must fall; older hits below the line are forgotten.
pub const OPEN_DAYS: i64 = 7;

/// When a detected problem that has no entry yet opens one (docs/issue-reporting.md, "When the
/// app files"). Below its line a hit is kept only as a content-free sighting (key, chat, day).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Open {
    /// The first hit opens it.
    AtOnce,
    /// `hits` hits from at least `chats` chats within `days` days (at most [`OPEN_DAYS`]).
    After { hits: i64, chats: i64, days: i64 },
}

impl Open {
    /// Friction: [`OPEN_HITS`] hits from [`OPEN_SESSIONS`] chats within [`OPEN_DAYS`] days.
    pub const FRICTION: Self = Self::After {
        hits: OPEN_HITS,
        chats: OPEN_SESSIONS,
        days: OPEN_DAYS,
    };
    /// A log error or a browser script error: its second sighting within seven days, so a
    /// rare but real error is not lost and a one-off is not filed.
    pub const ON_REPEAT: Self = Self::After {
        hits: 2,
        chats: 1,
        days: 7,
    };
    /// A tool refusal that already tells the agent what to do: the same refusal in five
    /// different chats in one day, when the tool's own description is the likely cause.
    pub const ACROSS_CHATS: Self = Self::After {
        hits: 5,
        chats: 5,
        days: 1,
    };
}
/// Occurrences an entry stores one by one; later hits are rate limited.
const FULL_OCCURRENCES: i64 = 5;
/// Past [`FULL_OCCURRENCES`], one chat's hits within this many seconds share one row.
const OCCURRENCE_INTERVAL_SECONDS: i64 = 3_600;
/// Words one search matches at most; a longer query uses its first ones.
const SEARCH_WORDS: usize = 32;
/// New detected entries opened per UTC day, counted separately for high priority and the
/// rest; past it, causes count on [`OVERFLOW_KEY`] or [`HIGH_OVERFLOW_KEY`].
pub const DAILY_DETECTED: i64 = 20;
/// The one entry that counts normal and low detected causes past the daily cap.
pub const OVERFLOW_KEY: &str = "intake overflow: new detected entries over the daily cap";
/// Its high-priority counterpart, so a serious failure is never folded into the other one.
pub const HIGH_OVERFLOW_KEY: &str =
    "intake overflow: new high-priority detected entries over the daily cap";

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
  kind TEXT NOT NULL CHECK(kind IN ('bug','improvement','friction','ability_proposal')),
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
  meta TEXT NOT NULL DEFAULT '{}',
  hits INTEGER NOT NULL DEFAULT 1);
CREATE TABLE IF NOT EXISTS sightings(
  signature TEXT NOT NULL,
  session_id TEXT NOT NULL,
  day INTEGER NOT NULL,
  hits INTEGER NOT NULL,
  PRIMARY KEY(signature,session_id,day));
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
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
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
    /// `submit`: one of [`PRIORITIES`]; `normal` when omitted.
    #[serde(default)]
    pub priority: Option<String>,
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
    /// `search`: words that must all appear in the title, body, detail or error signature.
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
    /// `open`, `deferred` or `unverified` (`in_progress` only comes from `claim`).
    #[serde(default)]
    pub status: Option<String>,
    /// `resolve` or `set_status` `unverified`: the note stored on each entry; for `wontfix` the
    /// reason, in place of a commit.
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
    /// `touch`, `release`, `set_lease`, `resolve`: the work attempt ids `claim` returned.
    #[serde(default)]
    pub attempts: Option<Vec<i64>>,
    /// `claim`: this attempt's lease in minutes (default and bound are live settings);
    /// `set_lease`: an administrator's new lease for an active attempt.
    #[serde(default)]
    pub lease_minutes: Option<i64>,
    /// `claim` or `resolve`: go ahead over another worker's live attempt (needs `reason`).
    #[serde(default)]
    pub force: Option<bool>,
    /// `release`: `blocked`, `deferred` or `gave_up`; with `force`: why.
    #[serde(default)]
    pub reason: Option<String>,
    /// `release`: what the next worker should know.
    #[serde(default)]
    pub handoff: Option<String>,
    /// `resolve_cause`: the cause key, as `issue_read` `get` lists it under `causes`.
    #[serde(default)]
    pub cause: Option<String>,
    /// `clear_tool_text`: carry it out; without it the action only counts what it would clear.
    #[serde(default)]
    pub confirm: Option<bool>,
    /// `clear_tool_text`: also clear notes without pointers written before this Unix time,
    /// which must be before [`META_SINCE`] (older notes all lack pointers, whoever wrote them).
    #[serde(default)]
    pub older_than: Option<i64>,
}

/// What [`Issues::clear_tool_text`] leaves in place of tool output text.
pub const TOOL_TEXT_REMOVED: &str = "[tool output removed]";

/// When occurrences began to carry pointers (`meta`, release baab974a, 2026-12-19 17:31:35
/// -0500). Before it every occurrence has empty `meta`, so empty `meta` says "written by a
/// person or agent" only after it; `clear_tool_text` `older_than` may never reach past it.
pub const META_SINCE: i64 = 1_797_719_495;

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
            if let Some(priority) = args.priority.as_deref().map(str::trim) {
                if !PRIORITIES.contains(&priority) {
                    return Some(format!(
                        "priority must be one of {}, not {priority}",
                        PRIORITIES.join(", ")
                    ));
                }
            }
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
                if !KINDS.contains(&kind) && kind != proposals::KIND {
                    return Some(format!(
                        "kind must be one of {}, {}",
                        KINDS.join(", "),
                        proposals::KIND
                    ));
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
    if let Some(reason) = attempts::check(args, &attempts::Settings::live()) {
        return Some(reason);
    }
    let entries = args.entries.as_deref().unwrap_or(&[]);
    match args.action.trim() {
        "touch" | "release" | "set_lease" => None,
        "claim" => required_entries(entries)
            .or_else(|| optional_bounded(args.broker_id.as_deref(), COMMIT_LIMIT, "broker_id")),
        "resolve" => required_entries(entries).or_else(|| {
            match args.status.as_deref().unwrap_or("resolved").trim() {
                // Nothing was fixed, so there is no commit to name; why must be said (#991).
                "wontfix" => {
                    let note = args.note.as_deref().unwrap_or("");
                    if note.trim().is_empty() {
                        return Some(
                            "wontfix, also for a false alarm, needs a note that says why nothing \
                             is fixed; it needs no commit"
                                .to_owned(),
                        );
                    }
                    let commit = args.commit.as_deref();
                    bounded(note, NOTE_LIMIT, "note").or_else(|| {
                        let named = commit.filter(|commit| !commit.trim().is_empty());
                        optional_bounded(named, COMMIT_LIMIT, "commit")
                    })
                }
                "resolved" | "unverified" => {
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
                Some("in_progress") => Some(
                    "in_progress comes only from claim, which starts a work attempt with a lease"
                        .to_owned(),
                ),
                Some(status) if ["open", "deferred"].contains(&status) => None,
                Some("unverified") => {
                    bounded(args.commit.as_deref().unwrap_or(""), COMMIT_LIMIT, "commit")
                        .or_else(|| optional_bounded(args.note.as_deref(), NOTE_LIMIT, "note"))
                }
                Some(other) => Some(format!(
                    "set_status takes open, deferred or unverified, not {other}; \
                     resolve and merge own resolved and wontfix rows"
                )),
                None => Some("status is required: open, deferred or unverified".to_owned()),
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
        "clear_tool_text" => required_entries(entries).or_else(|| match args.older_than {
            Some(time) if time <= 0 || time > META_SINCE => Some(format!(
                "older_than must be a Unix time in seconds no later than {META_SINCE}, when \
                 notes began to carry pointers; a later note without them is a person's or \
                 agent's own"
            )),
            _ => None,
        }),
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

/// A character that changes or hides text without showing itself: format characters (zero
/// widths, joiners, direction overrides, tags, variation selectors), separators other than space,
/// and private use. [`strip_invisible`] removes them, so a report shows everything it sends.
fn invisible(character: char) -> bool {
    matches!(character,
        '\u{00AD}' | '\u{034F}' | '\u{061C}' | '\u{115F}' | '\u{1160}' | '\u{17B4}' | '\u{17B5}'
        | '\u{180B}'..='\u{180F}' | '\u{200B}'..='\u{200F}' | '\u{2028}'..='\u{202E}'
        | '\u{2060}'..='\u{206F}' | '\u{3164}' | '\u{FE00}'..='\u{FE0F}' | '\u{FEFF}' | '\u{FFA0}'
        | '\u{FFF0}'..='\u{FFFB}' | '\u{E000}'..='\u{F8FF}' | '\u{E0000}'..='\u{E0FFF}'
        | '\u{F0000}'..='\u{10FFFF}' | '\u{1BCA0}'..='\u{1BCA3}' | '\u{1D173}'..='\u{1D17A}'
        | '\u{2800}')
}

/// `text` with every run of empty lines (blank or spaces only) shortened to one empty line, so
/// no stretch of blank space can push the rest of a report out of a person's sight.
fn one_empty_line(text: &str) -> String {
    let mut kept: Vec<&str> = Vec::new();
    for line in text.lines() {
        let blank = line.trim().is_empty();
        if blank && kept.last().is_none_or(|last| last.trim().is_empty()) {
            continue;
        }
        kept.push(if blank { "" } else { line });
    }
    kept.join("\n").trim_end().to_owned()
}

/// `args` with every invisible character removed from its text fields ("⚠️" becomes "⚠"), line
/// breaks in the one-line fields (kind, area, title, error text, priority) turned into spaces and
/// runs of empty lines in the others shortened to one, before the fields are checked, shown on a
/// card or stored: what a person sees on a card is all that is sent. A field left empty counts
/// as missing.
pub fn strip_invisible(args: &mut WriteArgs) {
    for field in [
        &mut args.kind,
        &mut args.feature,
        &mut args.title,
        &mut args.symptom,
        &mut args.evidence,
        &mut args.proposed_change,
        &mut args.benefit,
        &mut args.awkward,
        &mut args.cost,
        &mut args.error_signature,
        &mut args.priority,
        &mut args.note,
        &mut args.body,
    ] {
        if let Some(text) = field.as_mut() {
            text.retain(|character| !invisible(character));
        }
    }
    for field in [
        &mut args.kind,
        &mut args.feature,
        &mut args.title,
        &mut args.error_signature,
        &mut args.priority,
    ] {
        if let Some(text) = field.as_mut() {
            *text = text
                .split(|character: char| character == '\n' || character == '\r')
                .map(str::trim)
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
        }
    }
    for field in [
        &mut args.symptom,
        &mut args.evidence,
        &mut args.proposed_change,
        &mut args.benefit,
        &mut args.awkward,
        &mut args.cost,
        &mut args.note,
        &mut args.body,
    ] {
        if let Some(text) = field.as_mut() {
            *text = one_empty_line(text);
        }
    }
    for field in [
        &mut args.kind,
        &mut args.feature,
        &mut args.title,
        &mut args.symptom,
        &mut args.evidence,
        &mut args.proposed_change,
        &mut args.benefit,
        &mut args.awkward,
        &mut args.cost,
        &mut args.error_signature,
        &mut args.priority,
        &mut args.note,
        &mut args.body,
    ] {
        if field.as_deref().is_some_and(|text| text.trim().is_empty()) {
            *field = None;
        }
    }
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

/// `text` with every quoted span replaced by `…`: quotes hold names, values and user words.
/// An apostrophe inside a word opens nothing; an unclosed quote masks the rest.
fn mask_quotes(text: &str) -> String {
    let mut masked = String::with_capacity(text.len());
    let mut open: Option<char> = None;
    let mut before = ' ';
    let mut characters = text.chars().peekable();
    while let Some(character) = characters.next() {
        match open {
            Some(quote) => {
                let ends = characters.peek().is_none_or(|next| !next.is_alphanumeric());
                if character == quote && ends {
                    open = None;
                }
            }
            None if matches!(character, '\'' | '"' | '`') && !before.is_alphanumeric() => {
                open = Some(character);
                masked.push('…');
            }
            None => masked.push(character),
        }
        before = character;
    }
    masked
}

/// The cause an occurrence's error text points at, so one entry's occurrences group by what
/// actually went wrong. Masks quoted spans, keeps the text up to its first sentence or clause
/// break, then masks every word holding a digit, a slash or an inner dot as `…` (ids, sizes,
/// paths, file names and values differ between occurrences of one cause). Computed when read,
/// so it covers every occurrence already stored; applying it to its own result changes
/// nothing, so most verdicts saved under an older rule are matched through it too.
#[must_use]
pub fn cause_key(note: &str) -> String {
    let text = mask_quotes(note.trim());
    let end = [": ", ". ", "; ", "\n"]
        .iter()
        .filter_map(|mark| text.find(mark))
        .min()
        .unwrap_or(text.len());
    let mut words: Vec<&str> = Vec::new();
    for word in text[..end].trim_end_matches('.').split_whitespace() {
        let masked = word
            .chars()
            .any(|c| c.is_ascii_digit() || matches!(c, '/' | '…'))
            || word.trim_matches('.').contains('.');
        let word = if masked { "…" } else { word };
        if !(word == "…" && words.last() == Some(&"…")) {
            words.push(word);
        }
    }
    let key = clip(&words.join(" "), CAUSE_LIMIT);
    match key.trim_end() {
        "" => "(no error text)".to_owned(),
        key => key.to_owned(),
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

/// One problem the app found on its own, for [`Issues::file_detected`]. `place` and `cause`
/// make the entry's key, so one entry is one cause.
#[derive(Clone, Copy, Debug)]
pub struct Detected<'a> {
    /// What saw it, in words that complete "Detected by the app in …".
    pub source: &'a str,
    /// The feature a new entry is filed under.
    pub feature: &'a str,
    /// One of [`KINDS`].
    pub kind: &'a str,
    /// One of [`PRIORITIES`], for a new entry.
    pub priority: &'a str,
    /// Where it went wrong and how, such as `file_read: not_found`; no user content.
    pub place: &'a str,
    /// The error text its cause is derived from ([`cause_key`]); empty when there is none.
    pub cause: &'a str,
    /// What was seen, stored with the occurrence.
    pub evidence: &'a str,
    /// Content-free pointers (docs/issue-reporting.md, "Occurrence pointers").
    pub meta: &'a Value,
    /// When a new entry opens ([`Open`]).
    pub open: Open,
    /// Tells apart sightings that share the key, such as a log error's line, so two different
    /// problems under one key do not open its entry together; empty for most.
    pub sighting: &'a str,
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
                    sqlx::raw_sql(attempts::SCHEMA).execute(&pool).await?;
                    // Databases made before ability proposals allow only three kinds.
                    proposals::widen_kinds(&pool).await?;
                    sqlx::raw_sql(proposals::SCHEMA).execute(&pool).await?;
                    // Databases made before occurrence pointers or hit counts lack the column.
                    for (column, definition) in [
                        ("meta", "TEXT NOT NULL DEFAULT '{}'"),
                        ("hits", "INTEGER NOT NULL DEFAULT 1"),
                    ] {
                        let present: i64 = sqlx::query_scalar(
                            "SELECT COUNT(*) FROM pragma_table_info('occurrences') WHERE name=?",
                        )
                        .bind(column)
                        .fetch_one(&pool)
                        .await?;
                        if present == 0 {
                            sqlx::raw_sql(&format!(
                                "ALTER TABLE occurrences ADD COLUMN {column} {definition}"
                            ))
                            .execute(&pool)
                            .await?;
                        }
                    }
                    pools.insert(path.clone(), pool.clone());
                    pool
                }
            }
        };
        let issues = Self { pool };
        issues.migrate_old_claims().await?;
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
        self.submit_with(args, sid, user, &json!({})).await
    }

    /// A report the person approved on the "Send this issue report?" card: filed exactly as
    /// shown, with content-free `meta` (`written_at`, `run_id`, `consent_item`) on its filing
    /// occurrence. An item already filed is not filed again (a second press, or a crash between
    /// filing and removing it). When the error text matches an existing report, the approved text
    /// is kept there as a comment, not only the note that it was filed again.
    pub async fn submit_sent(
        &self,
        args: &WriteArgs,
        sid: &str,
        user: &str,
        meta: &Value,
    ) -> Result<Option<Value>> {
        let item = meta["consent_item"].as_str().unwrap_or("");
        if !item.is_empty() && self.filed_item(item).await? {
            return Ok(Some(json!({"created": false, "already_sent": true})));
        }
        self.submit_with(args, sid, user, meta).await
    }

    /// Adds `note` to the entry `user` filed as `item`, as a comment; the same note twice is kept
    /// once. `false` when they filed no such report.
    pub async fn note_sent(&self, item: &str, note: &str, user: &str) -> Result<bool> {
        let Some(entry) = sqlx::query_scalar::<_, i64>(
            "SELECT entry_id FROM occurrences WHERE json_extract(meta,'$.consent_item')=? AND created_by=? LIMIT 1",
        )
        .bind(item)
        .bind(user)
        .fetch_optional(&self.pool)
        .await?
        else {
            return Ok(false);
        };
        // The label keeps a note from reading as one of the app's own, which the daily limit skips.
        let note = format!("Reporter's note: {}", note.trim());
        let kept = sqlx::query_scalar::<_, i64>(
            "SELECT 1 FROM comments WHERE entry_id=? AND created_by=? AND body=? LIMIT 1",
        )
        .bind(entry)
        .bind(user)
        .bind(&note)
        .fetch_optional(&self.pool)
        .await?;
        if kept.is_none() {
            self.comment(entry, &note, user).await?;
        }
        Ok(true)
    }

    /// Whether waiting report `item` was already filed.
    pub async fn filed_item(&self, item: &str) -> Result<bool> {
        Ok(sqlx::query_scalar::<_, i64>(
            "SELECT 1 FROM occurrences WHERE json_extract(meta,'$.consent_item')=? LIMIT 1",
        )
        .bind(item)
        .fetch_optional(&self.pool)
        .await?
        .is_some())
    }

    /// How many reports `user` wrote or sent since `since` (unix seconds), one per `issue_write`
    /// or Send: a new entry, an added occurrence, or a comment. Rows the app writes itself are not
    /// counted: detected entries ("Detected by the app in …") and their occurrences (they carry
    /// a run in `meta`), a fixed entry's "Came back" note, and the approved text a matched Send
    /// keeps as a comment (its occurrence already counts that Send). A new entry's own filing
    /// occurrence is part of the entry.
    pub async fn writes_since(&self, user: &str, since: i64) -> Result<i64> {
        Ok(sqlx::query_scalar::<_, i64>(
            "SELECT (SELECT COUNT(*) FROM entries WHERE created_by=?1 AND created_at>=?2
                        AND body NOT LIKE 'Detected by the app in %')
                  + (SELECT COUNT(*) FROM comments WHERE created_by=?1 AND created_at>=?2
                        AND body NOT LIKE 'Came back. It was %'
                        AND body NOT LIKE 'Sent again by its reporter:%')
                  + (SELECT COUNT(*) FROM occurrences WHERE created_by=?1 AND created_at>=?2
                        AND note<>'Filed'
                        AND (meta='{}' OR json_extract(meta,'$.consent_item') IS NOT NULL))",
        )
        .bind(user)
        .bind(since)
        .fetch_one(&self.pool)
        .await?)
    }

    /// Reports guests of `agent` filed since `since`: filings whose occurrence `meta` names the
    /// agent as `visitor_agent` (the consent card's Send and the Report an issue button set it
    /// for a guest), so one agent's throwaway guests share one daily limit.
    pub async fn visitor_filings_since(&self, agent: &str, since: i64) -> Result<i64> {
        Ok(sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM occurrences WHERE created_at>=?2
                AND json_extract(meta,'$.visitor_agent')=?1",
        )
        .bind(agent)
        .bind(since)
        .fetch_one(&self.pool)
        .await?)
    }

    async fn submit_with(
        &self,
        args: &WriteArgs,
        sid: &str,
        user: &str,
        meta: &Value,
    ) -> Result<Option<Value>> {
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
        // failure, so it becomes an occurrence there and no second row is filed. A match
        // against a fixed row files a row of its own that names it ("looks like #N, resolved
        // by <commit>"), so a report after a fix is read as new evidence, never folded into
        // the closed work (docs/issue-reporting.md, "When a report matches a fixed entry").
        // A filer who disagrees with a live match passes confirm_new, which files a separate
        // row linked to it.
        let by_signature = |statuses: &[&str]| {
            matches.iter().find(|hit| {
                hit["matched_on"] == "error_signature"
                    && statuses.contains(&hit["status"].as_str().unwrap_or(""))
            })
        };
        let live_hit = by_signature(&["open", "in_progress", "needs_review"]);
        let fixed_hit = live_hit
            .is_none()
            .then(|| by_signature(&["resolved", "unverified"]))
            .flatten();
        let signature_hit = live_hit.or(fixed_hit);
        let mut looks_like = Value::Null;
        let mut body = body.to_owned();
        if let Some(hit) = fixed_hit {
            let target = hit["entry"].as_i64().unwrap_or_default();
            let commit: String =
                sqlx::query_scalar("SELECT resolution_commit FROM entries WHERE id=?")
                    .bind(target)
                    .fetch_optional(&self.pool)
                    .await?
                    .unwrap_or_default();
            let by = if commit.is_empty() {
                String::new()
            } else {
                format!(", resolved by {commit}")
            };
            body = format!("{body}\n\nLooks like #{target}{by}.")
                .trim()
                .to_owned();
            looks_like = json!({"entry": target, "resolution_commit": commit});
        }
        let body = body.as_str();
        // Every write of one filing is one transaction, so a stop part-way leaves nothing behind
        // and a sent report's retry either finds it filed or files it whole (never twice).
        let meta = if meta.is_object() {
            meta.clone()
        } else {
            json!({})
        };
        let item = meta["consent_item"]
            .as_str()
            .filter(|item| !item.is_empty());
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        if let Some(item) = item {
            if filed_in(&mut tx, item).await? {
                return Ok(Some(json!({"created": false, "already_sent": true})));
            }
        }
        let now = unix_now();
        if args.confirm_new != Some(true) {
            if let Some(hit) = live_hit {
                let entry = hit["entry"].as_i64().unwrap_or_default();
                let came_back = reopen(&mut tx, entry, user, now).await?;
                let occurrence = insert_occurrence(
                    &mut tx,
                    entry,
                    "Filed again with the same error signature",
                    signature,
                    &meta,
                    sid,
                    user,
                    now,
                )
                .await?;
                if item.is_some() {
                    // The person approved this text; it may be all an administrator ever sees.
                    let approved =
                        format!("Sent again by its reporter:\n{title}\n{body}\n{detail}");
                    sqlx::query(
                        "INSERT INTO comments(entry_id,body,created_by,created_at) VALUES(?,?,?,?)",
                    )
                    .bind(entry)
                    .bind(approved.trim())
                    .bind(user)
                    .bind(now)
                    .execute(&mut *tx)
                    .await?;
                }
                tx.commit().await?;
                return Ok(Some(json!({
                    "created": false, "entry": entry, "came_back": came_back,
                    "occurrence": occurrence,
                    "matched_on": "error_signature", "matched": hit.clone(),
                })));
            }
        }
        let inserted = sqlx::query(
            "INSERT INTO entries(feature_id,kind,status,priority,title,body,detail,
                 error_signature,created_by,created_at,updated_at)
             VALUES(?,?,'open',?,?,?,?,?,?,?,?)",
        )
        .bind(feature_id)
        .bind(kind)
        .bind(args.priority.as_deref().unwrap_or("normal").trim())
        .bind(title)
        .bind(body)
        .bind(detail)
        .bind(signature)
        .bind(user)
        .bind(now)
        .bind(now)
        .execute(&mut *tx)
        .await?;
        let entry = inserted.last_insert_rowid();
        // The filing session is the first occurrence, so the chat's Issues panel lists it.
        insert_occurrence(&mut tx, entry, "Filed", signature, &meta, sid, user, now).await?;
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
            .execute(&mut *tx)
            .await?;
            related.push(json!({
                "entry": target, "title": hit["title"].clone(), "status": status,
                "kind": kind, "score": score, "matched_on": hit["matched_on"].clone(),
            }));
        }
        if let Some(hit) = signature_hit {
            let link = if fixed_hit.is_some() {
                "regards"
            } else {
                "suggested"
            };
            let target = hit["entry"].as_i64().unwrap_or_default();
            sqlx::query(
                "INSERT INTO links(entry_id,related_id,kind,score,created_by,created_at)
                 VALUES(?,?,?,1.0,?,?) ON CONFLICT(entry_id,related_id) DO NOTHING",
            )
            .bind(entry)
            .bind(target)
            .bind(link)
            .bind(user)
            .bind(now)
            .execute(&mut *tx)
            .await?;
            related.push(json!({
                "entry": target, "title": hit["title"].clone(),
                "status": hit["status"].clone(), "kind": link,
                "score": 1.0, "matched_on": "error_signature",
            }));
        }
        tx.commit().await?;
        Ok(Some(json!({
            "created": true, "entry": entry, "feature": feature, "kind": kind,
            "related": related, "similar_features": similar, "looks_like": looks_like,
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
        self.sweep_lapsed(unix_now()).await?;
        let status = args.status.as_deref().unwrap_or("all").trim();
        let limit = i64::try_from(args.limit.unwrap_or(DEFAULT_LIST_LIMIT).min(LIST_LIMIT))
            .unwrap_or(DEFAULT_LIST_LIMIT as i64);
        let mut builder = QueryBuilder::new(
            "SELECT e.id,e.title,e.kind,e.status,e.priority,e.error_signature,
                 e.created_at,e.updated_at,f.name AS feature,
                 (SELECT COALESCE(SUM(o.hits),0) FROM occurrences o WHERE o.entry_id=e.id)
                     AS occurrences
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
            for word in query.split_whitespace().take(SEARCH_WORDS) {
                let word = word
                    .replace('\\', "\\\\")
                    .replace('%', "\\%")
                    .replace('_', "\\_");
                builder
                    .push(
                        " AND (e.title||'\n'||e.body||'\n'||e.detail||'\n'||e.error_signature) LIKE ",
                    )
                    .push_bind(format!("%{word}%"))
                    .push(" ESCAPE '\\'");
            }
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
        self.sweep_lapsed(unix_now()).await?;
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
            "SELECT id,session_id,note,error_signature,created_by,created_at,meta,hits FROM occurrences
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
                "hits": row.get::<i64, _>("hits"),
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
        let proposers = self.proposers(entry).await?;
        let attempts = self.recent_attempts(entry).await?;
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
            "attempts": attempts,
            "occurrences": occurrences,
            "comments": comments,
            "links": links,
            "proposers": proposers,
        })))
    }

    /// `entry`'s occurrences grouped by [`cause_key`], most frequent first, each with its
    /// count, first and last time, one example note and its `resolve_cause` verdict. A
    /// settled cause seen again afterwards reports `since_resolution`; when it was resolved
    /// also `came_back: true`: the fix did not cover it. The filing occurrence is left out.
    async fn causes(&self, entry: i64, occurrences: &[Value]) -> Result<Vec<Value>> {
        let verdicts: HashMap<String, (String, String, String, i64)> = sqlx::query(
            "SELECT cause,status,commit_ref,note,created_at FROM cause_resolutions
             WHERE entry_id=? ORDER BY created_at",
        )
        .bind(entry)
        .fetch_all(&self.pool)
        .await?
        .iter()
        .map(|row| {
            (
                cause_key(&row.get::<String, _>("cause")),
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
            let hits = item["hits"].as_i64().unwrap_or(1);
            let after = verdicts
                .get(&key)
                .map_or(0, |v| if at > v.3 { hits } else { 0 });
            match groups.iter_mut().find(|group| group.0 == key) {
                Some(group) => {
                    group.1 += hits;
                    group.2 = group.2.min(at);
                    group.3 = group.3.max(at);
                    group.5 += after;
                }
                None => groups.push((key, hits, at, at, clip(note, 300), after)),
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
                    "came_back": after > 0 && verdict.is_some_and(|v| v.0 == "resolved"),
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

    /// Claim `entries` for `user` and task `task`: one work attempt each with the default lease.
    pub async fn claim(&self, entries: &[i64], task: &str, user: &str) -> Result<Value> {
        let args = ManageArgs {
            action: "claim".to_owned(),
            entries: Some(entries.to_vec()),
            broker_id: Some(task.to_owned()),
            ..ManageArgs::default()
        };
        self.claim_attempts(&args, user).await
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
                 resolved_at=?,updated_at=? WHERE id=? AND status IN ('open','in_progress','needs_review','unverified')",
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
                skip_reasons.push(
                    json!({"entry": entry, "reason": self.resolve_skip_reason(*entry).await?}),
                );
            }
        }
        // System resolutions (a release that fixed it, a detected cause that works again) end
        // any attempt still open on the entry too.
        self.end_attempts_on(&resolved, "finished", &format!("entry {status}"))
            .await?;
        Ok(json!({
            "action": "resolve",
            "status": status,
            "resolved": resolved,
            "skipped": skipped,
            "skip_reasons": skip_reasons,
        }))
    }

    /// Resolve the live entries the app itself filed ([`Self::file_detected`]) whose key starts with
    /// `place`, because what it detected there works again; `note` says how it knows.
    pub async fn settle_detected(&self, place: &str, note: &str) -> Result<()> {
        let entries: Vec<i64> = sqlx::query_scalar(
            "SELECT id FROM entries WHERE substr(error_signature,1,length(?1))=?1
             AND body LIKE 'Detected by the app in %'
             AND status IN ('open','in_progress','needs_review','unverified')",
        )
        .bind(place)
        .fetch_all(&self.pool)
        .await?;
        if !entries.is_empty() {
            self.resolve(&entries, "resolved", "", note).await?;
        }
        Ok(())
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
                "already {status}; resolve takes open, in_progress, needs_review or unverified entries, so its note was not stored"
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
        self.move_proposers(entry, into).await?;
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
        if !["open", "in_progress", "needs_review"].contains(&status.as_str()) && rewords {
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
                 WHERE id=? AND status IN ('open','in_progress','needs_review','deferred')",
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
                     resolved_at=0,updated_at=? WHERE id=? AND status IN ('open','in_progress','needs_review')",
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
            "claim" => self.claim_attempts(args, user).await,
            "touch" | "release" | "set_lease" => self.attempt_action(args).await,
            "resolve" => {
                let refused = self.resolve_guard(args).await?;
                if !refused.is_empty() {
                    return Ok(json!({"action": "resolve", "resolved": [], "refused": refused}));
                }
                let status = args.status.as_deref().map(str::trim).unwrap_or("resolved");
                let commit = args.commit.as_deref().unwrap_or("");
                let note = args.note.as_deref().unwrap_or("");
                let reason = match args.reason.as_deref().map(str::trim) {
                    Some(why) if args.force == Some(true) => {
                        format!("resolved over it by {user}: {why}")
                    }
                    _ => format!("resolved {status} by {user}"),
                };
                self.end_attempts_on(entries, "finished", &reason).await?;
                self.resolve(entries, status, commit, note).await
            }
            "merge" => {
                let entry = args.entry.unwrap_or_default();
                let answer = self
                    .merge(entry, args.into.unwrap_or_default(), user)
                    .await?;
                // Only a merge that happened ends the attempt; a refused one leaves it running.
                if answer["merged"] == true {
                    self.end_attempts_on(&[entry], "released", "merged as a duplicate")
                        .await?;
                }
                Ok(answer)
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
                self.end_attempts_on(entries, "released", &format!("status set by {user}"))
                    .await?;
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
            "clear_tool_text" => {
                self.clear_tool_text(entries, args.older_than, args.confirm == Some(true))
                    .await
            }
            other => Err(anyhow::anyhow!("Unknown issue_manage action {other}")),
        }
    }

    /// Replace tool output text kept by older intake rules in the app-filed `entries` (their
    /// detail and the occurrence notes the app wrote) with [`TOOL_TEXT_REMOVED`]. Without
    /// `confirm` it changes nothing and returns what it would clear and leave, counts only.
    /// Entries a person or agent filed are refused, and so is their text on an app entry: an
    /// occurrence added with `issue_write` (empty `meta`, or a sent report's `consent_item`) is
    /// left alone and counted in `left_alone`, the same rule as [`Self::writes_since`]. With
    /// `older_than` (at most [`META_SINCE`]), notes without pointers written before it are
    /// cleared too and counted in `older`: those predate pointers, so their empty `meta` says
    /// nothing about who wrote them. Nothing is deleted; occurrences keep their pointers and
    /// hit counts, and causes derived from the cleared notes merge into one.
    pub async fn clear_tool_text(
        &self,
        entries: &[i64],
        older_than: Option<i64>,
        confirm: bool,
    ) -> Result<Value> {
        // 0 matches no note: without `older_than` only the app's own notes are cleared.
        let older = older_than.unwrap_or(0).clamp(0, META_SINCE);
        // Only the confirmed run writes; the dry run reads without taking the write lock.
        let mut tx = if confirm {
            self.pool.begin_with("BEGIN IMMEDIATE").await?
        } else {
            self.pool.begin().await?
        };
        let mut found = Vec::new();
        let mut refused = Vec::new();
        for &entry in entries {
            let app_filed: Option<bool> = sqlx::query_scalar(
                "SELECT body LIKE 'Detected by the app in %' FROM entries WHERE id=?",
            )
            .bind(entry)
            .fetch_optional(&mut *tx)
            .await?;
            if app_filed != Some(true) {
                refused.push(entry);
                continue;
            }
            let detail: bool =
                sqlx::query_scalar("SELECT detail<>'' AND detail<>? FROM entries WHERE id=?")
                    .bind(TOOL_TEXT_REMOVED)
                    .bind(entry)
                    .fetch_one(&mut *tx)
                    .await?;
            let (notes, old, left_alone): (i64, i64, i64) = sqlx::query_as(
                "SELECT COALESCE(SUM((meta<>'{}' AND json_extract(meta,'$.consent_item') IS NULL)),0), COALESCE(SUM((meta='{}' AND created_at<?3)),0),
                     COALESCE(SUM(NOT (meta<>'{}' AND json_extract(meta,'$.consent_item') IS NULL) AND NOT (meta='{}' AND created_at<?3)),0)
                 FROM occurrences WHERE entry_id=?1 AND note<>'' AND note<>?2",
            )
            .bind(entry)
            .bind(TOOL_TEXT_REMOVED)
            .bind(older)
            .fetch_one(&mut *tx)
            .await?;
            found.push(json!({
                "entry": entry, "detail": detail, "notes": notes, "older": old,
                "left_alone": left_alone,
            }));
        }
        if !refused.is_empty() {
            return Err(anyhow::anyhow!(
                "Not filed by the app, so left alone: {refused:?}. Clear only entries the app \
                 filed itself."
            ));
        }
        if confirm {
            for &entry in entries {
                sqlx::query("UPDATE entries SET detail=? WHERE id=? AND detail<>''")
                    .bind(TOOL_TEXT_REMOVED)
                    .bind(entry)
                    .execute(&mut *tx)
                    .await?;
                // Only the app's own notes, and with `older_than` those older than pointers:
                // a note a person or agent added since stays as written.
                sqlx::query(
                    "UPDATE occurrences SET note=?2 WHERE entry_id=?1 AND note<>''
                     AND ((meta<>'{}' AND json_extract(meta,'$.consent_item') IS NULL) OR (meta='{}' AND created_at<?3))",
                )
                .bind(entry)
                .bind(TOOL_TEXT_REMOVED)
                .bind(older)
                .execute(&mut *tx)
                .await?;
            }
            tx.commit().await?;
        }
        Ok(json!({"cleared": confirm, "entries": found}))
    }

    /// Every entry with its feature, occurrence and comment counts, latest activity first
    /// (at most [`TABLE_LIMIT`]), for the tracker page; the page sorts and filters them.
    pub async fn table(&self) -> Result<Value> {
        self.sweep_lapsed(unix_now()).await?;
        let rows = sqlx::query(
            "SELECT e.id,e.kind,e.status,e.priority,e.title,e.error_signature,e.merged_into,
                 e.claimed_by,e.claimed_task,e.resolution_commit,e.created_by,e.created_at,
                 e.updated_at,e.resolved_at,f.name AS feature,
                 (SELECT COALESCE(SUM(o.hits),0) FROM occurrences o WHERE o.entry_id=e.id)
                     AS occurrences,
                 (SELECT COUNT(*) FROM comments c WHERE c.entry_id=e.id) AS comments,
                 a.id AS attempt,a.worker,a.lease_expires_at
             FROM entries e JOIN features f ON f.id=e.feature_id
             LEFT JOIN work_attempts a ON a.entry_id=e.id AND a.state='active'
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
                    // The live work attempt, when one holds the entry (the page's badge).
                    "work": row.get::<Option<i64>, _>("attempt").map(|attempt| json!({
                        "attempt": attempt,
                        "worker": row.get::<Option<String>, _>("worker"),
                        "lease_expires_at": row.get::<Option<i64>, _>("lease_expires_at"),
                    })),
                })
            })
            .collect();
        Ok(json!({"entries": entries, "limit": TABLE_LIMIT}))
    }

    /// The unsolved entries about one docs page each (signature `docs-page:docs/PAGE.md`, a plain path: the broker
    /// refuses the whole list for one odd page), newest
    /// first: `entry`, `page`, the claiming `task` ("" when none) and the start of the text.
    pub async fn docs_page_issues(&self) -> Result<Value> {
        let rows = sqlx::query(
            "SELECT id,substr(error_signature,11) AS page,claimed_task,substr(body,1,400) AS detail
             FROM entries WHERE error_signature GLOB 'docs-page:docs/*.md'
                 AND substr(error_signature,11) NOT GLOB '*[^A-Za-z0-9_./*-]*'
                 AND error_signature NOT GLOB '*/.*' AND error_signature NOT GLOB '*//*'
                 AND status IN ('open','in_progress','needs_review','unverified')
             ORDER BY id DESC LIMIT 500",
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .iter()
            .map(|row| {
                json!({
                    "entry": row.get::<i64, _>("id"),
                    "page": row.get::<String, _>("page"),
                    "task": row.get::<String, _>("claimed_task"),
                    "detail": row.get::<String, _>("detail"),
                })
            })
            .collect())
    }

    /// File `found`, a problem the app detected in session `sid`. Its key is `place` plus the
    /// cause derived from `cause`, and the entry with that key takes it: a live or parked one
    /// counts it, a fixed one comes back open with a comment naming the old fix, and one
    /// closed as won't fix, or whose cause is `expected`, only counts it. Without an entry it
    /// opens one at once, or, below its [`Open`] line, is remembered as a sighting until it
    /// passes. Returns `entry` (null below the
    /// line), `created` and `came_back`. Everything runs in one `BEGIN IMMEDIATE`
    /// transaction, so concurrent filings of one key share a single entry.
    pub async fn file_detected(
        &self,
        found: &Detected<'_>,
        sid: &str,
        user: &str,
    ) -> Result<Value> {
        let place = found.place.trim();
        let cause = cause_key(found.cause);
        let key = if found.cause.trim().is_empty() {
            clip(place, SIGNATURE_LIMIT)
        } else {
            clip(&format!("{place}: {cause}"), SIGNATURE_LIMIT)
        };
        let evidence = clip(found.evidence.trim(), NOTE_LIMIT);
        let now = unix_now();
        let seen = Seen {
            note: &evidence,
            signature: &key,
            meta: found.meta,
            sid,
            user,
            now,
        };
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        if let Some((entry, status)) =
            keyed_entry(&mut tx, &key, place, &cause_key(&evidence)).await?
        {
            let only_count =
                status == "wontfix" || is_expected(&mut tx, entry, &cause_key(&evidence)).await?;
            let came_back = !only_count && reopen(&mut tx, entry, user, now).await?;
            count_occurrence(&mut tx, entry, &seen).await?;
            if !only_count {
                sqlx::query("UPDATE entries SET updated_at=? WHERE id=?")
                    .bind(now)
                    .bind(entry)
                    .execute(&mut *tx)
                    .await?;
            }
            tx.commit().await?;
            return Ok(json!({"entry": entry, "created": false, "came_back": came_back}));
        }
        let mut hits = 1;
        let mut before = String::new();
        if let Open::After {
            hits: need,
            chats,
            days,
        } = found.open
        {
            let sessions;
            let sighted = if found.sighting.is_empty() {
                key.clone()
            } else {
                format!(
                    "{}#{}",
                    clip(&key, SIGNATURE_LIMIT - 12),
                    clip(found.sighting, 11)
                )
            };
            (hits, sessions) = sight(&mut tx, &sighted, sid, now / 86_400, days).await?;
            if hits < need || sessions < chats {
                tx.commit().await?;
                return Ok(json!({"entry": null, "created": false, "came_back": false}));
            }
            before = if found.open == Open::ACROSS_CHATS {
                format!(
                    ". Refused the same way in {sessions} different chats within a day before this \
                     entry opened: the refusal says what to do, so the tool's description or hints \
                     are the likely cause"
                )
            } else {
                format!(". Seen {hits} times in {sessions} chats before this entry opened")
            };
            sqlx::query("DELETE FROM sightings WHERE signature=? OR signature=?")
                .bind(&key)
                .bind(&sighted)
                .execute(&mut *tx)
                .await?;
        }
        // At most DAILY_DETECTED new detected entries a day; past that the cause is counted on
        // the one overflow entry, which names it, so a burst cannot flood the tracker.
        // Separate caps: high-priority causes (failed runs, uncertain actions) never count
        // against, or fold into, the overflow of the rest.
        let high = found.priority == "high";
        let overflow = if high {
            HIGH_OVERFLOW_KEY
        } else {
            OVERFLOW_KEY
        };
        if key != OVERFLOW_KEY && key != HIGH_OVERFLOW_KEY {
            let made: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM entries WHERE created_at>=?
                     AND body LIKE 'Detected by the app in %'
                     AND error_signature NOT IN (?,?) AND (priority='high')=?",
            )
            .bind(now - now.rem_euclid(86_400))
            .bind(OVERFLOW_KEY)
            .bind(HIGH_OVERFLOW_KEY)
            .bind(high)
            .fetch_one(&mut *tx)
            .await?;
            if made >= DAILY_DETECTED {
                tx.commit().await?;
                let note = clip(&format!("Not opened today: {key}"), NOTE_LIMIT);
                let over = Detected {
                    source: "the issue intake",
                    feature: "Issue Reporting",
                    kind: "friction",
                    priority: found.priority,
                    place: overflow,
                    cause: "",
                    evidence: &note,
                    meta: found.meta,
                    open: Open::AtOnce,
                    sighting: "",
                };
                return Box::pin(self.file_detected(&over, sid, user)).await;
            }
        }
        sqlx::query("INSERT OR IGNORE INTO features(name,created_at,updated_at) VALUES(?,?,?)")
            .bind(found.feature)
            .bind(now)
            .bind(now)
            .execute(&mut *tx)
            .await?;
        let feature_id = sqlx::query_scalar::<_, i64>("SELECT id FROM features WHERE name=?")
            .bind(found.feature)
            .fetch_one(&mut *tx)
            .await?;
        let entry = sqlx::query(
            "INSERT INTO entries(feature_id,kind,status,priority,title,body,detail,
                 error_signature,created_by,created_at,updated_at)
             VALUES(?,?,'open',?,?,?,?,?,?,?,?)",
        )
        .bind(feature_id)
        .bind(found.kind)
        .bind(found.priority)
        .bind(clip(&key, TITLE_LIMIT))
        .bind(format!(
            "Detected by the app in {}: {key}{before}",
            found.source
        ))
        .bind(&evidence)
        .bind(&key)
        .bind(user)
        .bind(now)
        .bind(now)
        .execute(&mut *tx)
        .await?
        .last_insert_rowid();
        add_occurrence(&mut tx, entry, &seen, hits).await?;
        tx.commit().await?;
        Ok(json!({"entry": entry, "created": true, "came_back": false}))
    }

    /// Entries with an occurrence in session `sid`, latest activity first, for the chat's
    /// Issues panel.
    pub async fn session_entries(&self, sid: &str) -> Result<Value> {
        let rows = sqlx::query(
            "SELECT e.id,e.title,e.kind,e.status,e.priority,f.name AS feature,
                 (SELECT COALESCE(SUM(o.hits),0) FROM occurrences o
                     WHERE o.entry_id=e.id AND o.session_id=?)
                     AS here,
                 (SELECT COALESCE(SUM(o.hits),0) FROM occurrences o WHERE o.entry_id=e.id)
                     AS occurrences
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

/// The entry a detected `key` belongs to, with its status: the live or parked one with that
/// signature, else the newest closed one (a duplicate stands for the entry it was finally
/// merged into), else an entry keyed by `place` alone, the older rule, whose `cause` was judged
/// expected, so that verdict still holds.
async fn keyed_entry(
    connection: &mut SqliteConnection,
    key: &str,
    place: &str,
    cause: &str,
) -> Result<Option<(i64, String)>> {
    let own: Option<(i64, String)> = sqlx::query_as(
        "WITH RECURSIVE chain(start,id,status,into_id,depth) AS (
             SELECT id,id,status,merged_into,0 FROM entries WHERE error_signature=?
             UNION ALL
             SELECT c.start,e.id,e.status,e.merged_into,c.depth+1
             FROM chain c JOIN entries e ON e.id=c.into_id
             WHERE c.status='duplicate' AND c.depth<16)
         SELECT id,status FROM chain
         ORDER BY status IN ('open','in_progress','needs_review','deferred') DESC,status='duplicate',
             start DESC,depth DESC LIMIT 1",
    )
    .bind(key)
    .fetch_optional(&mut *connection)
    .await?;
    if own.is_some() || key == place {
        return Ok(own);
    }
    let older: Vec<(i64, String)> =
        sqlx::query_as("SELECT id,status FROM entries WHERE error_signature=? ORDER BY id DESC")
            .bind(place)
            .fetch_all(&mut *connection)
            .await?;
    for (entry, status) in older {
        if is_expected(connection, entry, cause).await? {
            return Ok(Some((entry, status)));
        }
    }
    Ok(None)
}

/// Whether the newest verdict on `cause` of `entry` is `expected`.
async fn is_expected(connection: &mut SqliteConnection, entry: i64, cause: &str) -> Result<bool> {
    let verdicts: Vec<(String, String)> = sqlx::query_as(
        "SELECT cause,status FROM cause_resolutions WHERE entry_id=? ORDER BY created_at DESC",
    )
    .bind(entry)
    .fetch_all(connection)
    .await?;
    Ok(verdicts
        .iter()
        .find(|(stored, _)| cause_key(stored) == cause)
        .is_some_and(|(_, status)| status == "expected"))
}

/// Bring `entry` back when it was closed by a fix (`resolved` or `unverified`): it opens
/// again and a comment keeps what the fix was. `false` when it was not closed that way.
async fn reopen(
    connection: &mut SqliteConnection,
    entry: i64,
    user: &str,
    now: i64,
) -> Result<bool> {
    let fix: Option<(String, String, String)> = sqlx::query_as(
        "SELECT status,resolution_commit,resolution_note FROM entries
         WHERE id=? AND status IN ('resolved','unverified')",
    )
    .bind(entry)
    .fetch_optional(&mut *connection)
    .await?;
    let Some((status, commit, note)) = fix else {
        return Ok(false);
    };
    sqlx::query(
        "UPDATE entries SET status='open',resolution_commit='',resolution_note='',
             resolved_at=0,updated_at=? WHERE id=?",
    )
    .bind(now)
    .bind(entry)
    .execute(&mut *connection)
    .await?;
    sqlx::query("INSERT INTO comments(entry_id,body,created_by,created_at) VALUES(?,?,?,?)")
        .bind(entry)
        .bind(format!("Came back. It was {status} by {commit}: {note}"))
        .bind(user)
        .bind(now)
        .execute(&mut *connection)
        .await?;
    Ok(true)
}

/// Remember one hit of `key` in `sid` on `day` (days since the epoch) that is below the line
/// for an entry, forgetting every hit older than [`OPEN_DAYS`]. Returns the hits of `key` in
/// the window and the chats they came from.
async fn sight(
    connection: &mut SqliteConnection,
    key: &str,
    sid: &str,
    day: i64,
    days: i64,
) -> Result<(i64, i64)> {
    sqlx::query("DELETE FROM sightings WHERE day<=?")
        .bind(day - OPEN_DAYS)
        .execute(&mut *connection)
        .await?;
    sqlx::query(
        "INSERT INTO sightings(signature,session_id,day,hits) VALUES(?,?,?,1)
         ON CONFLICT(signature,session_id,day) DO UPDATE SET hits=hits+1",
    )
    .bind(key)
    .bind(sid)
    .bind(day)
    .execute(&mut *connection)
    .await?;
    // Every rule keeps its sightings for [`OPEN_DAYS`]; a shorter rule counts only its own days.
    Ok(sqlx::query_as(
        "SELECT SUM(hits),COUNT(DISTINCT session_id) FROM sightings WHERE signature=? AND day>?",
    )
    .bind(key)
    .bind(day - days.clamp(1, OPEN_DAYS))
    .fetch_one(connection)
    .await?)
}

/// One detected hit as an occurrence row stores it.
struct Seen<'a> {
    note: &'a str,
    signature: &'a str,
    meta: &'a Value,
    sid: &'a str,
    user: &'a str,
    now: i64,
}

/// Count one more detected hit on `entry`. The first [`FULL_OCCURRENCES`] each keep their own
/// row and pointers; after that, hits of one chat and cause within
/// [`OCCURRENCE_INTERVAL_SECONDS`] add to its newest row, unless that row is older than the
/// cause's verdict, which has to see what came after it.
async fn count_occurrence(
    connection: &mut SqliteConnection,
    entry: i64,
    seen: &Seen<'_>,
) -> Result<()> {
    let stored: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM occurrences WHERE entry_id=?")
        .bind(entry)
        .fetch_one(&mut *connection)
        .await?;
    if stored >= FULL_OCCURRENCES {
        let newest: Option<(i64, String)> = sqlx::query_as(
            "SELECT id,note FROM occurrences
             WHERE entry_id=? AND session_id=? AND created_at>?
               AND created_at>(SELECT COALESCE(MAX(created_at),0) FROM cause_resolutions
                               WHERE entry_id=?)
             ORDER BY id DESC LIMIT 1",
        )
        .bind(entry)
        .bind(seen.sid)
        .bind(seen.now - OCCURRENCE_INTERVAL_SECONDS)
        .bind(entry)
        .fetch_optional(&mut *connection)
        .await?;
        if let Some((row, _)) = newest.filter(|(_, last)| cause_key(last) == cause_key(seen.note)) {
            sqlx::query("UPDATE occurrences SET hits=hits+1 WHERE id=?")
                .bind(row)
                .execute(connection)
                .await?;
            return Ok(());
        }
    }
    add_occurrence(connection, entry, seen, 1).await
}

/// Store one detected occurrence of `entry` standing for `hits` hits.
async fn add_occurrence(
    connection: &mut SqliteConnection,
    entry: i64,
    seen: &Seen<'_>,
    hits: i64,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO occurrences(entry_id,session_id,note,error_signature,created_by,created_at,
             meta,hits) VALUES(?,?,?,?,?,?,?,?)",
    )
    .bind(entry)
    .bind(seen.sid)
    .bind(seen.note)
    .bind(seen.signature)
    .bind(seen.user)
    .bind(seen.now)
    .bind(if seen.meta.is_object() {
        seen.meta.to_string()
    } else {
        "{}".to_owned()
    })
    .bind(hits)
    .execute(connection)
    .await?;
    Ok(())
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

/// Whether waiting report `item` was already filed, read inside the filing's transaction.
async fn filed_in(connection: &mut SqliteConnection, item: &str) -> Result<bool> {
    Ok(sqlx::query_scalar::<_, i64>(
        "SELECT 1 FROM occurrences WHERE json_extract(meta,'$.consent_item')=? LIMIT 1",
    )
    .bind(item)
    .fetch_optional(&mut *connection)
    .await?
    .is_some())
}

/// Insert one occurrence of existing `entry` and touch the entry, inside a filing's transaction.
#[allow(clippy::too_many_arguments)]
async fn insert_occurrence(
    connection: &mut SqliteConnection,
    entry: i64,
    note: &str,
    signature: &str,
    meta: &Value,
    sid: &str,
    user: &str,
    now: i64,
) -> Result<i64> {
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
    .bind(meta.to_string())
    .execute(&mut *connection)
    .await?;
    sqlx::query("UPDATE entries SET updated_at=? WHERE id=?")
        .bind(now)
        .bind(entry)
        .execute(&mut *connection)
        .await?;
    Ok(inserted.last_insert_rowid())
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

pub mod attempts;
pub mod consent;
pub mod proposals;
pub mod system;

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    /// The 21st new detected cause of a day opens nothing of its own: it counts on the one
    /// overflow entry, and a known cause still counts on its own entry.
    #[tokio::test]
    async fn new_detected_entries_stop_at_the_daily_cap() {
        let (_root, issues) = tracker().await;
        let none = json!({});
        let mut first = 0;
        for n in 0..DAILY_DETECTED {
            let place = format!("cap {n}: failed");
            let filed = issues
                .file_detected(&detected(&place, "", &none), "s1", "u")
                .await
                .unwrap();
            assert_eq!(filed["created"], true);
            if n == 0 {
                first = only_entry(&filed);
            }
        }
        let over = issues
            .file_detected(&detected("cap extra: failed", "", &none), "s1", "u")
            .await
            .unwrap();
        let again = issues
            .file_detected(&detected("cap more: failed", "", &none), "s1", "u")
            .await
            .unwrap();
        assert_eq!(only_entry(&over), only_entry(&again));
        let signature: String =
            sqlx::query_scalar("SELECT error_signature FROM entries WHERE id=?")
                .bind(only_entry(&over))
                .fetch_one(&issues.pool)
                .await
                .unwrap();
        assert_eq!(signature, OVERFLOW_KEY);
        let known = issues
            .file_detected(&detected("cap 0: failed", "", &none), "s2", "u")
            .await
            .unwrap();
        assert_eq!(only_entry(&known), first);
        // High priority has its own cap and overflow.
        let mut serious = detected("run failed: model", "", &none);
        serious.priority = "high";
        let filed = issues.file_detected(&serious, "s3", "u").await.unwrap();
        assert_eq!(filed["created"], true);
        assert_ne!(only_entry(&filed), only_entry(&over));
        let places: Vec<String> = (1..DAILY_DETECTED)
            .map(|n| format!("run failed: p{n}"))
            .collect();
        for place in &places {
            serious.place = place;
            assert_eq!(
                issues.file_detected(&serious, "s3", "u").await.unwrap()["created"],
                true
            );
        }
        serious.place = "run failed: one too many";
        let high_over = issues.file_detected(&serious, "s3", "u").await.unwrap();
        let signature: String =
            sqlx::query_scalar("SELECT error_signature FROM entries WHERE id=?")
                .bind(only_entry(&high_over))
                .fetch_one(&issues.pool)
                .await
                .unwrap();
        assert_eq!(signature, HIGH_OVERFLOW_KEY);
    }

    /// Settling closes only the detected entries of its place, and the same cause met later comes back.
    #[tokio::test]
    async fn settling_a_place_resolves_only_its_detected_entries() {
        let (_root, issues) = tracker().await;
        let none = json!({});
        let mine = detected("provider test one: wrong address", "", &none);
        let other = detected("provider test two: wrong address", "", &none);
        let first = issues.file_detected(&mine, "", "system").await.unwrap();
        let second = issues.file_detected(&other, "", "system").await.unwrap();
        issues
            .settle_detected("provider test one: ", "A later test passed")
            .await
            .unwrap();
        let status = |entry: i64| {
            sqlx::query_scalar::<_, String>("SELECT status FROM entries WHERE id=?")
                .bind(entry)
                .fetch_one(&issues.pool)
        };
        assert_eq!(status(only_entry(&first)).await.unwrap(), "resolved");
        assert_ne!(status(only_entry(&second)).await.unwrap(), "resolved");
        let again = issues.file_detected(&mine, "", "system").await.unwrap();
        assert_eq!(only_entry(&again), only_entry(&first));
        assert_eq!(again["came_back"], true);
    }

    async fn tracker() -> (tempfile::TempDir, Issues) {
        let root = tempfile::tempdir().unwrap();
        let issues = Issues::open(root.path()).await.unwrap();
        (root, issues)
    }

    pub(crate) fn submission(kind: &str, title: &str, feature: &str) -> WriteArgs {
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

    /// A detected problem that opens its entry at the first hit; its evidence is its cause.
    fn detected<'a>(place: &'a str, cause: &'a str, meta: &'a Value) -> Detected<'a> {
        Detected {
            source: "a tool result",
            feature: DETECTED_FEATURE,
            kind: "friction",
            priority: "normal",
            place,
            cause,
            evidence: cause,
            meta,
            open: Open::AtOnce,
            sighting: "",
        }
    }

    pub(crate) fn only_entry(value: &Value) -> i64 {
        value["entry"].as_i64().unwrap()
    }

    #[tokio::test]
    /// Guests' filings count per agent across guests, and only their own agent's; members'
    /// filings and older ones don't count.
    async fn visitor_filings_count_per_agent() {
        let (_root, issues) = tracker().await;
        let guest = |n: u32, agent: &str| json!({"written_at": 1_000, "consent_item": format!("{n:032}"), "visitor_agent": agent});
        for (n, agent) in [(1, "a"), (2, "a"), (3, "b")] {
            let args = submission("bug", &format!("Guest report {n}"), "Chat");
            issues
                .submit_sent(&args, "s1", &format!("guest-{n}"), &guest(n, agent))
                .await
                .unwrap();
        }
        let member = json!({"written_at": 1_000, "consent_item": "m".repeat(32)});
        let args = submission("bug", "Member report", "Chat");
        issues
            .submit_sent(&args, "s1", "mia", &member)
            .await
            .unwrap();
        assert_eq!(issues.visitor_filings_since("a", 0).await.unwrap(), 2);
        assert_eq!(issues.visitor_filings_since("b", 0).await.unwrap(), 1);
        assert_eq!(issues.visitor_filings_since("c", 0).await.unwrap(), 0);
        assert_eq!(
            issues.visitor_filings_since("a", i64::MAX).await.unwrap(),
            0
        );
    }

    #[tokio::test]
    /// A note joins only the report its writer filed, once, and counts toward their day.
    async fn a_note_joins_its_own_report_once() {
        let (_root, issues) = tracker().await;
        let args = submission("bug", "Reported run (failed) r1", "Chat");
        let meta = json!({"written_at": 1_000, "run_id": "r1", "consent_item": "report:r1:mia"});
        assert!(!issues
            .note_sent("report:r1:mia", "early", "mia")
            .await
            .unwrap());
        issues.submit_sent(&args, "s1", "mia", &meta).await.unwrap();
        for _ in 0..2 {
            let words = "Came back. It was empty";
            assert!(issues
                .note_sent("report:r1:mia", words, "mia")
                .await
                .unwrap());
        }
        assert!(!issues
            .note_sent("report:r1:mia", "not mine", "leo")
            .await
            .unwrap());
        let notes: Vec<String> = sqlx::query_scalar("SELECT body FROM comments")
            .fetch_all(&issues.pool)
            .await
            .unwrap();
        assert_eq!(notes, ["Reporter's note: Came back. It was empty"]);
        assert_eq!(issues.writes_since("mia", 0).await.unwrap(), 2);
    }

    #[tokio::test]
    /// A report sent from its card is filed once with its content-free meta, even when Send
    /// reaches the tracker twice; a matching error text keeps the approved words as a comment;
    /// each Send counts once toward that person's day and the app's own filings don't.
    async fn a_sent_report_files_once_keeps_its_time_and_counts() {
        let (_root, issues) = tracker().await;
        let mut args = submission("bug", "Upload stops at 99%", "Files");
        args.error_signature = Some("upload stalled at 99".to_owned());
        let meta = json!({"written_at": 1_000, "run_id": "r1", "consent_item": "a".repeat(32)});
        let filed = issues
            .submit_sent(&args, "s1", "mia", &meta)
            .await
            .unwrap()
            .unwrap();
        let entry = only_entry(&filed);
        let again = issues
            .submit_sent(&args, "s1", "mia", &meta)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(again["already_sent"], true);
        let stored: String = sqlx::query_scalar("SELECT meta FROM occurrences WHERE entry_id=?")
            .bind(entry)
            .fetch_one(&issues.pool)
            .await
            .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&stored).unwrap()["written_at"],
            1_000
        );
        assert_eq!(issues.writes_since("mia", 0).await.unwrap(), 1);
        let other = json!({"written_at": 2_000, "run_id": "r2", "consent_item": "b".repeat(32)});
        let matched = issues
            .submit_sent(&args, "s2", "mia", &other)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(only_entry(&matched), entry);
        let comment: String = sqlx::query_scalar("SELECT body FROM comments WHERE entry_id=?")
            .bind(entry)
            .fetch_one(&issues.pool)
            .await
            .unwrap();
        assert!(comment.contains("Upload stops at 99%"));
        // One Send is one report, also when it joins an existing one.
        assert_eq!(issues.writes_since("mia", 0).await.unwrap(), 2);
        // What the app detects in her runs is not hers to count.
        let run = json!({"run_id": "r9"});
        for _ in 0..3 {
            issues
                .file_detected(&detected("tool upload: failed", "", &run), "s3", "mia")
                .await
                .unwrap();
        }
        assert_eq!(issues.writes_since("mia", 0).await.unwrap(), 2);
        assert_eq!(issues.writes_since("ben", 0).await.unwrap(), 0);
    }

    #[test]
    /// What the card shows is what is sent: hidden characters are removed from every field, and a
    /// field left empty counts as missing.
    fn invisible_characters_are_removed() {
        let mut args = submission("bug", "\u{26A0}\u{FE0F} Upload stops", "Files");
        args.evidence = Some("text \u{202E}rev\u{200B}ersed".to_owned());
        args.symptom = Some("\u{200B}\u{2060}".to_owned());
        strip_invisible(&mut args);
        assert_eq!(args.title.as_deref(), Some("\u{26A0} Upload stops"));
        assert_eq!(args.evidence.as_deref(), Some("text reversed"));
        assert_eq!(args.symptom, None);
        // Never-drawn characters outside the common blocks go too.
        let mut hidden = submission("bug", "Upload\u{1D173}\u{1BCA0}\u{2800} stops", "Files");
        strip_invisible(&mut hidden);
        assert_eq!(hidden.title.as_deref(), Some("Upload stops"));
        // Blank space can't hide text: one-line fields join, empty lines shrink to one.
        let mut spaced = submission("bug", "Upload\n\n stops", "Files");
        spaced.evidence = Some(format!("first{}private", "\n \u{200B}\n".repeat(150)));
        strip_invisible(&mut spaced);
        assert_eq!(spaced.title.as_deref(), Some("Upload stops"));
        assert_eq!(spaced.evidence.as_deref(), Some("first\n\nprivate"));
        assert!(check_write(&args).is_some());
        args.symptom = Some("Line one\nline\ttwo".to_owned());
        assert_eq!(check_write(&args), None);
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
                        .file_detected(
                            &detected("race: same key", "x", &json!({})),
                            &format!("s{n}"),
                            "admin",
                        )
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
            .file_detected(&detected(key, "pages 3", &json!({})), "s1", "admin")
            .await
            .unwrap();
        assert_eq!(first["created"], true);
        let again = issues
            .file_detected(&detected(key, "pages 4", &json!({})), "s2", "admin")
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
        // A fixed entry seen again comes back and names the old fix; no second one opens.
        issues
            .resolve(&[only_entry(&first)], "resolved", "abc123", "fixed")
            .await
            .unwrap();
        let later = issues
            .file_detected(&detected(key, "pages 3", &json!({})), "s4", "admin")
            .await
            .unwrap();
        assert_eq!(later["entry"], first["entry"]);
        assert_eq!(later["came_back"], true);
        let entry = issues.get(only_entry(&first)).await.unwrap().unwrap();
        assert_eq!(entry["entry"]["status"], "open");
        assert_eq!(entry["entry"]["resolution_commit"], "");
        let comment = entry["comments"][0]["body"].as_str().unwrap();
        assert!(comment.contains("abc123") && comment.contains("fixed"));
        // One closed as won't fix only counts.
        issues
            .resolve(&[only_entry(&first)], "wontfix", "none", "by design")
            .await
            .unwrap();
        let counted = issues
            .file_detected(&detected(key, "pages 3", &json!({})), "s5", "admin")
            .await
            .unwrap();
        assert_eq!(counted["entry"], first["entry"]);
        assert_eq!(counted["came_back"], false);
        let entry = issues.get(only_entry(&first)).await.unwrap().unwrap();
        assert_eq!(entry["entry"]["status"], "wontfix");
        assert_eq!(entry["occurrences"].as_array().unwrap().len(), 4);
    }

    /// One place with two causes is two entries; a cause judged expected on an entry of the
    /// older, coarser rule keeps counting there.
    #[tokio::test]
    async fn one_entry_is_one_cause() {
        let (_root, issues) = tracker().await;
        let none = json!({});
        let old = issues
            .file_detected(
                &Detected {
                    evidence: "Budget 90 is too big",
                    ..detected("t: refused", "", &none)
                },
                "s1",
                "u",
            )
            .await
            .unwrap();
        issues
            .resolve_cause(
                only_entry(&old),
                "Budget … is too big",
                "expected",
                "",
                "",
                "u",
            )
            .await
            .unwrap();
        let mut entries = Vec::new();
        for cause in [
            "Job 12 is gone",
            "Job 77 is gone",
            "No access",
            "Budget 5 is too big",
        ] {
            let filed = issues
                .file_detected(&detected("t: refused", cause, &none), "s2", "u")
                .await
                .unwrap();
            entries.push(only_entry(&filed));
        }
        assert_eq!(entries[0], entries[1]);
        assert_ne!(entries[0], entries[2]);
        assert_eq!(entries[3], only_entry(&old));
        let read = issues.get(entries[0]).await.unwrap().unwrap();
        assert_eq!(
            read["entry"]["error_signature"],
            "t: refused: Job … is gone"
        );
        let read = issues.get(entries[3]).await.unwrap().unwrap();
        assert_eq!(read["causes"][0]["came_back"], false);
        assert_eq!(read["causes"][0]["count"], 2);
    }

    #[tokio::test]
    async fn a_merged_entry_passes_hits_to_the_end_of_its_chain() {
        let (_root, issues) = tracker().await;
        let none = json!({});
        let mut entries = Vec::new();
        for place in ["a: failed", "b: failed", "c: failed"] {
            let filed = issues
                .file_detected(&detected(place, "", &none), "s1", "u")
                .await
                .unwrap();
            entries.push(only_entry(&filed));
        }
        issues.merge(entries[0], entries[1], "u").await.unwrap();
        issues.merge(entries[1], entries[2], "u").await.unwrap();
        let again = issues
            .file_detected(&detected("a: failed", "", &none), "s2", "u")
            .await
            .unwrap();
        assert_eq!(only_entry(&again), entries[2]);
    }

    /// Below the line a hit opens nothing; the fifth, from the third chat, does and carries
    /// the total. Hits older than the window do not count.
    #[tokio::test]
    async fn a_minor_problem_opens_after_repeats_in_several_chats() {
        let (_root, issues) = tracker().await;
        let none = json!({});
        let minor = Detected {
            open: Open::FRICTION,
            priority: "low",
            ..detected("t: not_found", "No such file", &none)
        };
        for sid in ["s1", "s1", "s1", "s1", "s1", "s2"] {
            let filed = issues.file_detected(&minor, sid, "u").await.unwrap();
            assert_eq!(filed["entry"], Value::Null);
        }
        assert!(issues.table().await.unwrap()["entries"]
            .as_array()
            .unwrap()
            .is_empty());
        sqlx::query("UPDATE sightings SET day=day-7")
            .execute(&issues.pool)
            .await
            .unwrap();
        for sid in ["s1", "s2", "s1", "s2"] {
            let filed = issues.file_detected(&minor, sid, "u").await.unwrap();
            assert_eq!(filed["entry"], Value::Null);
        }
        let filed = issues.file_detected(&minor, "s3", "u").await.unwrap();
        assert_eq!(filed["created"], true);
        let table = issues.table().await.unwrap();
        assert_eq!(table["entries"][0]["occurrences"], 5);
        assert_eq!(table["entries"][0]["priority"], "low");
        let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sightings")
            .fetch_one(&issues.pool)
            .await
            .unwrap();
        assert_eq!(left, 0);
    }

    /// The clearing action counts first and changes nothing; confirmed, it replaces only the
    /// app-filed entry's detail and notes, keeps every occurrence and its hits, and refuses an
    /// entry a person filed.
    #[tokio::test]
    async fn tool_text_is_cleared_only_when_confirmed_and_only_on_app_entries() {
        let (_root, issues) = tracker().await;
        // The app's filings carry pointers, as every real one does.
        let run = json!({"run_id": "r1"});
        let filed = issues
            .file_detected(&detected("t: failed", "TOOL-TEXT-9c1e", &run), "s1", "u")
            .await
            .unwrap();
        let entry = only_entry(&filed);
        issues
            .file_detected(&detected("t: failed", "TOOL-TEXT-9c1e", &run), "s2", "u")
            .await
            .unwrap();
        // A note an agent or person added with issue_write is theirs, not tool text.
        issues
            .occurrence(entry, "Seen again after the upgrade", "", "s3", "admin")
            .await
            .unwrap()
            .unwrap();
        let person = issues
            .submit(
                &submission("bug", "Saving fails", "Settings"),
                "s1",
                "admin",
            )
            .await
            .unwrap()
            .unwrap();
        let clear = |entries: Vec<i64>, confirm: bool| ManageArgs {
            action: "clear_tool_text".to_owned(),
            entries: Some(entries),
            confirm: Some(confirm),
            ..ManageArgs::default()
        };
        assert!(check_manage(&clear(vec![], false)).is_some());
        let dry = issues
            .manage(&clear(vec![entry], false), "admin")
            .await
            .unwrap();
        assert_eq!(dry["cleared"], false);
        assert_eq!(dry["entries"][0]["notes"], 2);
        assert_eq!(dry["entries"][0]["left_alone"], 1);
        let kept = format!("{}", issues.get(entry).await.unwrap().unwrap());
        assert!(kept.contains("TOOL-TEXT-9c1e"), "a dry run changes nothing");
        assert!(issues
            .manage(&clear(vec![entry, only_entry(&person)], true), "admin")
            .await
            .is_err());
        assert!(format!("{}", issues.get(entry).await.unwrap().unwrap()).contains("TOOL-TEXT-9c1e"));
        let done = issues
            .manage(&clear(vec![entry], true), "admin")
            .await
            .unwrap();
        assert_eq!(done["cleared"], true);
        let read = issues.get(entry).await.unwrap().unwrap();
        assert!(!format!("{read}").contains("TOOL-TEXT-9c1e"));
        let notes: Vec<&str> = read["occurrences"]
            .as_array()
            .unwrap()
            .iter()
            .map(|o| o["note"].as_str().unwrap())
            .collect();
        assert_eq!(notes.len(), 3);
        assert_eq!(
            notes
                .iter()
                .filter(|note| **note == TOOL_TEXT_REMOVED)
                .count(),
            2
        );
        assert!(
            notes.contains(&"Seen again after the upgrade"),
            "the confirmed run keeps a note a person or agent wrote"
        );
    }

    /// Notes from before pointers existed have empty `meta` too: `older_than` clears them, and
    /// only them. A note without pointers written since is a person's or agent's and stays,
    /// with or without the argument; a time past [`META_SINCE`] is refused.
    #[tokio::test]
    async fn older_than_clears_notes_from_before_pointers_and_nothing_newer() {
        let (_root, issues) = tracker().await;
        let run = json!({"run_id": "r1"});
        let entry = only_entry(
            &issues
                .file_detected(&detected("t: failed", "TOOL-TEXT-9c1e", &run), "s1", "u")
                .await
                .unwrap(),
        );
        // An old intake note: tool text stored before occurrences carried pointers.
        issues
            .occurrence(entry, "OLD-TOOL-TEXT-4b7a", "", "s2", "admin")
            .await
            .unwrap()
            .unwrap();
        sqlx::query("UPDATE occurrences SET created_at=? WHERE note='OLD-TOOL-TEXT-4b7a'")
            .bind(META_SINCE - 3_600)
            .execute(&issues.pool)
            .await
            .unwrap();
        // A note an agent wrote after pointers existed.
        issues
            .occurrence(entry, "Seen again after the upgrade", "", "s3", "admin")
            .await
            .unwrap()
            .unwrap();
        let clear = |older_than: Option<i64>, confirm: bool| ManageArgs {
            action: "clear_tool_text".to_owned(),
            entries: Some(vec![entry]),
            older_than,
            confirm: Some(confirm),
            ..ManageArgs::default()
        };
        assert!(check_manage(&clear(Some(META_SINCE + 1), false)).is_some());
        assert!(check_manage(&clear(Some(0), false)).is_some());
        assert!(check_manage(&clear(Some(META_SINCE), false)).is_none());
        let notes = |read: &Value| -> Vec<String> {
            read["occurrences"]
                .as_array()
                .unwrap()
                .iter()
                .map(|o| o["note"].as_str().unwrap().to_owned())
                .collect()
        };
        // Without the argument the old note is left alone, like the newer one.
        let plain = issues.manage(&clear(None, false), "admin").await.unwrap();
        assert_eq!(plain["entries"][0]["older"], 0);
        assert_eq!(plain["entries"][0]["left_alone"], 2);
        issues.manage(&clear(None, true), "admin").await.unwrap();
        let read = issues.get(entry).await.unwrap().unwrap();
        assert!(notes(&read).contains(&"OLD-TOOL-TEXT-4b7a".to_owned()));
        assert!(notes(&read).contains(&"Seen again after the upgrade".to_owned()));
        // With it the old note is counted apart and cleared; the newer one still stays.
        let dry = issues
            .manage(&clear(Some(META_SINCE), false), "admin")
            .await
            .unwrap();
        assert_eq!(dry["entries"][0]["older"], 1);
        assert_eq!(dry["entries"][0]["left_alone"], 1);
        issues
            .manage(&clear(Some(META_SINCE), true), "admin")
            .await
            .unwrap();
        let read = issues.get(entry).await.unwrap().unwrap();
        assert!(!format!("{read}").contains("OLD-TOOL-TEXT-4b7a"));
        assert!(
            notes(&read).contains(&"Seen again after the upgrade".to_owned()),
            "a note written since pointers exist is never cleared"
        );
    }

    /// An error opens on its second sighting within seven days, from any chat; a one-off is
    /// only a sighting, and one older than the window does not count.
    #[tokio::test]
    async fn an_error_opens_on_its_second_sighting() {
        let (_root, issues) = tracker().await;
        let none = json!({});
        let error = Detected {
            open: Open::ON_REPEAT,
            ..detected("log ERROR at src/x.rs:1: broken pipe", "", &none)
        };
        let first = issues.file_detected(&error, "s1", "u").await.unwrap();
        assert_eq!(first["entry"], Value::Null);
        sqlx::query("UPDATE sightings SET day=day-7")
            .execute(&issues.pool)
            .await
            .unwrap();
        let again = issues.file_detected(&error, "s1", "u").await.unwrap();
        assert_eq!(
            again["entry"],
            Value::Null,
            "the old sighting is out of the window"
        );
        let opened = issues.file_detected(&error, "s1", "u").await.unwrap();
        assert_eq!(opened["created"], true);
    }

    /// A log error keyed by file and field names: after a release moves its line it is still
    /// one entry, while two different errors of one file in one release (two lines) do not
    /// open it together.
    #[tokio::test]
    async fn a_log_error_keeps_its_entry_when_its_line_moves() {
        let (_root, issues) = tracker().await;
        let none = json!({});
        let at = |line: &'static str| Detected {
            open: Open::ON_REPEAT,
            sighting: line,
            ..detected("log ERROR in src/x.rs (path)", "", &none)
        };
        let first = issues.file_detected(&at("10"), "", "system").await.unwrap();
        assert_eq!(first["entry"], Value::Null);
        let other = issues.file_detected(&at("40"), "", "system").await.unwrap();
        assert_eq!(
            other["entry"],
            Value::Null,
            "a different line is a different error"
        );
        let opened = issues.file_detected(&at("10"), "", "system").await.unwrap();
        assert_eq!(opened["created"], true);
        let entry = only_entry(&opened);
        // A later release moved the line: the same key counts on the same entry.
        let moved = issues.file_detected(&at("12"), "", "system").await.unwrap();
        assert_eq!(
            (moved["entry"].as_i64(), moved["created"].clone()),
            (Some(entry), json!(false))
        );
        let entries = issues.table().await.unwrap()["entries"]
            .as_array()
            .unwrap()
            .len();
        assert_eq!(entries, 1);
    }

    /// A refusal opens only when five different chats hit it within a day; repeats in fewer
    /// chats, or chats on an earlier day, open nothing. The entry names the tool's own text
    /// as the likely cause.
    #[tokio::test]
    async fn a_refusal_opens_only_across_five_chats_in_a_day() {
        let (_root, issues) = tracker().await;
        let none = json!({});
        let refused = Detected {
            open: Open::ACROSS_CHATS,
            ..detected("t: invalid_arguments", "Unknown option", &none)
        };
        for sid in ["s1", "s1", "s1", "s2", "s3", "s4"] {
            let filed = issues.file_detected(&refused, sid, "u").await.unwrap();
            assert_eq!(filed["entry"], Value::Null);
        }
        sqlx::query("UPDATE sightings SET day=day-1")
            .execute(&issues.pool)
            .await
            .unwrap();
        let next_day = issues.file_detected(&refused, "s5", "u").await.unwrap();
        assert_eq!(
            next_day["entry"],
            Value::Null,
            "yesterday's chats do not count today"
        );
        for sid in ["s6", "s7", "s8"] {
            let filed = issues.file_detected(&refused, sid, "u").await.unwrap();
            assert_eq!(filed["entry"], Value::Null);
        }
        let opened = issues.file_detected(&refused, "s9", "u").await.unwrap();
        assert_eq!(opened["created"], true);
        let body: String = sqlx::query_scalar("SELECT body FROM entries WHERE id=?")
            .bind(only_entry(&opened))
            .fetch_one(&issues.pool)
            .await
            .unwrap();
        assert!(body.contains("5 different chats"), "{body}");
        assert!(body.contains("description"), "{body}");
    }

    /// Past the first five, one chat's hits within an hour share a row but still count.
    #[tokio::test]
    async fn repeated_occurrences_are_rate_limited_but_counted() {
        let (_root, issues) = tracker().await;
        let none = json!({});
        let found = detected("t: outcome_unknown", "Lost the reply", &none);
        let mut entry = 0;
        for _ in 0..9 {
            entry = only_entry(&issues.file_detected(&found, "s1", "u").await.unwrap());
        }
        issues.file_detected(&found, "s2", "u").await.unwrap();
        let read = issues.get(entry).await.unwrap().unwrap();
        assert_eq!(read["occurrences"].as_array().unwrap().len(), 6);
        assert_eq!(read["causes"][0]["count"], 10);
        assert_eq!(
            issues.table().await.unwrap()["entries"][0]["occurrences"],
            10
        );
        assert_eq!(
            issues.session_entries("s1").await.unwrap()["entries"][0]["here"],
            9
        );
        sqlx::query("UPDATE occurrences SET created_at=created_at-3600")
            .execute(&issues.pool)
            .await
            .unwrap();
        issues.file_detected(&found, "s1", "u").await.unwrap();
        let read = issues.get(entry).await.unwrap().unwrap();
        assert_eq!(read["occurrences"].as_array().unwrap().len(), 7);
    }

    /// A report whose signature matches a fixed entry gets its own entry naming that entry and
    /// its fix; the fixed entry stays resolved. A live match still only counts there.
    #[tokio::test]
    async fn a_submission_with_a_fixed_signature_files_its_own_entry() {
        let (_root, issues) = tracker().await;
        let mut report = submission("bug", "Settings crash on save", "Settings");
        report.error_signature = Some("panic: index out of bounds".to_owned());
        report.priority = Some("high".to_owned());
        assert!(check_write(&report).is_none());
        let filed = issues
            .submit(&report, "s1", "admin")
            .await
            .unwrap()
            .unwrap();
        let entry = only_entry(&filed);
        issues
            .resolve(&[entry], "resolved", "abc123", "fixed")
            .await
            .unwrap();
        let again = issues
            .submit(&report, "s2", "admin")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(again["created"], true);
        let new = only_entry(&again);
        assert_ne!(new, entry);
        assert_eq!(again["looks_like"]["entry"], entry);
        assert_eq!(again["looks_like"]["resolution_commit"], "abc123");
        let old = issues.get(entry).await.unwrap().unwrap();
        assert_eq!(old["entry"]["status"], "resolved");
        let read = issues.get(new).await.unwrap().unwrap();
        assert_eq!(read["entry"]["priority"], "high");
        let body = read["entry"]["body"].as_str().unwrap();
        assert!(
            body.ends_with(&format!("Looks like #{entry}, resolved by abc123.")),
            "{body}"
        );
        // The next report with that signature counts on the live new entry.
        let third = issues
            .submit(&report, "s3", "admin")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            (third["created"].clone(), third["entry"].clone()),
            (json!(false), json!(new))
        );
        report.priority = Some("urgent".to_owned());
        assert!(check_write(&report).is_some());
    }

    #[tokio::test]
    async fn search_matches_every_word_and_the_error_signature() {
        let (_root, issues) = tracker().await;
        let mut report = submission("bug", "Chat scroll jumps at load", "Chat scrolling");
        report.error_signature = Some("E_SCROLL 100%".to_owned());
        issues.submit(&report, "s1", "admin").await.unwrap();
        for (query, found) in [
            ("load scroll", 1),
            ("jumps e_scroll", 1),
            ("100%", 1),
            ("scroll missing", 0),
            ("c_at", 0),
        ] {
            let args = ReadArgs {
                action: "search".to_owned(),
                query: Some(query.to_owned()),
                ..ReadArgs::default()
            };
            assert_eq!(
                issues.search(&args).await.unwrap()["count"],
                found,
                "{query}"
            );
        }
    }

    #[tokio::test]
    async fn the_table_lists_every_entry_and_manage_runs_the_tool_actions() {
        let (_root, issues) = tracker().await;
        let first = issues
            .file_detected(
                &detected("file_search: 3 empty searches in a row", "", &json!({})),
                "s1",
                "admin",
            )
            .await
            .unwrap();
        issues
            .file_detected(
                &detected("build failed", "notice", &json!({})),
                "s1",
                "admin",
            )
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
            ..ManageArgs::default()
        };
        assert_eq!(check_manage(&resolve), None);
        // The Issues page sends an empty commit; only a reason is needed, and a fix needs both.
        let with = |status: &str, note: &str, commit: &str| {
            check_manage(&ManageArgs {
                action: "resolve".to_owned(),
                entries: Some(vec![1]),
                status: Some(status.to_owned()),
                note: Some(note.to_owned()),
                commit: Some(commit.to_owned()),
                ..ManageArgs::default()
            })
        };
        assert_eq!(with("wontfix", "False alarm", ""), None);
        assert!(with("wontfix", " ", "abc")
            .unwrap()
            .contains("needs a note"));
        for status in ["resolved", "unverified"] {
            assert!(with(status, "Fixed", "").unwrap().starts_with("commit "));
        }
        issues.manage(&resolve, "admin").await.unwrap();
        let entry = issues.get(only_entry(&first)).await.unwrap().unwrap();
        assert_eq!(entry["entry"]["priority"], "high");
        assert_eq!(entry["entry"]["status"], "wontfix");
        assert_eq!(entry["entry"]["resolution_commit"], "");
        assert_eq!(entry["entry"]["resolution_note"], "Paging is expected here");
    }

    #[tokio::test]
    /// A reporter's answer names related entries by number only, and an occurrence answers
    /// the same for an entry that exists and one that does not.
    async fn reporter_answers_hold_no_titles_text_or_status() {
        let (_root, issues) = tracker().await;
        let first = issues
            .submit(
                &submission("bug", "Secret title of chat scroll jumps", "Chat scrolling"),
                "s1",
                "admin",
            )
            .await
            .unwrap()
            .unwrap();
        let existing = only_entry(&first);
        let second = issues
            .submit(
                &submission(
                    "bug",
                    "Secret title of chat scroll jumps again",
                    "Chat scrolling",
                ),
                "s2",
                "bob",
            )
            .await
            .unwrap();
        let answer = reporter_answer(second, None).unwrap();
        assert_eq!(answer["related"][0]["entry"], existing);
        let text = answer.to_string();
        for hidden in [
            "Secret",
            "\"title\"",
            "\"status\"",
            "came_back",
            "matched\"",
        ] {
            assert!(!text.contains(hidden), "{hidden} in {text}");
        }
        let found = issues
            .occurrence(existing, "Again.", "", "s3", "bob")
            .await
            .unwrap();
        let missing = issues
            .occurrence(existing + 99, "Again.", "", "s3", "bob")
            .await
            .unwrap();
        assert!(found.is_some() && missing.is_none());
        assert_eq!(
            reporter_answer(found, Some(existing)).unwrap()["note"],
            reporter_answer(None, Some(existing)).unwrap()["note"]
        );
        let shape = |answer: Value| {
            answer
                .as_object()
                .unwrap()
                .keys()
                .cloned()
                .collect::<Vec<_>>()
        };
        assert_eq!(
            shape(reporter_answer(None, Some(existing + 99)).unwrap()),
            shape(reporter_answer(None, Some(existing)).unwrap())
        );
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
        // A claim needs no broker task: a worker without one renews it with touch.
        assert!(check_manage(&ManageArgs {
            action: "claim".to_owned(),
            entries: Some(vec![1]),
            ..ManageArgs::default()
        })
        .is_none());
        assert!(check_manage(&ManageArgs {
            action: "claim".to_owned(),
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
        assert_eq!(
            cause_key("Can't open 'my secret. plan' now"),
            "Can't open … now"
        );
        assert_eq!(cause_key("No match for \"private words"), "No match for …");
        assert_eq!(cause_key("Missing notes.md here"), "Missing … here");
        for text in ["Can't open 'a b' at 12", "read /code/a.rs 12 failed", ""] {
            let key = cause_key(text);
            assert_eq!(cause_key(&key), key);
        }
    }

    #[tokio::test]
    async fn causes_group_occurrences_and_show_a_cause_that_came_back() {
        let (_root, issues) = tracker().await;
        // An entry keyed by its place alone, as before causes joined the key.
        fn coarse<'a>(evidence: &'a str, meta: &'a Value) -> Detected<'a> {
            Detected {
                evidence,
                ..detected("t: x", "", meta)
            }
        }
        let pointers = json!({"tool": "t", "run_id": "r1", "call_id": "c1"});
        let first = issues
            .file_detected(&coarse("job 1a2b not found", &pointers), "s1", "u")
            .await
            .unwrap();
        let entry = only_entry(&first);
        issues
            .file_detected(&coarse("job 9f9f not found", &json!({})), "s2", "u")
            .await
            .unwrap();
        issues
            .file_detected(&coarse("bytes 9000", &json!({})), "s3", "u")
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
            .file_detected(&coarse("job 7777 not found", &json!({})), "s4", "u")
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
        issues
            .resolve(&[entry], "resolved", "abc", "fixed")
            .await
            .unwrap();
        let refile = ManageArgs {
            action: "revise".to_owned(),
            entry: Some(entry),
            feature: Some("Agent behaviour".to_owned()),
            ..ManageArgs::default()
        };
        assert_eq!(
            issues.revise(entry, &refile, "u").await.unwrap()["revised"],
            true
        );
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
        issues
            .resolve(&[entry], "resolved", "abc", "fixed")
            .await
            .unwrap();
        let again = issues
            .resolve(&[entry, 99999], "resolved", "def", "docs only")
            .await
            .unwrap();
        assert_eq!(again["skipped"], json!([entry, 99999]));
        let reasons = again["skip_reasons"].as_array().unwrap();
        assert!(reasons[0]["reason"]
            .as_str()
            .unwrap()
            .contains("already resolved"));
        assert!(reasons[1]["reason"].as_str().unwrap().contains("No entry"));
    }

    #[tokio::test]
    async fn docs_page_issues_lists_only_unsolved_docs_pages() {
        let folder = tempfile::tempdir().unwrap();
        let tracker = Issues::open(folder.path()).await.unwrap();
        let mut entries = Vec::new();
        for (title, signature) in [
            ("Limit is wrong", "docs-page:docs/a.md"),
            ("Old name in use", "docs-page:docs/deep/b.md"),
            ("Something else", "docs-remark:aud-1#1"),
            ("Two pages", "docs-page:docs/a.md and docs/c.md"),
            ("Odd path", "docs-page:docs//d.md"),
        ] {
            let args: WriteArgs = serde_json::from_value(json!({
                "action": "submit", "kind": "bug", "feature": "docs", "title": title,
                "symptom": title, "evidence": "Audit", "error_signature": signature,
            }))
            .unwrap();
            let filed = tracker.submit(&args, "", "admin").await.unwrap().unwrap();
            entries.push(filed["entry"].as_i64().unwrap());
        }
        tracker
            .claim(&entries[..1], "task-a", "admin")
            .await
            .unwrap();
        let found = tracker.docs_page_issues().await.unwrap();
        assert_eq!(found[0]["page"], "docs/deep/b.md");
        assert_eq!(
            (&found[1]["page"], &found[1]["task"]),
            (&json!("docs/a.md"), &json!("task-a"))
        );
        assert!(found[1]["detail"]
            .as_str()
            .unwrap()
            .contains("Limit is wrong"));
        assert_eq!(found.as_array().unwrap().len(), 2);
        tracker
            .resolve(&entries[..1], "resolved", "", "done")
            .await
            .unwrap();
        assert_eq!(
            tracker
                .docs_page_issues()
                .await
                .unwrap()
                .as_array()
                .unwrap()
                .len(),
            1
        );
    }
}
