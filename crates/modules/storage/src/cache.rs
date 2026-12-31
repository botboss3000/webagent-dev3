//! Disposable caches. Runtime documents remain authoritative.
use serde_json::Value;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

/// Default largest decoded record kept by [`CountedRecords`], in serialized bytes.
pub const DEFAULT_KEPT_RECORD_LIMIT: usize = 1024 * 1024;
/// Default bytes of decoded records one cache keeps. One cache serves every account of a Store
/// family (`src/storage/mod.rs`: "Every user shares one retained-cache budget per Store
/// family"), so this is in effect the process's budget.
pub const DEFAULT_KEPT_BUDGET: usize = 4 * 1024 * 1024;
/// Highest accepted budget (`storage-settings.json` `kept_copies.budget_bytes`): 64 MiB, the
/// ceiling of the engine's context budget too. A decoded record takes about 3.5x (history) to
/// 11x (small-field records) its JSON bytes (measured 12-02, session "API memory bound"), so
/// this is already 224-704 MiB of real memory in one process.
pub const MAX_KEPT_BUDGET: usize = 64 * 1024 * 1024;
/// Lowest accepted per-record limit; highest is the budget in force.
pub const MIN_KEPT_RECORD_LIMIT: usize = 64 * 1024;

/// KEPT-COPIES counters since this process started, over every [`CountedRecords`] in it.
/// Diagnostics only: relaxed atomics, read by the loop's counters row and the API's Capacity
/// answer; nothing decides by them.
static HITS: AtomicU64 = AtomicU64::new(0);
static MISSES: AtomicU64 = AtomicU64::new(0);
static STALE: AtomicU64 = AtomicU64::new(0);
static INSERTS: AtomicU64 = AtomicU64::new(0);
static EVICTIONS: AtomicU64 = AtomicU64::new(0);
static TOO_LARGE: AtomicU64 = AtomicU64::new(0);
static LARGEST: AtomicU64 = AtomicU64::new(0);
static BYTES: AtomicU64 = AtomicU64::new(0);
static ENTRIES: AtomicU64 = AtomicU64::new(0);
/// LONG-RUN S1: look-only reads answered with the kept copy itself (`get_shared`), no copy made.
static SHARED: AtomicU64 = AtomicU64::new(0);

/// LONG-RUN S2: look-only reads of a run answered without its history (kept-copy miss).
static WITHOUT_HISTORY: AtomicU64 = AtomicU64::new(0);
/// LONG-CHATS stage 0: the same hits, misses and stale reads for run records (`run:` keys) only.
static RUN_HITS: AtomicU64 = AtomicU64::new(0);
static RUN_MISSES: AtomicU64 = AtomicU64::new(0);
static RUN_STALE: AtomicU64 = AtomicU64::new(0);

/// Count one look-only run read answered without its history (LONG-RUN S2).
pub fn note_without_history() {
    WITHOUT_HISTORY.fetch_add(1, Ordering::Relaxed);
}

/// Count one look-only read answered with the shared kept copy (LONG-RUN S1).
pub fn note_shared() {
    SHARED.fetch_add(1, Ordering::Relaxed);
}

/// This process's kept-copy counters (see [`HITS`] and below; the limits in force are each
/// cache's own, [`CountedRecords::limits`]):
/// `hits` (kept at the reader's counter), `misses` (nothing kept for the key), `stale` (kept at
/// another counter), `inserts`, `evictions` (dropped for the budget), `too_large` (refused over
/// the per-record limit), `largest_bytes` (largest record offered), and `bytes` / `entries`
/// held now; `run_hits`, `run_misses` and `run_stale` count run records (`run:` keys) alone.
pub fn kept_counters() -> Value {
    let load = |counter: &AtomicU64| counter.load(Ordering::Relaxed);
    serde_json::json!({
        "hits": load(&HITS),
        "misses": load(&MISSES),
        "stale": load(&STALE),
        "inserts": load(&INSERTS),
        "evictions": load(&EVICTIONS),
        "too_large": load(&TOO_LARGE),
        "largest_bytes": load(&LARGEST),
        "bytes": load(&BYTES),
        "entries": load(&ENTRIES),
        "shared": load(&SHARED),
        "without_history": load(&WITHOUT_HISTORY),
        "run_hits": load(&RUN_HITS),
        "run_misses": load(&RUN_MISSES),
        "run_stale": load(&RUN_STALE),
    })
}

/// Decoded documents of one account database that have a write counter (session records,
/// session modes and ability states, run records with their split input), each tagged with
/// the counter it was read at (stream B6, `webagent_storage::revisions::counted`). An entry is used only when
/// the reader's own fresh read of that counter, in the reader's own statement or transaction,
/// equals the tag: every write of the record moves the counter inside the writing transaction
/// (`revisions.rs` triggers), so an equal counter means the same committed record. Entries
/// are added only from committed reads; nothing is reused by time. Lives inside the account's
/// [`ContextCache`], so it goes with the account's pool (a replaced database file is opened
/// as a new plane with an empty cache).
pub struct CountedRecords {
    entries: HashMap<String, CountedRecord>,
    weight: usize,
    clock: u64,
    /// KEPT-COPIES: bytes this cache keeps and the largest single record it keeps (serialized
    /// JSON bytes, +128 per entry), given at construction (`Store::open` from the storage
    /// settings); never process statics, so concurrent tests cannot change each other's.
    budget: usize,
    record_limit: usize,
}

impl Default for CountedRecords {
    /// Today's limits: [`DEFAULT_KEPT_BUDGET`] and [`DEFAULT_KEPT_RECORD_LIMIT`].
    fn default() -> Self {
        Self::with_limits(DEFAULT_KEPT_BUDGET, DEFAULT_KEPT_RECORD_LIMIT)
    }
}

struct CountedRecord {
    counter: i64,
    value: Arc<Value>,
    weight: usize,
    stamp: u64,
}

impl CountedRecords {
    /// An empty cache keeping at most `budget` bytes and no record over `record_limit` (both
    /// validated by `settings::kept_budget` / `settings::kept_record_limit`; the limit never
    /// exceeds the budget).
    pub fn with_limits(budget: usize, record_limit: usize) -> Self {
        Self {
            entries: HashMap::new(),
            weight: 0,
            clock: 0,
            budget,
            record_limit: record_limit.min(budget),
        }
    }

    /// The (budget, per-record limit) this cache keeps to.
    pub fn limits(&self) -> (usize, usize) {
        (self.budget, self.record_limit)
    }

    /// The document `key` when it was cached at exactly `counter`.
    pub fn get(&mut self, key: &str, counter: i64) -> Option<Arc<Value>> {
        let run = key.starts_with("run:");
        let Some(entry) = self.entries.get_mut(key) else {
            MISSES.fetch_add(1, Ordering::Relaxed);
            if run {
                RUN_MISSES.fetch_add(1, Ordering::Relaxed);
            }
            return None;
        };
        if entry.counter != counter {
            STALE.fetch_add(1, Ordering::Relaxed);
            if run {
                RUN_STALE.fetch_add(1, Ordering::Relaxed);
            }
            return None;
        }
        HITS.fetch_add(1, Ordering::Relaxed);
        if run {
            RUN_HITS.fetch_add(1, Ordering::Relaxed);
        }
        self.clock = self.clock.wrapping_add(1);
        entry.stamp = self.clock;
        Some(entry.value.clone())
    }

    /// Keep `value`, read in one committed snapshot together with `counter`. An entry read at
    /// a higher counter is kept instead (both are exact; the newer one is more useful).
    pub fn insert(&mut self, key: &str, counter: i64, value: Arc<Value>) {
        if self
            .entries
            .get(key)
            .is_some_and(|entry| entry.counter > counter)
        {
            return;
        }
        self.remove(key);
        let weight = serialized_len(&value)
            .map(|bytes| bytes.saturating_add(128))
            .unwrap_or(usize::MAX);
        LARGEST.fetch_max(weight as u64, Ordering::Relaxed);
        let budget = self.budget;
        if weight > self.record_limit {
            TOO_LARGE.fetch_add(1, Ordering::Relaxed);
            return;
        }
        while self.weight.saturating_add(weight) > budget {
            let Some(victim) = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.stamp)
                .map(|(key, _)| key.clone())
            else {
                return;
            };
            self.remove(&victim);
            EVICTIONS.fetch_add(1, Ordering::Relaxed);
        }
        self.clock = self.clock.wrapping_add(1);
        self.weight += weight;
        INSERTS.fetch_add(1, Ordering::Relaxed);
        BYTES.fetch_add(weight as u64, Ordering::Relaxed);
        ENTRIES.fetch_add(1, Ordering::Relaxed);
        self.entries.insert(
            key.to_owned(),
            CountedRecord {
                counter,
                value,
                weight,
                stamp: self.clock,
            },
        );
    }

    pub fn remove(&mut self, key: &str) {
        if let Some(entry) = self.entries.remove(key) {
            self.weight -= entry.weight;
            BYTES.fetch_sub(entry.weight as u64, Ordering::Relaxed);
            ENTRIES.fetch_sub(1, Ordering::Relaxed);
        }
    }
}

impl Drop for CountedRecords {
    /// A dropped cache (a replaced Store family) gives its bytes and entries back to the gauges.
    fn drop(&mut self) {
        BYTES.fetch_sub(self.weight as u64, Ordering::Relaxed);
        ENTRIES.fetch_sub(self.entries.len() as u64, Ordering::Relaxed);
    }
}
/// Disposable, bounded assembled context. SQLite checkpoints and interactions
/// remain authoritative; this only avoids decrypting old interaction rows.
pub struct ContextCache {
    entries: HashMap<String, ContextEntry>,
    budget: usize,
    weight: usize,
    clock: u64,
    /// The account's counter-checked decoded documents (stream B6).
    pub counted_records: CountedRecords,
    /// The session list's rows (`webagent_chat::session::public_session`), each kept at its
    /// session record's write counter, so a list decrypts only the records that changed.
    pub session_rows: CountedRecords,
}

struct ContextEntry {
    checkpoint_through: i64,
    history_revision: u64,
    cursor: i64,
    input: Vec<Value>,
    weight: usize,
    stamp: u64,
}

impl ContextCache {
    pub fn new(budget: usize) -> Self {
        Self {
            entries: HashMap::new(),
            budget,
            weight: 0,
            clock: 0,
            counted_records: CountedRecords::default(),
            session_rows: CountedRecords::with_limits(DEFAULT_KEPT_BUDGET, MIN_KEPT_RECORD_LIMIT),
        }
    }

    pub fn get(
        &mut self,
        sid: &str,
        checkpoint_through: i64,
        history_revision: u64,
    ) -> Option<(Vec<Value>, i64)> {
        if self.entries.get(sid)?.checkpoint_through != checkpoint_through
            || self.entries.get(sid)?.history_revision != history_revision
        {
            self.invalidate(sid);
            return None;
        }
        self.clock = self.clock.wrapping_add(1);
        let entry = self.entries.get_mut(sid)?;
        entry.stamp = self.clock;
        Some((entry.input.clone(), entry.cursor))
    }

    pub fn insert(
        &mut self,
        sid: String,
        checkpoint_through: i64,
        history_revision: u64,
        cursor: i64,
        input: Vec<Value>,
    ) {
        if self.entries.get(&sid).is_some_and(|entry| {
            entry.history_revision > history_revision
                || (entry.history_revision == history_revision
                    && entry.checkpoint_through == checkpoint_through
                    && entry.cursor > cursor)
        }) {
            return;
        }
        let weight = serde_json::to_vec(&input)
            .map(|bytes| bytes.len().saturating_mul(4).saturating_add(256))
            .unwrap_or(usize::MAX);
        self.invalidate(&sid);
        if weight > self.budget {
            return;
        }
        while self.weight.saturating_add(weight) > self.budget {
            let victim = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.stamp)
                .map(|(sid, _)| sid.clone());
            if let Some(victim) = victim {
                self.invalidate(&victim);
            } else {
                return;
            }
        }
        self.clock = self.clock.wrapping_add(1);
        self.weight += weight;
        self.entries.insert(
            sid,
            ContextEntry {
                checkpoint_through,
                history_revision,
                cursor,
                input,
                weight,
                stamp: self.clock,
            },
        );
    }

    pub fn invalidate(&mut self, sid: &str) {
        if let Some(entry) = self.entries.remove(sid) {
            self.weight -= entry.weight;
        }
    }
}
/// The length of `value`'s compact JSON, counted without building it (RUN-SAVE A2: a run record
/// with its history is several hundred kB; sizing it no longer allocates and copies that much).
/// Equal to `serde_json::to_vec(value)?.len()`.
fn serialized_len(value: &Value) -> serde_json::Result<usize> {
    struct Count(usize);
    impl std::io::Write for Count {
        /// Count the bytes serde writes; nothing is kept.
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0 += bytes.len();
            Ok(bytes.len())
        }
        /// Nothing is buffered.
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut count = Count(0);
    serde_json::to_writer(&mut count, value)?;
    Ok(count.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn context_cache_appends_without_regressing_cursor_and_evicts() {
        let mut cache = ContextCache::new(1200);
        cache.insert("a".into(), 0, 0, 1, vec![json!("a".repeat(20))]);
        cache.insert("a".into(), 0, 0, 2, vec![json!("a".repeat(20)), json!("b")]);
        cache.insert("a".into(), 0, 0, 1, vec![json!("stale")]);
        assert_eq!(cache.get("a", 0, 0).unwrap().1, 2);
        cache.insert("b".into(), 0, 0, 1, vec![json!("b".repeat(200))]);
        assert!(cache.weight <= cache.budget);
        assert!(cache.get("a", 1, 0).is_none());
    }

    /// KEPT-COPIES: every kind of answer and insert is counted. Other tests in this process
    /// use kept copies at the same time, so the counters are compared as at-least deltas; the
    /// limits are the defaults (no test changes them).
    #[test]
    fn kept_copy_answers_and_inserts_are_counted() {
        let before = kept_counters();
        let mut records = CountedRecords::default();
        assert!(records.get("run:a", 1).is_none());
        records.insert("run:a", 1, Arc::new(json!({"id":"a"})));
        assert!(records.get("run:a", 1).is_some());
        assert!(records.get("run:a", 2).is_none());
        let big = json!({"input":"x".repeat(DEFAULT_KEPT_RECORD_LIMIT)});
        records.insert("run:big", 1, Arc::new(big));
        assert!(
            records.get("run:big", 1).is_none(),
            "over the per-record limit"
        );
        // Five records of about 900 kB do not fit 4 MiB together: the oldest give way.
        for i in 0..5 {
            let value = json!({"input":"y".repeat(900 * 1024)});
            records.insert(&format!("run:{i}"), 1, Arc::new(value));
        }
        assert!(records.weight <= DEFAULT_KEPT_BUDGET);
        let after = kept_counters();
        let grew = |name: &str, by: u64| {
            after[name].as_u64().unwrap() >= before[name].as_u64().unwrap() + by
        };
        assert!(grew("misses", 2), "{after}");
        assert!(grew("hits", 1), "{after}");
        assert!(grew("stale", 1), "{after}");
        // Every key here is a run record, so the run-only counters move as much.
        assert!(grew("run_misses", 2), "{after}");
        assert!(grew("run_hits", 1), "{after}");
        assert!(grew("run_stale", 1), "{after}");
        assert!(grew("inserts", 6), "{after}");
        assert!(grew("too_large", 1), "{after}");
        assert!(grew("evictions", 1), "{after}");
        assert!(after["largest_bytes"].as_u64().unwrap() > DEFAULT_KEPT_RECORD_LIMIT as u64);
        assert_eq!(
            records.limits(),
            (DEFAULT_KEPT_BUDGET, DEFAULT_KEPT_RECORD_LIMIT)
        );
    }

    /// KEPT-COPIES: a cache keeps to the limits it was made with, not to any other cache's.
    #[test]
    fn a_kept_copy_cache_keeps_to_its_own_limits() {
        let mut small = CountedRecords::with_limits(1024 * 1024, 200 * 1024);
        let mut default = CountedRecords::default();
        let record = |kb: usize| Arc::new(json!({"input":"z".repeat(kb * 1024)}));
        small.insert("run:over", 1, record(250));
        assert!(
            small.get("run:over", 1).is_none(),
            "over this cache's 200 kB limit"
        );
        default.insert("run:over", 1, record(250));
        assert!(default.get("run:over", 1).is_some(), "the default keeps it");
        for i in 0..6 {
            small.insert(&format!("run:{i}"), 1, record(190));
        }
        assert!(small.weight <= 1024 * 1024);
        assert!(
            small.get("run:0", 1).is_none(),
            "oldest gave way to the 1 MB budget"
        );
        assert!(small.get("run:5", 1).is_some());
        assert_eq!(
            CountedRecords::with_limits(1024, 4096).limits(),
            (1024, 1024)
        );
    }

    #[test]
    fn a_counted_record_is_weighed_by_its_exact_serialized_length() {
        // RUN-SAVE A2: the counting writer must give what `to_vec` gave, escapes and all.
        let value = json!({"id":"r","input":[{"type":"message","content":"quote \" tab \t é 日本"},
            {"n":1.5,"m":[1,-2,null,true]}],"empty":{}});
        let expected = serde_json::to_vec(&value).unwrap().len();
        assert_eq!(serialized_len(&value).unwrap(), expected);
        let mut records = CountedRecords::default();
        records.insert("run:r", 3, Arc::new(value));
        assert_eq!(records.weight, expected + 128);
    }

    #[test]
    fn oversized_context_is_not_cached() {
        let mut cache = ContextCache::new(128);
        cache.insert("a".into(), 0, 0, 1, vec![json!("x".repeat(100))]);
        assert!(cache.get("a", 0, 0).is_none());
    }
}
