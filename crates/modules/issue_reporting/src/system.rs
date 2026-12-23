//! System failures nobody files (docs/issue-reporting.md, "System failures"): failed runs,
//! model provider errors, error and warning log lines, HTTP 500 answers, uncertain actions and
//! the host results the app already reads. The failing code calls [`report`], which only
//! queues; one task per process ([`spawn`]) files the queue every few minutes through
//! [`Issues::file_detected`], so filing never blocks or fails the thing that failed.
use crate::{Detected, Issues};
use serde_json::{json, Value};
use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

/// Distinct keys held between flushes (repeats only count); new keys past it are dropped.
const QUEUE_LIMIT: usize = 256;
/// Seconds between flushes.
const FLUSH_SECONDS: u64 = 300;
/// Distinct causes filed per flush; the rest wait for the next one.
const FLUSH_LIMIT: usize = 50;
/// Temporary errors of one provider in one clock hour before they are filed.
pub const TEMPORARY_PER_HOUR: u32 = 20;
/// Warning lines of one call site in one UTC day before it is filed (errors file at once).
pub const WARNINGS_PER_DAY: u32 = 20;
/// Log targets the log counter leaves out: the intake itself, and the HTTP error line whose
/// request is filed by route instead ([`report_http_500`]).
const UNCOUNTED_TARGETS: [&str; 2] = ["webagent_issue_reporting", "webagent_host_core::error"];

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
}

static QUEUE: Mutex<VecDeque<(Report, usize)>> = Mutex::new(VecDeque::new());
/// Temporary provider errors per provider: the clock hour and its count.
static TEMPORARY: Mutex<BTreeMap<String, (u64, u32)>> = Mutex::new(BTreeMap::new());
/// Warning lines per call site: the UTC day and its count.
static WARNINGS: Mutex<BTreeMap<String, (u64, u32)>> = Mutex::new(BTreeMap::new());

/// The live setting that lets failures of every account in (docs/issue-reporting.md,
/// "System failures"). Off until the user decides.
const SETTINGS: &str = "config/system/issue-intake.json";
const SETTINGS_LIMIT: u64 = 4 * 1024;
/// The setting as last read (at start and each flush).
static ALL_ACCOUNTS: AtomicBool = AtomicBool::new(false);

/// What the request being answered noted: its error type and whether a signed-in
/// administrator made it.
#[derive(Default)]
struct RequestNote {
    error_type: Option<String>,
    administrator: bool,
}

tokio::task_local! {
    /// Set while the intake files, so its own log lines are never counted.
    static FILING: ();
    /// The request being answered, for [`report_http_500`].
    static REQUEST: std::cell::RefCell<RequestNote>;
}

/// Whether `all_accounts` is on in the live setting; off when the file is missing or invalid.
fn read_all_accounts() -> bool {
    webagent_configuration::live::json(SETTINGS, SETTINGS_LIMIT, |value| {
        if value["schema_version"] != 1 || !value["all_accounts"].is_boolean() {
            anyhow::bail!(
                "issue-intake.json needs schema_version 1 and all_accounts true or false"
            );
        }
        Ok(())
    })
    .is_ok_and(|value| value["all_accounts"] == true)
}

/// Run one request's handling; returns its output, the error type noted during it and whether
/// an administrator made it.
pub async fn with_request<F: std::future::Future>(
    handling: F,
) -> (F::Output, Option<String>, bool) {
    REQUEST
        .scope(
            std::cell::RefCell::new(RequestNote::default()),
            async move {
                let output = handling.await;
                let note = REQUEST.with(|note| std::mem::take(&mut *note.borrow_mut()));
                (output, note.error_type, note.administrator)
            },
        )
        .await
}

/// Note the error type of the request being answered; nothing outside [`with_request`].
pub fn note_error_type(error_type: &str) {
    let _ = REQUEST.try_with(|note| note.borrow_mut().error_type = Some(error_type.to_owned()));
}

/// Note that a signed-in administrator makes the request being answered.
pub fn note_administrator() {
    let _ = REQUEST.try_with(|note| note.borrow_mut().administrator = true);
}

/// Queue `found` for the next flush: a key already queued only counts, so a burst of one
/// cause cannot crowd out others. Never blocks on the tracker and never fails.
pub fn report(found: Report) {
    report_count(found, 1);
}

fn report_count(found: Report, count: usize) {
    let mut queue = QUEUE.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((_, seen)) = queue
        .iter_mut()
        .find(|(queued, _)| queued.place == found.place && queued.cause == found.cause)
    {
        *seen = seen.saturating_add(count);
    } else if queue.len() < QUEUE_LIMIT {
        queue.push_back((found, count));
    }
}

/// A run of an administrator, or of the system, that ended `failed` in `phase`; `error` is the
/// run's own error line, reduced to its cause key when filed.
pub fn report_failed_run(phase: &str, error: &str, run_id: &str) {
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
    });
}

/// A model provider failure of `kind` (`model_unavailable`, `protocol` or `temporary`) from
/// `provider`. Temporary errors are filed only once their hour passes [`TEMPORARY_PER_HOUR`].
pub fn report_provider(provider: &str, kind: &str, run_id: &str, now: u64) {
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
        cause: String::new(),
        meta: json!({"run_id": run_id}),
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
/// Filed only for a signed-in administrator's request unless every account is let in: whose
/// request it was is known only once sign-in noted it ([`note_administrator`]), so a request
/// without that note, signed in or not, stays out.
pub fn report_http_500(method: &str, route: &str, error_type: &str, administrator: bool) {
    if !administrator && !ALL_ACCOUNTS.load(Ordering::Relaxed) {
        return;
    }
    report(Report {
        source: "an HTTP request",
        feature: "HTTP",
        kind: "bug",
        priority: "normal",
        place: format!("HTTP 500 {method} {route}"),
        cause: error_type.to_owned(),
        meta: json!({}),
    });
}

/// A user-visible action of `tool` that settled as uncertain.
pub fn report_uncertain_action(tool: &str, action_id: &str) {
    report(Report {
        source: "an action whose outcome is unknown",
        feature: "Actions",
        kind: "bug",
        priority: "high",
        place: format!("action uncertain: {tool}"),
        cause: String::new(),
        meta: json!({"action_id": action_id}),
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
    });
}

/// The key of an error or warning log line: level and code location, never its text (which
/// can carry user content). None for other levels and uncounted targets.
fn log_place(
    level: tracing::Level,
    target: &str,
    file: Option<&str>,
    line: Option<u32>,
) -> Option<String> {
    if level > tracing::Level::WARN
        || UNCOUNTED_TARGETS
            .iter()
            .any(|skip| target == *skip || target.starts_with(&format!("{skip}::")))
    {
        return None;
    }
    Some(format!(
        "log {level} at {}:{}",
        file.unwrap_or(target),
        line.unwrap_or(0)
    ))
}

/// Counts error and warning log lines that pass the process's log filter.
pub struct LogCounter;

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for LogCounter {
    fn on_event(&self, event: &tracing::Event<'_>, _: tracing_subscriber::layer::Context<'_, S>) {
        let meta = event.metadata();
        // Whose work a line belongs to cannot be told reliably (runs and spawned tasks carry no
        // account), so log lines count only once every account is let in.
        if !ALL_ACCOUNTS.load(Ordering::Relaxed) || FILING.try_with(|_| ()).is_ok() {
            return;
        }
        let Some(place) = log_place(*meta.level(), meta.target(), meta.file(), meta.line()) else {
            return;
        };
        // An error files at once; a warning call site only past its daily limit, at low priority.
        let priority = if *meta.level() == tracing::Level::ERROR {
            "normal"
        } else {
            let day = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.as_secs() / 86_400);
            let mut counts = WARNINGS.lock().unwrap_or_else(PoisonError::into_inner);
            if !over_limit(&mut counts, &place, day, WARNINGS_PER_DAY) {
                return;
            }
            "low"
        };
        report(Report {
            source: "the app's log",
            feature: "Logs",
            kind: "bug",
            priority,
            place,
            cause: String::new(),
            meta: json!({"target": meta.target()}),
        });
    }
}

/// Start this process's filing task for the tracker under `root`.
pub fn spawn(root: PathBuf) {
    ALL_ACCOUNTS.store(read_all_accounts(), Ordering::Relaxed);
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(FLUSH_SECONDS)).await;
            ALL_ACCOUNTS.store(read_all_accounts(), Ordering::Relaxed);
            FILING.scope((), flush(&root)).await;
        }
    });
}

/// File what is queued: one filing per key, carrying its count.
async fn flush(root: &std::path::Path) {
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
    let mut rest = Vec::new();
    for (index, (found, count)) in batch.into_iter().enumerate() {
        if index >= FLUSH_LIMIT {
            rest.push((found, count));
            continue;
        }
        let evidence = format!("Seen {count} time(s) in {} minutes", FLUSH_SECONDS / 60);
        let detected = Detected {
            source: found.source,
            feature: found.feature,
            kind: found.kind,
            priority: found.priority,
            place: &found.place,
            cause: &found.cause,
            evidence: &evidence,
            meta: &found.meta,
            at_once: true,
        };
        // Bookkeeping: a failed filing is dropped, never retried or logged.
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

    /// The tests that read or drain the process-wide queue take turns.
    static SHARED_QUEUE: Mutex<()> = Mutex::new(());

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
            (hour) / 3_600,
            TEMPORARY_PER_HOUR
        ));
    }

    #[test]
    /// Only error and warning lines count, keyed by place; the intake's own lines never do.
    fn log_lines_are_keyed_by_level_and_place() {
        use tracing::Level;
        assert_eq!(
            log_place(
                Level::ERROR,
                "webagent_engine::run",
                Some("src/run.rs"),
                Some(7)
            )
            .unwrap(),
            "log ERROR at src/run.rs:7"
        );
        assert!(log_place(Level::WARN, "x", None, None).is_some());
        assert!(log_place(Level::INFO, "x", None, None).is_none());
        assert!(log_place(Level::ERROR, "webagent_issue_reporting", None, None).is_none());
        assert!(log_place(Level::ERROR, "webagent_host_core::error", None, None).is_none());
        assert!(log_place(Level::ERROR, "webagent_host_core::errors", None, None).is_some());
    }

    #[test]
    /// A warning call site files once, after its 21st line of a day, at low priority; an error
    /// line files at once.
    fn warnings_file_past_their_daily_limit_errors_at_once() {
        use tracing_subscriber::layer::SubscriberExt;
        let _turn = SHARED_QUEUE.lock().unwrap_or_else(PoisonError::into_inner);
        // With the setting off nothing is counted.
        ALL_ACCOUNTS.store(false, Ordering::Relaxed);
        let off = tracing_subscriber::registry().with(LogCounter);
        tracing::subscriber::with_default(off, || {
            tracing::error!(target: "webagent_test_site", "not counted");
        });
        assert!(!QUEUE
            .lock()
            .unwrap()
            .iter()
            .any(|(found, _)| found.feature == "Logs"));
        ALL_ACCOUNTS.store(true, Ordering::Relaxed);
        let place = "log WARN at";
        let subscriber = tracing_subscriber::registry().with(LogCounter);
        tracing::subscriber::with_default(subscriber, || {
            for _ in 0..25 {
                tracing::warn!(target: "webagent_test_site", "routine");
            }
            tracing::error!(target: "webagent_test_site", "broken");
        });
        let queued: Vec<Report> = QUEUE
            .lock()
            .unwrap()
            .iter()
            .filter(|(found, _)| found.feature == "Logs")
            .map(|(found, _)| found.clone())
            .collect();
        let warnings: Vec<&Report> = queued
            .iter()
            .filter(|found| found.place.starts_with(place))
            .collect();
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].priority, "low");
        assert!(queued
            .iter()
            .any(|found| found.place.starts_with("log ERROR at") && found.priority == "normal"));
        QUEUE
            .lock()
            .unwrap()
            .retain(|(found, _)| found.feature != "Logs");
        ALL_ACCOUNTS.store(false, Ordering::Relaxed);
    }

    #[tokio::test]
    /// A 500 is filed for a signed-in administrator's request only, while the setting is off.
    #[allow(clippy::await_holding_lock)]
    async fn a_server_error_files_only_for_an_administrator() {
        let _turn = SHARED_QUEUE.lock().unwrap_or_else(PoisonError::into_inner);
        let queued = |route: &str| {
            QUEUE
                .lock()
                .unwrap()
                .iter()
                .any(|(found, _)| found.place == format!("HTTP 500 GET {route}"))
        };
        let ((), error_type, administrator) = with_request(async {
            note_error_type("database");
        })
        .await;
        assert_eq!(error_type.as_deref(), Some("database"));
        report_http_500("GET", "/test/theirs", "database", administrator);
        assert!(!queued("/test/theirs"));
        let ((), _, administrator) = with_request(async { note_administrator() }).await;
        assert!(administrator);
        report_http_500("GET", "/test/mine", "database", administrator);
        assert!(queued("/test/mine"));
        QUEUE
            .lock()
            .unwrap()
            .retain(|(found, _)| found.feature != "HTTP");
    }

    #[tokio::test]
    /// A flush files each queued key once into the tracker.
    #[allow(clippy::await_holding_lock)]
    async fn a_flush_files_queued_reports() {
        let _turn = SHARED_QUEUE.lock().unwrap_or_else(PoisonError::into_inner);
        let root = tempfile::tempdir().unwrap();
        report_host("flush test: dependency scan failed", "");
        report_host("flush test: dependency scan failed", "");
        flush(root.path()).await;
        let issues = Issues::open(root.path()).await.unwrap();
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM entries WHERE error_signature='flush test: dependency scan failed'",
        )
        .fetch_one(&issues.pool)
        .await
        .unwrap();
        assert_eq!(count, 1);
    }
}
