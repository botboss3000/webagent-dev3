//! System failures nobody files (docs/issue-reporting.md, "System failures"): failed runs,
//! model provider errors, error log lines, HTTP 500 answers, uncertain actions and
//! the host results the app already reads. The failing code calls [`report`], which only
//! queues; one task per process ([`spawn`]) files the queue every few minutes through
//! [`Issues::file_detected`], so filing never blocks or fails the thing that failed.
//!
//! Whose failure it is decides whether it counts ([`counts`]): the system's own and an
//! administrator's always; another account's only while it has Issue Reporting on, asked
//! through the [`Consent`] check at filing time. The account stays in memory only: it never
//! reaches a stored entry, an occurrence or a log line.
use crate::{Detected, Issues};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

/// Distinct keys held between flushes (repeats only count; accounts' keys at most half);
/// new keys past it are dropped.
const QUEUE_LIMIT: usize = 256;
/// Seconds between flushes.
const FLUSH_SECONDS: u64 = 300;
/// Distinct causes filed per flush; the rest wait for the next one.
const FLUSH_LIMIT: usize = 50;
/// Temporary errors of one provider in one clock hour before they are filed.
pub const TEMPORARY_PER_HOUR: u32 = 20;
/// Log targets the log counter leaves out: the intake itself, and the HTTP error line whose
/// request is filed by route instead ([`report_http_500`]).
const UNCOUNTED_TARGETS: [&str; 2] = ["webagent_issue_reporting", "webagent_host_core::error"];

/// Whose failure a report is.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Owner {
    /// The app's own work, with no account involved.
    System,
    /// A signed-in administrator's work.
    Administrator,
    /// Another account's work, on `agent` when known. Held in memory only.
    Account {
        account: String,
        agent: Option<String>,
    },
}

/// Whether `account` has Issue Reporting on, for `agent` when given (else for any agent), as
/// the store reads it. An error counts as off.
pub type Consent = Arc<
    dyn Fn(String, Option<String>) -> Pin<Box<dyn Future<Output = anyhow::Result<bool>> + Send>>
        + Send
        + Sync,
>;

/// One failure to file. `place` and `cause` make its key ([`Detected`]); neither may hold
/// message text, arguments, user names or user file paths.
#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    pub source: &'static str,
    pub feature: &'static str,
    pub kind: &'static str,
    pub priority: &'static str,
    pub place: String,
    pub cause: String,
    pub meta: Value,
    pub owner: Owner,
    /// When a new entry opens: at once, or on repeat ([`crate::Open`]).
    pub open: crate::Open,
    /// Tells apart sightings that share a key (a log error's line); empty for most reports.
    pub sighting: String,
}

static QUEUE: Mutex<VecDeque<(Report, usize)>> = Mutex::new(VecDeque::new());
/// Temporary provider errors per provider: the clock hour and its count.
static TEMPORARY: Mutex<BTreeMap<String, (u64, u32)>> = Mutex::new(BTreeMap::new());

/// What the request being answered noted: its error type and who made it.
#[derive(Default)]
struct RequestNote {
    error_type: Option<String>,
    owner: Option<Owner>,
}

tokio::task_local! {
    /// Set while the intake files, so its own log lines are never counted.
    static FILING: ();
    /// The request being answered, for [`report_http_500`] and its log lines.
    static REQUEST: std::cell::RefCell<RequestNote>;
    /// Whose work this task does, for its log lines ([`with_owner`], [`note_work_owner`]).
    static WORK: std::cell::RefCell<Option<Owner>>;
}

/// The one rule: whether a failure of `owner` counts. The system's and an administrator's
/// always do; an account's only when `consent` answers yes now. An unreadable answer is no.
pub async fn counts(owner: &Owner, consent: &Consent) -> bool {
    match owner {
        Owner::System | Owner::Administrator => true,
        Owner::Account { account, agent } => consent(account.clone(), agent.clone())
            .await
            .unwrap_or(false),
    }
}

/// The owner of `run`'s work: an administrator's run, else its requester on its agent. None
/// when the run names no requester (it cannot be matched, so it is not counted).
pub fn run_owner(run: &Value) -> Option<Owner> {
    if run["task_admin"] == true {
        return Some(Owner::Administrator);
    }
    let account = run["requester_user_id"]
        .as_str()
        .filter(|id| !id.is_empty())?;
    Some(Owner::Account {
        account: account.to_owned(),
        agent: run["agent_id"]
            .as_str()
            .filter(|id| !id.is_empty())
            .map(str::to_owned),
    })
}

/// Run `work` as `owner`'s (none: not yet known): its log lines are counted for that owner.
pub fn with_owner<F: Future>(owner: Option<Owner>, work: F) -> impl Future<Output = F::Output> {
    WORK.scope(std::cell::RefCell::new(owner), work)
}

/// Name the owner of the work running in this [`with_owner`] scope, once it is known (a run
/// step learns whether its user is an administrator); nothing outside one.
pub fn note_work_owner(owner: Option<Owner>) {
    let _ = WORK.try_with(|work| *work.borrow_mut() = owner);
}

/// Run `work` as a system service: its log lines count as the system's.
pub fn system_task<F: Future>(work: F) -> impl Future<Output = F::Output> {
    with_owner(Some(Owner::System), work)
}

/// Run one request's handling; returns its output, the error type noted during it and who
/// made it (none when sign-in noted nobody).
pub async fn with_request<F: Future>(handling: F) -> (F::Output, Option<String>, Option<Owner>) {
    REQUEST
        .scope(
            std::cell::RefCell::new(RequestNote::default()),
            async move {
                let output = handling.await;
                let note = REQUEST.with(|note| std::mem::take(&mut *note.borrow_mut()));
                (output, note.error_type, note.owner)
            },
        )
        .await
}

/// Note the error type of the request being answered; nothing outside [`with_request`].
pub fn note_error_type(error_type: &str) {
    let _ = REQUEST.try_with(|note| note.borrow_mut().error_type = Some(error_type.to_owned()));
}

/// Note who makes the request being answered: a signed-in administrator, or `account`.
pub fn note_account(account: &str, administrator: bool) {
    let owner = if administrator {
        Owner::Administrator
    } else {
        Owner::Account {
            account: account.to_owned(),
            agent: None,
        }
    };
    let _ = REQUEST.try_with(|note| note.borrow_mut().owner = Some(owner));
}

/// Queue `found` for the next flush: a key already queued only counts, so a burst of one
/// cause cannot crowd out others. Never blocks on the tracker and never fails.
pub fn report(found: Report) {
    report_count(found, 1);
}

fn report_count(found: Report, count: usize) {
    let mut queue = QUEUE.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((_, seen)) = queue.iter_mut().find(|(queued, _)| {
        queued.place == found.place
            && queued.cause == found.cause
            && queued.sighting == found.sighting
            && queued.owner == found.owner
    }) {
        *seen = seen.saturating_add(count);
    } else if queue.len() < QUEUE_LIMIT {
        // Accounts' keys take at most half the queue, so failures of many non-consenting
        // accounts (dropped at filing) cannot crowd out the system's and administrators'.
        let accounts = queue
            .iter()
            .filter(|(queued, _)| matches!(queued.owner, Owner::Account { .. }))
            .count();
        if !matches!(found.owner, Owner::Account { .. }) || accounts < QUEUE_LIMIT / 2 {
            queue.push_back((found, count));
        }
    }
}

/// A run of `owner` that ended `failed` in `phase`; `error` is the run's own error line,
/// reduced to its cause key when filed.
pub fn report_failed_run(phase: &str, error: &str, run_id: &str, owner: Owner) {
    report(Report {
        source: "a run that ended failed",
        feature: "Runs",
        kind: "bug",
        priority: "high",
        place: format!(
            "run failed: {}",
            if phase.is_empty() { "unknown" } else { phase }
        ),
        cause: error.to_owned(),
        meta: json!({"run_id": run_id}),
        owner,
        open: crate::Open::AtOnce,
        sighting: String::new(),
    });
}

/// A model provider failure of `kind` (`model_unavailable`, `protocol` or `temporary`) from
/// `provider`. Temporary errors are filed only once their hour passes [`TEMPORARY_PER_HOUR`].
/// `reason` is a fixed phrase that keeps different causes of one kind apart, or empty.
pub fn report_provider(
    provider: &str,
    kind: &str,
    reason: &str,
    run_id: &str,
    now: u64,
    owner: Owner,
) {
    if kind == "temporary" {
        let mut counts = TEMPORARY.lock().unwrap_or_else(PoisonError::into_inner);
        if !over_limit(&mut counts, provider, now / 3_600, TEMPORARY_PER_HOUR) {
            return;
        }
    }
    let provider = if provider.is_empty() {
        "unknown"
    } else {
        provider
    };
    let place = if kind == "temporary" {
        format!("model provider {provider}: temporary errors over {TEMPORARY_PER_HOUR} an hour")
    } else {
        format!("model provider {provider}: {kind}")
    };
    report(Report {
        source: "a model provider call",
        feature: "Models",
        kind: "bug",
        priority: "normal",
        place,
        cause: reason.to_owned(),
        meta: json!({"run_id": run_id}),
        owner,
        open: crate::Open::AtOnce,
        sighting: String::new(),
    });
}

/// Count one event of `key` in `period`; true once, when the period's count passes `limit`.
fn over_limit(
    counts: &mut BTreeMap<String, (u64, u32)>,
    key: &str,
    period: u64,
    limit: u32,
) -> bool {
    let entry = counts.entry(key.to_owned()).or_insert((period, 0));
    if entry.0 != period {
        *entry = (period, 0);
    }
    entry.1 = entry.1.saturating_add(1);
    entry.1 == limit + 1
}

/// A request answered 500: the route template (never the concrete path) and the error type.
/// A request sign-in noted nobody for cannot be matched, so it is not counted.
pub fn report_http_500(method: &str, route: &str, error_type: &str, owner: Option<Owner>) {
    let Some(owner) = owner else {
        return;
    };
    report(Report {
        source: "an HTTP request",
        feature: "HTTP",
        kind: "bug",
        priority: "normal",
        place: format!("HTTP 500 {method} {route}"),
        cause: error_type.to_owned(),
        meta: json!({}),
        owner,
        open: crate::Open::AtOnce,
        sighting: String::new(),
    });
}

/// A user-visible action of `tool` that settled as uncertain.
pub fn report_uncertain_action(tool: &str, action_id: &str, owner: Owner) {
    report(Report {
        source: "an action whose outcome is unknown",
        feature: "Actions",
        kind: "bug",
        priority: "high",
        place: format!("action uncertain: {tool}"),
        cause: String::new(),
        meta: json!({"action_id": action_id}),
        owner,
        open: crate::Open::AtOnce,
        sighting: String::new(),
    });
}

/// A host result the app already reads (dependency scan, nightly tests) that failed.
pub fn report_host(place: &str, cause: &str) {
    report(Report {
        source: "a host check",
        feature: "Host",
        kind: "bug",
        priority: "normal",
        place: place.to_owned(),
        cause: cause.to_owned(),
        meta: json!({}),
        owner: Owner::System,
        open: crate::Open::AtOnce,
        sighting: String::new(),
    });
}

/// The start of an error log line's key: level and file, never its text (which can carry user
/// content) or line (which moves between releases). None for other levels and uncounted targets.
fn log_place(level: tracing::Level, target: &str, file: Option<&str>) -> Option<String> {
    if level != tracing::Level::ERROR
        || UNCOUNTED_TARGETS
            .iter()
            .any(|skip| target == *skip || target.starts_with(&format!("{skip}::")))
    {
        return None;
    }
    Some(format!("log {level} in {}", file.unwrap_or(target)))
}

/// The key of an error log event: its file and the names of its fields, which the code fixes
/// and a release moving the line does not change. The message is formatted text that can hold
/// values, so neither it nor any field value is read.
fn log_key(place: String, fields: &tracing::field::FieldSet) -> String {
    let mut names: Vec<&str> = fields
        .iter()
        .map(|field| field.name())
        .filter(|name| *name != "message")
        .collect();
    names.sort_unstable();
    if names.is_empty() {
        format!("{place} (no fields)")
    } else {
        format!("{place} ({})", names.join(", "))
    }
}

/// The commit the live checkout is at (`V3_CHECKOUT_ROOT`, else `/code`), for an entry's
/// reader to find a logged line; empty when it cannot be read.
fn checkout_commit() -> String {
    let root = PathBuf::from(std::env::var("V3_CHECKOUT_ROOT").unwrap_or_else(|_| "/code".into()));
    let git = root.join(".git");
    let Ok(head) = std::fs::read_to_string(git.join("HEAD")) else {
        return String::new();
    };
    let head = head.trim();
    let Some(reference) = head.strip_prefix("ref: ") else {
        return head.chars().take(40).collect();
    };
    if let Ok(commit) = std::fs::read_to_string(git.join(reference)) {
        return commit.trim().chars().take(40).collect();
    }
    std::fs::read_to_string(git.join("packed-refs"))
        .unwrap_or_default()
        .lines()
        .find_map(|line| {
            line.split_once(' ')
                .filter(|(_, name)| *name == reference)
                .map(|(sha, _)| sha)
        })
        .map(|commit| commit.chars().take(40).collect())
        .unwrap_or_default()
}

/// Whose work the current task does: the request's noted owner, else a [`with_owner`] mark.
/// None (the line is not counted) for unmarked work, the intake's own and an unnoted request.
fn current_owner() -> Option<Owner> {
    if FILING.try_with(|_| ()).is_ok() {
        return None;
    }
    if let Ok(owner) = REQUEST.try_with(|note| note.borrow().owner.clone()) {
        return owner;
    }
    WORK.try_with(|work| work.borrow().clone()).ok().flatten()
}

/// Counts error log lines that pass the process's log filter, for the owner of the work that
/// logged them; lines of unmarked work are not counted.
pub struct LogCounter;

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for LogCounter {
    fn on_event(&self, event: &tracing::Event<'_>, _: tracing_subscriber::layer::Context<'_, S>) {
        let meta = event.metadata();
        let Some(place) = log_place(*meta.level(), meta.target(), meta.file()) else {
            return;
        };
        let Some(owner) = current_owner() else {
            return;
        };
        // Only errors, and only on their second sighting within seven days (the intake rules in
        // docs/issue-reporting.md): a one-off retried error is not filed, a warning never is.
        // The key is the file and the event's field names (`log_key`); the line tells apart
        // two errors of one file within a release, as their sightings, and goes with the
        // occurrence so a reader finds the source line.
        let line = meta.line().unwrap_or(0);
        report(Report {
            source: "the app's log",
            feature: "Logs",
            kind: "bug",
            priority: "normal",
            place: log_key(place, meta.fields()),
            cause: String::new(),
            meta: json!({"target": meta.target(), "file": meta.file(), "line": line}),
            owner,
            open: crate::Open::ON_REPEAT,
            sighting: line.to_string(),
        });
    }
}

/// Start this process's filing task for the tracker under `root`; `consent` answers whether
/// an account's failures count ([`counts`]).
pub fn spawn(root: PathBuf, consent: Consent) {
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(FLUSH_SECONDS)).await;
            FILING.scope((), flush(&root, &consent)).await;
        }
    });
}

/// File what is queued and counts: one filing per key, carrying its count. Each account is
/// asked once per flush; its answer is not kept.
async fn flush(root: &std::path::Path, consent: &Consent) {
    let batch: Vec<(Report, usize)> = QUEUE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .drain(..)
        .collect();
    if batch.is_empty() {
        return;
    }
    let Ok(tracker) = Issues::open(root).await else {
        return;
    };
    let mut answers: HashMap<Owner, bool> = HashMap::new();
    let mut filed = 0;
    let mut rest = Vec::new();
    for (found, count) in batch {
        let counted = match answers.get(&found.owner) {
            Some(counted) => *counted,
            None => {
                let counted = counts(&found.owner, consent).await;
                answers.insert(found.owner.clone(), counted);
                counted
            }
        };
        if !counted {
            continue;
        }
        if filed >= FLUSH_LIMIT {
            rest.push((found, count));
            continue;
        }
        filed += 1;
        let mut evidence = format!("Seen {count} time(s) in {} minutes", FLUSH_SECONDS / 60);
        let mut meta = found.meta.clone();
        if let (Some(file), Some(line)) = (meta["file"].as_str(), meta["line"].as_u64()) {
            // No message text is stored; the commit and line lead to the source line itself.
            let commit = checkout_commit();
            if !commit.is_empty() {
                evidence = format!(
                    "{evidence}. Source line: git show {commit}:{file}, line {line} (if it \
                     does not fit, the release was committed after {commit}: use the next \
                     commit that changed {file})"
                );
                meta["commit"] = json!(commit);
            }
        }
        let detected = Detected {
            source: found.source,
            feature: found.feature,
            kind: found.kind,
            priority: found.priority,
            place: &found.place,
            cause: &found.cause,
            evidence: &evidence,
            meta: &meta,
            open: found.open,
            sighting: &found.sighting,
        };
        // Bookkeeping: a failed filing is dropped, never retried or logged. The account is
        // never passed on: every filing is the system's.
        let _ = tracker.file_detected(&detected, "", "system").await;
    }
    for (found, count) in rest {
        report_count(found, count);
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    /// An account id that appears nowhere else in these tests.
    const OWNER: &str = "acct-7f3e";

    /// The tests that read or drain the process-wide queue take turns.
    static SHARED_QUEUE: Mutex<()> = Mutex::new(());

    fn account(id: &str, agent: Option<&str>) -> Owner {
        Owner::Account {
            account: id.into(),
            agent: agent.map(str::to_owned),
        }
    }

    /// A consent check that answers `on` for account "owner" only, and fails for "broken".
    fn consent(on: Arc<AtomicBool>) -> Consent {
        Arc::new(move |account: String, _agent: Option<String>| {
            let on = on.clone();
            Box::pin(async move {
                if account == "broken" {
                    anyhow::bail!("ability state unreadable");
                }
                Ok(account == OWNER && on.load(Ordering::Relaxed))
            })
        })
    }

    #[tokio::test]
    /// System and administrator failures always count; an account's only while its check
    /// answers yes; an unreadable answer counts as no.
    async fn only_accounts_with_issue_reporting_on_count() {
        let on = Arc::new(AtomicBool::new(true));
        let check = consent(on.clone());
        assert!(counts(&Owner::System, &check).await);
        assert!(counts(&Owner::Administrator, &check).await);
        assert!(counts(&account(OWNER, Some("a")), &check).await);
        assert!(!counts(&account("member", Some("a")), &check).await);
        assert!(!counts(&account("guest", None), &check).await);
        assert!(!counts(&account("broken", None), &check).await);
        on.store(false, Ordering::Relaxed);
        assert!(!counts(&account(OWNER, Some("a")), &check).await);
    }

    #[test]
    /// A run is an administrator's, its requester's on its agent, or unmatched.
    fn a_run_owner_is_its_administrator_or_requester() {
        assert_eq!(
            run_owner(&json!({"task_admin": true, "requester_user_id": "x"})),
            Some(Owner::Administrator)
        );
        assert_eq!(
            run_owner(&json!({"requester_user_id": "u", "agent_id": "a"})),
            Some(account("u", Some("a")))
        );
        assert_eq!(run_owner(&json!({"agent_id": "a"})), None);
    }

    #[tokio::test]
    /// An administrator writing in someone else's chat is not the run's administrator
    /// (`task_admin` false, see the engine's `own_admin_turn`): it counts only through an
    /// agent that administrator owns with Issue Reporting on.
    async fn an_administrator_in_a_members_chat_counts_like_an_owner() {
        let on = Arc::new(AtomicBool::new(true));
        let check = consent(on.clone());
        let theirs = run_owner(&json!({"task_admin": false, "requester_user_id": "admin-2",
            "agent_id": "a"}))
        .unwrap();
        assert!(!counts(&theirs, &check).await);
        let own_agent = run_owner(&json!({"task_admin": false, "requester_user_id": OWNER,
            "agent_id": "a"}))
        .unwrap();
        assert!(counts(&own_agent, &check).await);
        on.store(false, Ordering::Relaxed);
        assert!(!counts(&own_agent, &check).await);
    }

    #[test]
    /// The 21st temporary error of an hour files once; a new hour starts over.
    fn temporary_errors_file_once_past_the_hourly_limit() {
        let mut counts = BTreeMap::new();
        let hour = 3_600 * 100;
        let crossed: Vec<bool> = (0..30)
            .map(|n| over_limit(&mut counts, "p", (hour + n) / 3_600, TEMPORARY_PER_HOUR))
            .collect();
        assert_eq!(crossed.iter().filter(|c| **c).count(), 1);
        assert!(crossed[20]);
        assert!(!over_limit(
            &mut counts,
            "p",
            (hour + 3_600) / 3_600,
            TEMPORARY_PER_HOUR
        ));
        assert!(!over_limit(
            &mut counts,
            "q",
            hour / 3_600,
            TEMPORARY_PER_HOUR
        ));
    }

    #[test]
    /// Only error and warning lines count, keyed by place; the intake's own lines never do.
    fn log_lines_are_keyed_by_level_and_place() {
        use tracing::Level;
        assert_eq!(
            log_place(Level::ERROR, "webagent_engine::run", Some("src/run.rs")).unwrap(),
            "log ERROR in src/run.rs"
        );
        assert!(
            log_place(Level::WARN, "x", None).is_none(),
            "a warning is never filed"
        );
        assert!(log_place(Level::INFO, "x", None).is_none());
        assert!(log_place(Level::ERROR, "webagent_issue_reporting", None).is_none());
        assert!(log_place(Level::ERROR, "webagent_host_core::error", None).is_none());
        assert!(log_place(Level::ERROR, "webagent_host_core::errors", None).is_some());
    }

    fn queued_logs() -> Vec<Report> {
        QUEUE
            .lock()
            .unwrap()
            .iter()
            .filter(|(found, _)| found.feature == "Logs")
            .map(|(found, _)| found.clone())
            .collect()
    }

    #[tokio::test]
    #[allow(clippy::await_holding_lock)]
    /// Lines of unmarked work are not counted; marked work is counted for its owner. Warnings
    /// are never queued; an error is queued to open on repeat, keyed by its call site, with no
    /// text or value from its message or fields.
    async fn log_lines_count_only_for_marked_work() {
        use tracing::instrument::WithSubscriber;
        use tracing_subscriber::layer::SubscriberExt;
        let _turn = SHARED_QUEUE.lock().unwrap_or_else(PoisonError::into_inner);
        QUEUE
            .lock()
            .unwrap()
            .retain(|(found, _)| found.feature != "Logs");
        let subscriber = || tracing_subscriber::registry().with(LogCounter);
        async {
            tracing::error!(target: "webagent_test_site", "unmarked");
        }
        .with_subscriber(subscriber())
        .await;
        assert!(queued_logs().is_empty());
        with_owner(None, async {
            tracing::error!(target: "webagent_test_site", "owner not known yet");
            note_work_owner(Some(account(OWNER, Some("a"))));
            for _ in 0..25 {
                tracing::warn!(target: "webagent_test_site", "routine");
            }
            tracing::error!(target: "webagent_test_site", detail = "VALUE-7f3a", "broken {}", "VALUE-7f3a");
        })
        .with_subscriber(subscriber())
        .await;
        let queued = queued_logs();
        assert!(!queued
            .iter()
            .any(|found| found.place.starts_with("log WARN")));
        let error = queued
            .iter()
            .find(|found| found.place.starts_with("log ERROR in"))
            .expect("the error, keyed by its call site");
        assert!(
            !error.place.contains("broken"),
            "the message is not part of the key"
        );
        assert!(error.place.ends_with(" (detail)"), "{}", error.place);
        assert!(!error.sighting.is_empty());
        assert_eq!(
            (error.priority, error.open),
            ("normal", crate::Open::ON_REPEAT)
        );
        assert_eq!(error.owner, account(OWNER, Some("a")));
        assert!(
            !format!("{queued:?}").contains("VALUE-7f3a"),
            "field values are not kept"
        );
        QUEUE
            .lock()
            .unwrap()
            .retain(|(found, _)| found.feature != "Logs");
    }

    #[tokio::test]
    #[allow(clippy::await_holding_lock)]
    /// A 500 carries the owner sign-in noted; a request with none noted is not counted.
    async fn a_server_error_carries_its_noted_owner() {
        let _turn = SHARED_QUEUE.lock().unwrap_or_else(PoisonError::into_inner);
        let owner_of = |route: &str| {
            QUEUE
                .lock()
                .unwrap()
                .iter()
                .find(|(found, _)| found.place == format!("HTTP 500 GET {route}"))
                .map(|(found, _)| found.owner.clone())
        };
        let ((), error_type, owner) = with_request(async {
            note_error_type("database");
        })
        .await;
        assert_eq!(error_type.as_deref(), Some("database"));
        report_http_500("GET", "/test/nobody", "database", owner);
        assert_eq!(owner_of("/test/nobody"), None);
        let ((), _, owner) = with_request(async { note_account("someone", false) }).await;
        report_http_500("GET", "/test/someone", "database", owner);
        assert_eq!(owner_of("/test/someone"), Some(account("someone", None)));
        let ((), _, owner) = with_request(async { note_account("x", true) }).await;
        report_http_500("GET", "/test/admin", "database", owner);
        assert_eq!(owner_of("/test/admin"), Some(Owner::Administrator));
        QUEUE
            .lock()
            .unwrap()
            .retain(|(found, _)| found.feature != "HTTP");
    }

    #[tokio::test]
    #[allow(clippy::await_holding_lock)]
    /// A flush files the system's and a consenting owner's failures once each, drops the
    /// rest (switched off before filing included), and stores no account id anywhere.
    async fn a_flush_files_counted_reports_without_the_account() {
        let _turn = SHARED_QUEUE.lock().unwrap_or_else(PoisonError::into_inner);
        let root = tempfile::tempdir().unwrap();
        let on = Arc::new(AtomicBool::new(true));
        report_host("flush test: dependency scan failed", "");
        report_host("flush test: dependency scan failed", "");
        report_uncertain_action("flush_owner_tool", "a1", account(OWNER, Some("a")));
        report_uncertain_action("flush_member_tool", "a2", account("member", Some("a")));
        report_uncertain_action("flush_broken_tool", "a3", account("broken", None));
        flush(root.path(), &consent(on.clone())).await;
        // Switched off after the failure, before its filing: not filed.
        report_uncertain_action("flush_late_tool", "a4", account(OWNER, Some("a")));
        on.store(false, Ordering::Relaxed);
        flush(root.path(), &consent(on)).await;
        let issues = Issues::open(root.path()).await.unwrap();
        let signatures: Vec<String> =
            sqlx::query_scalar("SELECT error_signature FROM entries ORDER BY id")
                .fetch_all(&issues.pool)
                .await
                .unwrap();
        assert_eq!(
            signatures,
            [
                "flush test: dependency scan failed",
                "action uncertain: flush_owner_tool"
            ]
        );
        let stored: Vec<String> = sqlx::query_scalar(
            "SELECT COALESCE(title,'')||COALESCE(body,'')||COALESCE(detail,'')
                 ||COALESCE(error_signature,'')||COALESCE(created_by,'') FROM entries
             UNION ALL SELECT session_id||note||error_signature||created_by||meta FROM occurrences",
        )
        .fetch_all(&issues.pool)
        .await
        .unwrap();
        assert!(stored.iter().all(|text| !text.contains(OWNER)));
    }
}
