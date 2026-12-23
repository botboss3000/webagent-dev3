//! Package health and idle polling. Health receipts are content-free probe results bound
//! to one activation generation (and, for native packages, one implementation); they
//! expire [`FRESH`] seconds after the probe. Idle decisions never replace a reducer's or an
//! admission's own decision.
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock};
use webagent_platform::fs::MetadataExt;

/// Seconds between health probes of an unchanged module installation.
pub const PROBE_INTERVAL_SECONDS: u64 = 60;
/// Seconds a probe result stays valid: one probe interval plus a margin for the
/// five-second check loop and a slow probe, so a healthy package never lapses between
/// probes (a 15-second window left it unavailable for most of each minute).
const FRESH: u64 = PROBE_INTERVAL_SECONDS + 30;
const CACHED: usize = 16;

/// Whether `health` is a healthy probe of `generation` no older than [`FRESH`] seconds.
#[must_use]
pub fn current(health: &Value, generation: &str, at: u64) -> bool {
    health["healthy"] == true
        && health["generation"] == generation
        && health["checked_at"]
            .as_u64()
            .is_some_and(|checked| checked <= at && at.saturating_sub(checked) <= FRESH)
}

/// `current`, and probed on `implementation` when one is bound.
#[must_use]
pub fn binding_current(
    health: &Value,
    generation: &str,
    implementation: Option<&str>,
    at: u64,
) -> bool {
    current(health, generation, at)
        && implementation.is_none_or(|value| health["implementation"] == value)
}

type Identity = (u64, u64, u64, i64, i64, i64, i64, u32);

struct Entry {
    path: PathBuf,
    identity: Identity,
    generation: String,
    implementation: Option<String>,
    checked: u64,
    available: bool,
}

/// The health cache; a poisoned cache is cleared and rebuilt, never read.
fn cache() -> MutexGuard<'static, Vec<Entry>> {
    static CACHE: OnceLock<Mutex<Vec<Entry>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Mutex::default);
    cache.lock().unwrap_or_else(|poisoned| {
        cache.clear_poison();
        let mut entries = poisoned.into_inner();
        entries.clear();
        entries
    })
}

/// Whether the health receipt at `path` makes the package available now. Cached only
/// until the probe expires; a replaced file or changed binding is reread at once.
#[must_use]
pub fn available(path: &Path, generation: &str, implementation: Option<&str>, at: u64) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > 4096 {
        return false;
    }
    let identity = (
        meta.dev(),
        meta.ino(),
        meta.len(),
        meta.mtime(),
        meta.mtime_nsec(),
        meta.ctime(),
        meta.ctime_nsec(),
        meta.mode(),
    );
    let mut cache = cache();
    if let Some(entry) = cache.iter().find(|entry| {
        entry.path == path
            && entry.identity == identity
            && entry.generation == generation
            && entry.implementation.as_deref() == implementation
    }) {
        return entry.available && at >= entry.checked && at.saturating_sub(entry.checked) <= FRESH;
    }
    cache.retain(|entry| entry.path != path);
    let Some(health) = std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
    else {
        return false;
    };
    let result = binding_current(&health, generation, implementation, at);
    if cache.len() == CACHED {
        cache.remove(0);
    }
    cache.push(Entry {
        path: path.to_owned(),
        identity,
        generation: generation.to_owned(),
        implementation: implementation.map(str::to_owned),
        checked: health["checked_at"].as_u64().unwrap_or(0),
        available: result,
    });
    result
}

/// Whether a user's package envelope has nothing to do: same generation, cursor at
/// `latest`, nothing pending, no active definitions and no unfinished occurrences.
#[must_use]
pub fn idle(envelope: &Value, latest: i64, generation: &str) -> bool {
    if envelope["generation"]
        .as_str()
        .is_some_and(|value| value != generation)
        || envelope["event_cursor"].as_i64().unwrap_or(0) != latest
        || envelope["pending"]
            .as_array()
            .is_some_and(|pending| !pending.is_empty())
        || envelope["admission_results"]
            .as_object()
            .is_some_and(|results| !results.is_empty())
    {
        return false;
    }
    let state = &envelope["state"];
    let active = state["definitions"]
        .as_object()
        .into_iter()
        .flatten()
        .any(|(_, definition)| definition["status"] == "active");
    let unfinished =
        state["occurrences"]
            .as_object()
            .into_iter()
            .flatten()
            .any(|(_, occurrence)| {
                !matches!(
                    occurrence["status"].as_str(),
                    Some("completed" | "failed" | "cancelled" | "skipped")
                )
            });
    !active && !unfinished
}

/// Milliseconds until the next tick: one second after any change or unadmitted
/// proposal, otherwise up to [`FALLBACK_MS`] but never past a schedule or retry deadline.
/// The reducer bumps `revision` on every tick, so that field alone is not a change;
/// counting it kept an idle user re-ticking every second.
/// Queued and admitted occurrences wait on a run: its end sends a wake that ticks at
/// once, so they do not poll every second (a stuck run kept that going for days).
/// Longest wait between ticks with nothing due. Events and run ends wake the tick at once, so
/// this only bounds recovery from a missed wake; each tick starts the reducer process.
pub const FALLBACK_MS: u64 = 60_000;
/// Wait after a tick that left a deadline already past.
pub const OVERDUE_MS: u64 = 1000;

#[must_use]
pub fn delay(before: &Value, after: &Value, next: Option<u64>, now_ms: u64) -> u64 {
    let occurrences = || {
        after["state"]["occurrences"]
            .as_object()
            .into_iter()
            .flatten()
    };
    let content = |envelope: &Value| {
        let mut state = envelope["state"].clone();
        if let Some(fields) = state.as_object_mut() {
            fields.remove("revision");
        }
        state
    };
    if content(before) != content(after)
        || after["pending"]
            .as_array()
            .is_some_and(|pending| !pending.is_empty())
    {
        return 1000;
    }
    let retry = occurrences()
        .filter(|(_, occurrence)| occurrence["status"] == "retry_wait")
        .filter_map(|(_, occurrence)| occurrence["retry_ms"].as_u64())
        .min();
    next.into_iter()
        .chain(retry)
        .min()
        .map_or(FALLBACK_MS, |deadline| {
            // A deadline the tick left in the past (due but not run or rescheduled) waits like
            // a change, one second; at 1 ms it re-ticked the account without pause.
            match deadline.saturating_sub(now_ms) {
                0 => OVERDUE_MS,
                wait => wait.min(FALLBACK_MS),
            }
        })
}

/// Whether a stored module envelope is unchanged apart from the reducer's per-call
/// `state.revision` bump, so an idle tick can skip rewriting it.
#[must_use]
pub fn unchanged(before: &Value, after: &Value) -> bool {
    let without_revision = |envelope: &Value| {
        let mut envelope = envelope.clone();
        if let Some(state) = envelope["state"].as_object_mut() {
            state.remove("revision");
        }
        envelope
    };
    without_revision(before) == without_revision(after)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use serde_json::json;

    #[test]
    fn idle_users_preserve_cursor_recovery_and_pending_work() {
        let empty = json!({"generation":"epoch","event_cursor":9,"state":{"definitions":{},"occurrences":{}}});
        assert!(idle(&empty, 9, "epoch"));
        assert!(!idle(&empty, 10, "epoch"));
        assert!(!idle(&empty, 9, "new"));
        for field in ["pending", "admission_results"] {
            let mut changed = empty.clone();
            changed[field] = if field == "pending" {
                json!([{}])
            } else {
                json!({"pending":{}})
            };
            assert!(!idle(&changed, 9, "epoch"));
        }
        let mut changed = empty.clone();
        changed["state"]["definitions"]["scheduled"] = json!({"status":"active"});
        assert!(!idle(&changed, 9, "epoch"));
        changed = empty.clone();
        changed["state"]["occurrences"]["manual"] = json!({"status":"queued"});
        assert!(!idle(&changed, 9, "epoch"));
    }

    #[test]
    fn idle_backoff_respects_deadlines_retries_and_state_changes() {
        let before = json!({"state":{"definitions":{},"occurrences":{}}});
        assert_eq!(delay(&before, &before, None, 1000), FALLBACK_MS);
        assert_eq!(delay(&before, &before, Some(1500), 1000), 500);
        // A deadline left in the past waits one second, not 1 ms; one due later stays exact, so
        // an automation that comes due is ticked at its deadline, at most 1 s late behind an
        // overdue one.
        assert_eq!(delay(&before, &before, Some(900), 1000), OVERDUE_MS);
        assert_eq!(delay(&before, &before, Some(1000), 1000), OVERDUE_MS);
        assert_eq!(delay(&before, &before, Some(1001), 1000), 1);
        assert!(delay(&before, &before, Some(0), 1000) <= 1000);
        let mut retry = before.clone();
        retry["state"]["occurrences"]["retry"] = json!({"status":"retry_wait","retry_ms":1200});
        assert_eq!(delay(&retry, &retry, None, 1000), 200);
        assert_eq!(delay(&before, &retry, None, 1000), 1000);
        let mut bumped = before.clone();
        bumped["state"]["revision"] = json!(before["state"]["revision"].as_u64().unwrap_or(0) + 1);
        assert_eq!(delay(&before, &bumped, None, 1000), FALLBACK_MS);
        let mut waiting = before.clone();
        waiting["state"]["occurrences"]["review"] = json!({"status":"admitted"});
        waiting["state"]["occurrences"]["next"] = json!({"status":"queued"});
        assert_eq!(delay(&waiting, &waiting, None, 1000), FALLBACK_MS);
        let mut proposed = waiting.clone();
        proposed["pending"] = json!([{"occurrence_id":"next"}]);
        assert_eq!(delay(&proposed, &proposed, None, 1000), 1000);
    }

    #[test]
    fn health_cache_expires_and_rejects_changed_bindings_and_replacements() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("health");
        let receipt =
            json!({"healthy":true,"generation":"epoch","implementation":"code","checked_at":100});
        std::fs::write(&path, receipt.to_string()).unwrap();
        assert!(available(&path, "epoch", Some("code"), 100));
        // A probe stays valid until the next one is due, with margin.
        assert!(available(
            &path,
            "epoch",
            Some("code"),
            100 + PROBE_INTERVAL_SECONDS + 5
        ));
        assert!(available(&path, "epoch", Some("code"), 100 + FRESH));
        assert!(!available(&path, "epoch", Some("code"), 100 + FRESH + 1));
        assert!(!available(&path, "other", Some("code"), 101));
        assert!(!available(&path, "epoch", Some("new"), 101));
        let failed =
            json!({"healthy":false,"generation":"epoch","implementation":"code","checked_at":102});
        std::fs::write(&path, failed.to_string()).unwrap();
        assert!(!available(&path, "epoch", Some("code"), 102));
    }

    #[test]
    fn native_health_requires_both_current_bindings_and_a_fresh_probe() {
        let mut health =
            json!({"healthy":true,"generation":"epoch","implementation":"code-a","checked_at":100});
        assert!(binding_current(&health, "epoch", Some("code-a"), 100));
        assert!(!binding_current(&health, "epoch", Some("code-b"), 100));
        assert!(!binding_current(&health, "next-epoch", Some("code-a"), 100));
        assert!(!binding_current(
            &health,
            "epoch",
            Some("code-a"),
            100 + FRESH + 1
        ));
        health["implementation"] = Value::Null;
        assert!(!binding_current(&health, "epoch", Some("code-a"), 100));
        assert!(binding_current(&health, "epoch", None, 100));
        assert!(current(&health, "epoch", 100 + FRESH));
        assert!(!current(&health, "epoch", 100 + FRESH + 1));
    }

    #[test]
    fn only_a_state_revision_bump_counts_as_unchanged() {
        let before = json!({"revision":4,"generation":"g","pending":[],"state":{"revision":7,"definitions":{}}});
        let mut after = before.clone();
        after["state"]["revision"] = json!(8);
        assert!(unchanged(&before, &after));
        for (field, value) in [
            ("revision", json!(5)),
            ("generation", json!("h")),
            ("pending", json!([{}])),
            ("event_cursor", json!(9)),
        ] {
            let mut changed = after.clone();
            changed[field] = value;
            assert!(!unchanged(&before, &changed), "{field}");
        }
        after["state"]["definitions"]["d"] = json!({});
        assert!(!unchanged(&before, &after));
    }
}
