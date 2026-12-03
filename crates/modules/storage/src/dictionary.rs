//! Per-account compression dictionaries. A dictionary trained on one account's own records
//! lets each small record compress against what records share (field names, tool output
//! shapes, repeated text): about a quarter smaller than plain zstd on measured data.
//!
//! Each account's dictionaries are files in `user_data/<user>/dictionaries/`, sealed with the
//! installation key and bound to the account. A record packed with one starts with `MAGIC`
//! and the dictionary's 8-byte id, so readers load the right one on demand, in either
//! process. Old dictionaries are kept: records written with them stay readable, each is about
//! 110 KB, and a new one is trained only after the account's records grow fourfold.
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

/// Starts plaintext packed with a dictionary; JSON text and zstd frames never start with it.
pub const MAGIC: [u8; 4] = *b"WDz1";
/// Trained dictionary size: zstd's usual default.
pub const DICTIONARY_BYTES: usize = 112 * 1024;
const MARKER: &str = "current.json";
/// Each process rereads an account's current dictionary this often, so one trained in the
/// other process is adopted for writes within a minute.
const REFRESH: Duration = Duration::from_secs(60);

pub type Id = [u8; 8];

/// A record names a dictionary this process has not loaded.
#[derive(Debug)]
pub struct Missing(pub Id);
impl std::fmt::Display for Missing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Compression dictionary {} is not loaded", hex(&self.0))
    }
}
impl std::error::Error for Missing {}

struct Loaded {
    raw: Arc<Vec<u8>>,
    decoder: Arc<zstd::dict::DecoderDictionary<'static>>,
    /// Bytes this entry holds ([`weight_of`]).
    weight: usize,
    /// Last use, from [`Map::clock`]; atomic so readers under the read lock can update it.
    stamp: AtomicU64,
}

/// DICTIONARY-BOUND (API memory build M2): the loaded dictionaries and the bytes they hold.
/// Past the budget the least recently used ones are dropped, never one in use, one that is an
/// account's current dictionary, or the one just loaded; an evicted one is read again from its
/// sealed file at its next use (`load`, through `Missing` in the codec).
#[derive(Default)]
struct Map {
    entries: HashMap<Id, Loaded>,
    bytes: usize,
    clock: AtomicU64,
}

/// Default bytes of loaded dictionaries one process keeps
/// (`storage-settings.json` `dictionaries.budget_bytes`).
pub const DEFAULT_BUDGET: usize = 64 * 1024 * 1024;
static BUDGET: AtomicUsize = AtomicUsize::new(DEFAULT_BUDGET);
static HITS: AtomicU64 = AtomicU64::new(0);
static RELOADS: AtomicU64 = AtomicU64::new(0);
static EVICTIONS: AtomicU64 = AtomicU64::new(0);
static OVER_BUDGET: AtomicU64 = AtomicU64::new(0);

/// Set the process's dictionary budget (read once at `Store::open`).
pub fn set_budget(bytes: usize) {
    BUDGET.store(bytes, Ordering::Relaxed);
}

/// Bytes one loaded dictionary holds: its raw bytes, the decoder's copy of them and the
/// decoder's entropy tables (about 27 KiB in zstd 1.5.7, `ZSTD_entropyDTables_t`). A formula,
/// since the zstd crate does not expose the decoder's own size.
pub fn weight_of(raw_len: usize) -> usize {
    raw_len.saturating_mul(2).saturating_add(27 * 1024)
}

impl Map {
    fn tick(&self) -> u64 {
        self.clock.fetch_add(1, Ordering::Relaxed) + 1
    }

    /// Mark `id` used now; its dictionary, if loaded.
    fn get(&self, id: &Id) -> Option<&Loaded> {
        let entry = self.entries.get(id)?;
        entry.stamp.store(self.tick(), Ordering::Relaxed);
        Some(entry)
    }

    /// Add `raw` (if new), then drop least recently used entries until `budget` holds, sparing
    /// the new one, those `protected` and those still shared (a read in progress). Returns
    /// (evicted, over budget with only spared entries left).
    fn insert(&mut self, raw: Vec<u8>, budget: usize, protected: &HashSet<Id>) -> (u64, bool) {
        let id = id_of(&raw);
        if !self.entries.contains_key(&id) {
            let weight = weight_of(raw.len());
            let stamp = AtomicU64::new(self.tick());
            self.entries.insert(
                id,
                Loaded {
                    decoder: Arc::new(zstd::dict::DecoderDictionary::copy(&raw)),
                    raw: Arc::new(raw),
                    weight,
                    stamp,
                },
            );
            self.bytes += weight;
        }
        let mut evicted = 0;
        while self.bytes > budget {
            let victim = self
                .entries
                .iter()
                .filter(|(key, entry)| {
                    **key != id
                        && !protected.contains(*key)
                        && Arc::strong_count(&entry.raw) == 1
                        && Arc::strong_count(&entry.decoder) == 1
                })
                .min_by_key(|(_, entry)| entry.stamp.load(Ordering::Relaxed))
                .map(|(key, _)| *key);
            let Some(victim) = victim else {
                return (evicted, true);
            };
            if let Some(entry) = self.entries.remove(&victim) {
                self.bytes -= entry.weight;
                evicted += 1;
            }
        }
        (evicted, false)
    }
}

fn loaded() -> &'static RwLock<Map> {
    static LOADED: OnceLock<RwLock<Map>> = OnceLock::new();
    LOADED.get_or_init(Default::default)
}

/// DICTIONARY-BOUND counters since this process started: `hits` (a compress or decompress
/// found its dictionary loaded), `reloads` (a dictionary file was read and unsealed),
/// `evictions`, `over_budget` (a load left the map over budget because only spared entries
/// remained), and `loaded` / `bytes` held now against `budget_bytes`.
pub fn counters() -> Value {
    let map = loaded().read().unwrap_or_else(|e| e.into_inner());
    let load = |counter: &AtomicU64| counter.load(Ordering::Relaxed);
    json!({"loaded": map.entries.len(), "bytes": map.bytes,
        "budget_bytes": BUDGET.load(Ordering::Relaxed), "hits": load(&HITS),
        "reloads": load(&RELOADS), "evictions": load(&EVICTIONS),
        "over_budget": load(&OVER_BUDGET)})
}

fn current_cache() -> &'static Mutex<HashMap<PathBuf, (Instant, Option<Id>)>> {
    static CURRENT: OnceLock<Mutex<HashMap<PathBuf, (Instant, Option<Id>)>>> = OnceLock::new();
    CURRENT.get_or_init(Default::default)
}

pub fn id_of(raw: &[u8]) -> Id {
    let digest = Sha256::digest(raw);
    let mut id = [0; 8];
    id.copy_from_slice(&digest[..8]);
    id
}

pub fn hex(id: &Id) -> String {
    id.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn parse_hex(text: &str) -> Option<Id> {
    if text.len() != 16 {
        return None;
    }
    let mut id = [0; 8];
    for (index, byte) in id.iter_mut().enumerate() {
        *byte = u8::from_str_radix(text.get(index * 2..index * 2 + 2)?, 16).ok()?;
    }
    Some(id)
}

pub fn folder(root: &Path, user: &str) -> PathBuf {
    root.join("user_data").join(user).join("dictionaries")
}

/// Binds a sealed dictionary file to its account.
pub fn aad(user: &str) -> Vec<u8> {
    format!("v3-dictionary-v1:{user}").into_bytes()
}

/// Make `raw` usable in this process; returns its id.
pub fn register(raw: Vec<u8>) -> Id {
    let id = id_of(&raw);
    // Every account's current dictionary is spared: `compress` takes its id from the current
    // cache and has no reload path. (Lock order: LOADED, then CURRENT; nothing takes them the
    // other way round.)
    let mut map = loaded().write().unwrap_or_else(|e| e.into_inner());
    let current: HashSet<Id> = current_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .values()
        .filter_map(|(_, id)| *id)
        .collect();
    let (evicted, over) = map.insert(raw, BUDGET.load(Ordering::Relaxed), &current);
    EVICTIONS.fetch_add(evicted, Ordering::Relaxed);
    if over {
        OVER_BUDGET.fetch_add(1, Ordering::Relaxed);
    }
    id
}

fn raw(id: &Id) -> Option<Arc<Vec<u8>>> {
    let map = loaded().read().unwrap_or_else(|e| e.into_inner());
    let raw = map.get(id).map(|entry| entry.raw.clone());
    if raw.is_some() {
        HITS.fetch_add(1, Ordering::Relaxed);
    }
    raw
}

/// Load the account's dictionary `id` from its sealed file; `open` unseals the file bytes.
pub fn load(
    root: &Path,
    user: &str,
    id: &Id,
    open: impl Fn(&[u8]) -> Result<Vec<u8>>,
) -> Result<()> {
    if raw(id).is_some() {
        return Ok(());
    }
    let sealed = std::fs::read(folder(root, user).join(format!("{}.zdict", hex(id))))
        .map_err(|_| anyhow!("Compression dictionary {} is missing", hex(id)))?;
    let bytes = open(&sealed)?;
    RELOADS.fetch_add(1, Ordering::Relaxed);
    if id_of(&bytes) != *id {
        return Err(anyhow!(
            "Compression dictionary {} does not match its name",
            hex(id)
        ));
    }
    register(bytes);
    Ok(())
}

/// The account's training marker: `{"id":hex,"rows":n,"created_at":t}`.
pub fn marker(root: &Path, user: &str) -> Option<Value> {
    let bytes = std::fs::read(folder(root, user).join(MARKER)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// The account's current dictionary, loaded; `None` before its first training or when its
/// file cannot be read (records are then packed without one).
pub fn current(root: &Path, user: &str, open: impl Fn(&[u8]) -> Result<Vec<u8>>) -> Option<Id> {
    let dir = folder(root, user);
    {
        let cache = current_cache().lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, id)) = cache.get(&dir) {
            if at.elapsed() < REFRESH {
                return *id;
            }
        }
    }
    let id = marker(root, user)
        .and_then(|marker| marker["id"].as_str().and_then(parse_hex))
        .filter(|id| load(root, user, id, open).is_ok());
    current_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(dir, (Instant::now(), id));
    id
}

fn write_atomically(path: &Path, bytes: &[u8]) -> Result<()> {
    use webagent_platform::fs::OpenOptionsExt;
    let temporary = path.with_extension("tmp");
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&temporary)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    std::fs::rename(&temporary, path)?;
    Ok(())
}

/// Save a newly trained dictionary, sealed by `seal`, and make it the account's current one.
pub fn install(
    root: &Path,
    user: &str,
    raw: Vec<u8>,
    rows: u64,
    now: u64,
    seal: impl Fn(&[u8]) -> Result<Vec<u8>>,
) -> Result<Id> {
    let dir = folder(root, user);
    std::fs::create_dir_all(&dir)?;
    let id = id_of(&raw);
    write_atomically(&dir.join(format!("{}.zdict", hex(&id))), &seal(&raw)?)?;
    let marker = json!({"id":hex(&id),"rows":rows,"created_at":now});
    write_atomically(&dir.join(MARKER), &serde_json::to_vec(&marker)?)?;
    register(raw);
    current_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(dir, (Instant::now(), Some(id)));
    Ok(id)
}

/// Train a dictionary of at most `bytes` from sample records.
pub fn train(samples: &[Vec<u8>], bytes: usize) -> Result<Vec<u8>> {
    Ok(zstd::dict::from_samples(samples, bytes)?)
}

/// `plain` packed with dictionary `id` at `level`: `MAGIC`, the id, then the zstd frame.
pub fn compress(plain: &[u8], id: &Id, level: i32) -> Result<Vec<u8>> {
    let raw = raw(id).ok_or(Missing(*id))?;
    // Built per call: a prepared encoder holds level-sized tables per account in memory.
    let frame = zstd::bulk::Compressor::with_dictionary(level, &raw)?.compress(plain)?;
    let mut packed = Vec::with_capacity(12 + frame.len());
    packed.extend_from_slice(&MAGIC);
    packed.extend_from_slice(id);
    packed.extend_from_slice(&frame);
    Ok(packed)
}

/// Undo `compress`, refusing output past `max` bytes. A dictionary this process has not
/// loaded is reported as `Missing`, so the account's store can load it and read again.
pub fn decompress(packed: &[u8], max: usize) -> Result<Vec<u8>> {
    if packed.len() < 12 || packed[..4] != MAGIC {
        return Err(anyhow!("Invalid dictionary record"));
    }
    let mut id = [0; 8];
    id.copy_from_slice(&packed[4..12]);
    let decoder = loaded()
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .get(&id)
        .map(|entry| entry.decoder.clone())
        .ok_or(Missing(id))?;
    HITS.fetch_add(1, Ordering::Relaxed);
    let mut reader =
        zstd::stream::read::Decoder::with_prepared_dictionary(&packed[12..], &decoder)?;
    let mut out = Vec::new();
    (&mut reader).take(max as u64 + 1).read_to_end(&mut out)?;
    if out.len() > max {
        return Err(anyhow!("Stored record exceeds the decompression bound"));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn samples() -> Vec<Vec<u8>> {
        (0..2000)
            .map(|n| {
                serde_json::to_vec(&json!({"type":"function_call_output","call_id":format!("call_{n}"),
                    "output":format!("{{\"status\":\"ok\",\"path\":\"/code/src/file_{n}.rs\",\"lines\":{n}}}")}))
                .unwrap()
            })
            .collect()
    }

    #[test]
    fn records_round_trip_and_a_missing_dictionary_is_named() {
        let raw = train(&samples(), 4096).unwrap();
        let id = id_of(&raw);
        let record =
            serde_json::to_vec(&json!({"type":"function_call_output","call_id":"call_9999",
            "output":"{\"status\":\"ok\",\"path\":\"/code/src/file_9999.rs\",\"lines\":9999}"}))
            .unwrap();
        // Unknown until registered: the error names the dictionary.
        let unknown = compress(&record, &id, 3).unwrap_err();
        assert!(unknown.downcast_ref::<Missing>().is_some());
        register(raw.clone());
        let packed = compress(&record, &id, 3).unwrap();
        assert!(packed.starts_with(&MAGIC));
        assert!(packed.len() < zstd::bulk::compress(&record, 3).unwrap().len());
        assert_eq!(decompress(&packed, 1 << 20).unwrap(), record);
        assert!(decompress(&packed, 10).is_err());
        let mut other = packed.clone();
        other[4] ^= 0xff;
        assert!(decompress(&other, 1 << 20)
            .unwrap_err()
            .downcast_ref::<Missing>()
            .is_some());
    }

    /// DICTIONARY-BOUND: past the budget the least recently used entry goes; a protected one,
    /// one still shared and the one just added stay; with only those left the map stays over
    /// budget and says so. Uses its own map, so other tests' dictionaries are untouched.
    #[test]
    fn the_map_evicts_least_recently_used_and_spares_protected_entries() {
        let dictionary = |n: usize| train(&samples()[n * 100..n * 100 + 300], 2048).unwrap();
        let (a, b, c) = (dictionary(0), dictionary(5), dictionary(10));
        let (ia, ib, ic) = (id_of(&a), id_of(&b), id_of(&c));
        let budget = weight_of(a.len()) + weight_of(b.len()) + weight_of(c.len()) / 2;
        let mut map = Map::default();
        let none = HashSet::new();
        assert_eq!(map.insert(a.clone(), budget, &none), (0, false));
        assert_eq!(map.insert(b.clone(), budget, &none), (0, false));
        assert!(map.get(&ia).is_some()); // a is now newer than b
        assert_eq!(map.insert(c.clone(), budget, &none), (1, false));
        assert!(map.entries.contains_key(&ia) && map.entries.contains_key(&ic));
        assert!(!map.entries.contains_key(&ib), "b was used least recently");
        assert!(map.bytes <= budget);
        // b again, with a protected (an account's current one) and c held by a reader: nothing
        // can go, so the map stays over budget and reports it.
        let reader = map.entries[&ic].decoder.clone();
        let protected: HashSet<Id> = [ia].into_iter().collect();
        assert_eq!(map.insert(b.clone(), budget, &protected), (0, true));
        assert!(map.bytes > budget);
        drop(reader);
        // Once the reader is done, the next load can evict c.
        let d = dictionary(15);
        let (evicted, over) = map.insert(d, budget, &protected);
        assert!(evicted >= 1 && !over, "{evicted} {over}");
        assert!(map.entries.contains_key(&ia), "protected entry kept");
    }

    /// DICTIONARY-BOUND: a record packed with a dictionary that was evicted decodes to the same
    /// plaintext once the dictionary is read again from its sealed file; counters are at-least.
    #[test]
    fn an_evicted_dictionary_is_reloaded_from_its_file_and_decodes_the_same() {
        let root = tempfile::tempdir().unwrap();
        let seal = |bytes: &[u8]| Ok(bytes.iter().map(|b| b ^ 0x33).collect::<Vec<_>>());
        let raw = train(&samples()[700..1000], 2048).unwrap();
        let id = install(root.path(), "evicted", raw, 300, 9, seal).unwrap();
        let record =
            br#"{"type":"function_call_output","call_id":"call_9","output":"ok"}"#.to_vec();
        let packed = compress(&record, &id, 3).unwrap();
        let before = counters();
        // Evict it as the budget would (the current-cache entry is cleared first, as when the
        // account's newer dictionary replaced it).
        current_cache()
            .lock()
            .unwrap()
            .remove(&folder(root.path(), "evicted"));
        {
            let mut map = loaded().write().unwrap();
            if let Some(entry) = map.entries.remove(&id) {
                map.bytes -= entry.weight;
            }
        }
        assert!(decompress(&packed, 1 << 20)
            .unwrap_err()
            .downcast_ref::<Missing>()
            .is_some());
        load(root.path(), "evicted", &id, seal).unwrap();
        assert_eq!(decompress(&packed, 1 << 20).unwrap(), record);
        let after = counters();
        let grew = |k: &str| after[k].as_u64().unwrap() > before[k].as_u64().unwrap();
        assert!(grew("reloads") && grew("hits"), "{before} {after}");
    }

    #[test]
    fn installed_dictionaries_load_from_their_sealed_files() {
        let root = tempfile::tempdir().unwrap();
        // A stand-in seal: reversible, and it proves the file is not stored as is.
        let seal = |bytes: &[u8]| Ok(bytes.iter().map(|b| b ^ 0x5a).collect::<Vec<_>>());
        let raw = train(&samples()[..300], 2048).unwrap();
        let id = install(root.path(), "u1", raw.clone(), 1234, 7, seal).unwrap();
        assert_eq!(marker(root.path(), "u1").unwrap()["rows"], 1234);
        let file =
            std::fs::read(folder(root.path(), "u1").join(format!("{}.zdict", hex(&id)))).unwrap();
        assert_ne!(file, raw);
        assert_eq!(current(root.path(), "u1", seal), Some(id));
        assert_eq!(current(root.path(), "u2", seal), None);
        // A file whose bytes do not match its name is refused.
        let wrong = [9u8; 8];
        std::fs::write(
            folder(root.path(), "u1").join(format!("{}.zdict", hex(&wrong))),
            &file,
        )
        .unwrap();
        assert!(load(root.path(), "u1", &wrong, seal).is_err());
        assert_eq!(parse_hex(&hex(&id)), Some(id));
    }
}
