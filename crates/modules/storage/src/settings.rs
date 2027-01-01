//! Storage owns the administrator database encryption switch in its live file
//! (`live-files.json`), read by both the API and the loop. The encryption key stays in
//! the state root; this switch is plain configuration shipped with the source.
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use webagent_configuration::live;

/// The live storage settings file, relative to the checkout.
pub const LIVE_SETTINGS: &str = "config/storage/storage-settings.json";
const SETTINGS_LIMIT: u64 = 64 * 1024;

/// The live file where the process saves through the broker; otherwise (tests) the state root.
pub fn settings_path(root: &Path) -> PathBuf {
    if live::writable() {
        return PathBuf::from(LIVE_SETTINGS);
    }
    root.join("config/storage-settings.json")
}

/// The live settings file as found under `roots` (a process passes `live::roots()`, the same
/// lookup `read_settings` uses once the process's live-file writer is installed); `{}` when
/// there is none.
pub fn read_live_settings_from(roots: &[PathBuf]) -> Result<Value> {
    match live::parsed_from(roots, LIVE_SETTINGS, SETTINGS_LIMIT, parse) {
        Err(error) if live::missing(&error) => Ok(json!({})),
        other => other,
    }
}

/// The runtime's blocking-pool size at process start: `process.max_blocking_threads` from the
/// live settings file under `roots`. `main` needs it before the runtime exists, so before the
/// live-file writer that makes `read_settings` choose the live file; reading
/// `read_settings(state root)` there found no file and always started with the default.
/// A missing or invalid value gives the default (an invalid file is refused by `Store::open`).
pub fn start_blocking_threads(roots: &[PathBuf]) -> usize {
    read_live_settings_from(roots)
        .ok()
        .and_then(|settings| max_blocking_threads(&settings).ok())
        .unwrap_or(DEFAULT_MAX_BLOCKING_THREADS)
}

// A missing file keeps encryption on; a malformed one stops writes instead of exposing
// data (a broken live edit serves its last good version).
pub fn read_settings(root: &Path) -> Result<Value> {
    match live::parsed_path(&settings_path(root), SETTINGS_LIMIT, parse) {
        Err(error) if live::missing(&error) => Ok(json!({})),
        other => other,
    }
}

/// A settings object whose encryption switch, when present, is a boolean.
pub fn parse(bytes: &[u8]) -> Result<Value> {
    let value: Value = serde_json::from_slice(bytes)?;
    check_values(&value)?;
    Ok(value)
}

/// Every value this module reads, checked by its own reader.
fn check_values(value: &Value) -> Result<()> {
    if !value.is_object() {
        return Err(anyhow!("storage-settings.json must be an object"));
    }
    admin_encryption_enabled(value)?;
    max_connected_users(value)?;
    max_open_groups(value)?;
    pool_connections(value)?;
    idle_seconds(value)?;
    connect_wait_ms(value)?;
    max_blocking_threads(value)?;
    deleted_session_retention_days(value)?;
    kept_record_limit(value)?;
    dictionary_budget(value)?;
    held_transaction_backtraces(value)?;
    Ok(())
}

/// STORAGE-SETTINGS-SAVE: the sections of the settings file and the keys this module reads in
/// each. Extend it together with the reader of a new key.
const KNOWN_KEYS: [(&str, &[&str]); 8] = [
    ("dictionaries", &["_instructions", "budget_bytes"]),
    ("admin_database_encryption", &["_instructions", "enabled"]),
    (
        "user_database_pools",
        &[
            "_instructions",
            "max_connected",
            "max_connections",
            "idle_seconds",
            "connect_wait_ms",
        ],
    ),
    (
        "account_database_pools",
        &["_instructions", "max_connected"],
    ),
    (
        "deleted_sessions",
        &[
            "_instructions",
            "retention_days",
            "count",
            "erase",
            "bring_back",
            "erase_per_day",
            "erase_per_pass",
            "copy_days",
        ],
    ),
    (
        "process",
        &["_instructions", "max_blocking_threads", "allocator"],
    ),
    (
        "kept_copies",
        &["_instructions", "budget_bytes", "record_limit_bytes"],
    ),
    (
        "diagnostics",
        &["_instructions", "held_transaction_backtraces"],
    ),
];

/// STORAGE-SETTINGS-SAVE: a whole settings file an administrator saves: every value valid as
/// [`parse`] checks it, and no section or key this module does not read, so a misspelled
/// setting is refused instead of being ignored. Reading the live file stays as lenient as
/// [`parse`].
pub fn validate(value: &Value) -> Result<()> {
    check_values(value)?;
    // Checked on save only: at start an invalid value keeps glibc's own (`start_allocator`)
    // and leaves the automatic release off (`start_auto_release`).
    allocator(value)?;
    wipe(value)?;
    auto_release(value)?;
    // On save only: the clean-up itself treats an invalid value as everything off.
    deleted_cleanup(value)?;
    let object = value
        .as_object()
        .ok_or_else(|| anyhow!("storage-settings.json must be an object"))?;
    for (section, entries) in object {
        if section == "_instructions" {
            continue;
        }
        let Some((_, keys)) = KNOWN_KEYS.iter().find(|(name, _)| name == section) else {
            return Err(anyhow!("Unknown storage setting {section}"));
        };
        let entries = entries
            .as_object()
            .ok_or_else(|| anyhow!("storage setting {section} must be an object"))?;
        if let Some(key) = entries.keys().find(|key| !keys.contains(&key.as_str())) {
            return Err(anyhow!("Unknown storage setting {section}.{key}"));
        }
    }
    Ok(())
}

/// KEPT-COPIES: bytes of decoded, counter-checked documents one process keeps
/// (`kept_copies.budget_bytes`, from [`crate::cache::DEFAULT_KEPT_RECORD_LIMIT`] up to
/// [`crate::cache::MAX_KEPT_BUDGET`]); absence keeps [`crate::cache::DEFAULT_KEPT_BUDGET`].
/// Serialized JSON bytes, not real memory: a decoded document takes several times that.
/// DICTIONARY-BOUND: bytes of loaded compression dictionaries one process keeps
/// (`dictionaries.budget_bytes`, 1 MiB to 1 GiB); absence keeps
/// [`crate::dictionary::DEFAULT_BUDGET`].
pub fn dictionary_budget(settings: &Value) -> Result<usize> {
    let Some(value) = settings.pointer("/dictionaries/budget_bytes") else {
        return Ok(crate::dictionary::DEFAULT_BUDGET);
    };
    value
        .as_u64()
        .and_then(|bytes| usize::try_from(bytes).ok())
        .filter(|bytes| ((1 << 20)..=(1 << 30)).contains(bytes))
        .ok_or_else(|| {
            anyhow!("storage-settings.json dictionaries.budget_bytes must be a whole number from 1048576 to 1073741824")
        })
}

/// HELD-WRITE-WATCH: whether connections keep the backtrace of the code that took them
/// (`diagnostics.held_transaction_backtraces`, see [`crate::held_writes`]); absence is off.
pub fn held_transaction_backtraces(settings: &Value) -> Result<bool> {
    match settings.pointer("/diagnostics/held_transaction_backtraces") {
        None => Ok(false),
        Some(value) => value.as_bool().ok_or_else(|| {
            anyhow!("storage-settings.json diagnostics.held_transaction_backtraces must be true or false")
        }),
    }
}

pub fn kept_budget(settings: &Value) -> Result<usize> {
    let Some(value) = settings.pointer("/kept_copies/budget_bytes") else {
        return Ok(crate::cache::DEFAULT_KEPT_BUDGET);
    };
    value
        .as_u64()
        .and_then(|bytes| usize::try_from(bytes).ok())
        .filter(|bytes| {
            (crate::cache::MIN_KEPT_RECORD_LIMIT..=crate::cache::MAX_KEPT_BUDGET).contains(bytes)
        })
        .ok_or_else(|| {
            anyhow!(
                "storage-settings.json kept_copies.budget_bytes must be an integer from {} to {}",
                crate::cache::MIN_KEPT_RECORD_LIMIT,
                crate::cache::MAX_KEPT_BUDGET
            )
        })
}

/// KEPT-COPIES: the largest single document kept (`kept_copies.record_limit_bytes`, from
/// [`crate::cache::MIN_KEPT_RECORD_LIMIT`] up to the budget); absence keeps
/// [`crate::cache::DEFAULT_KEPT_RECORD_LIMIT`], or the budget when that is smaller.
pub fn kept_record_limit(settings: &Value) -> Result<usize> {
    let budget = kept_budget(settings)?;
    let Some(value) = settings.pointer("/kept_copies/record_limit_bytes") else {
        return Ok(crate::cache::DEFAULT_KEPT_RECORD_LIMIT.min(budget));
    };
    value
        .as_u64()
        .and_then(|bytes| usize::try_from(bytes).ok())
        .filter(|bytes| (crate::cache::MIN_KEPT_RECORD_LIMIT..=budget).contains(bytes))
        .ok_or_else(|| {
            anyhow!(
                "storage-settings.json kept_copies.record_limit_bytes must be an integer from {} to budget_bytes ({budget})",
                crate::cache::MIN_KEPT_RECORD_LIMIT
            )
        })
}

/// The optional bound on account databases holding open connections at once
/// (`user_database_pools.max_connected`, at least [`crate::pool::MIN_CONNECTED_USERS`]);
/// absence keeps [`crate::pool::DEFAULT_MAX_CONNECTED_USERS`].
pub fn max_connected_users(settings: &Value) -> Result<usize> {
    let Some(value) = settings.pointer("/user_database_pools/max_connected") else {
        return Ok(crate::pool::DEFAULT_MAX_CONNECTED_USERS);
    };
    value
        .as_u64()
        .and_then(|limit| usize::try_from(limit).ok())
        .filter(|limit| *limit >= crate::pool::MIN_CONNECTED_USERS)
        .ok_or_else(|| {
            anyhow!(
                "storage-settings.json user_database_pools.max_connected must be an integer of at least {}",
                crate::pool::MIN_CONNECTED_USERS
            )
        })
}

/// How many clients' groups of accounts may be open at once
/// (`account_database_pools.max_connected`, within [`crate::pool::OPEN_GROUPS`]); absence keeps
/// the default.
pub fn max_open_groups(settings: &Value) -> Result<usize> {
    let Some(value) = settings.pointer("/account_database_pools/max_connected") else {
        return Ok(crate::pool::DEFAULT_MAX_OPEN_GROUPS);
    };
    value
        .as_u64()
        .and_then(|limit| usize::try_from(limit).ok())
        .filter(|limit| crate::pool::OPEN_GROUPS.contains(limit))
        .ok_or_else(|| {
            anyhow!(
                "storage-settings.json account_database_pools.max_connected must be an integer from {} to {}",
                crate::pool::OPEN_GROUPS.start(),
                crate::pool::OPEN_GROUPS.end()
            )
        })
}

/// Connections one account database may hold open (`user_database_pools.max_connections`,
/// 1 to [`crate::pool::MAX_POOL_CONNECTIONS`]); absence keeps the default.
pub fn pool_connections(settings: &Value) -> Result<u32> {
    let Some(value) = settings.pointer("/user_database_pools/max_connections") else {
        return Ok(crate::pool::DEFAULT_POOL_CONNECTIONS);
    };
    value
        .as_u64()
        .filter(|connections| (1..=u64::from(crate::pool::MAX_POOL_CONNECTIONS)).contains(connections))
        .map(|connections| connections as u32)
        .ok_or_else(|| {
            anyhow!(
                "storage-settings.json user_database_pools.max_connections must be an integer from 1 to {}",
                crate::pool::MAX_POOL_CONNECTIONS
            )
        })
}

/// Seconds an idle account connection stays open (`user_database_pools.idle_seconds`, 1–60);
/// absence keeps [`crate::pool::DEFAULT_IDLE_SECONDS`].
pub fn idle_seconds(settings: &Value) -> Result<u64> {
    let Some(value) = settings.pointer("/user_database_pools/idle_seconds") else {
        return Ok(crate::pool::DEFAULT_IDLE_SECONDS);
    };
    value
        .as_u64()
        .filter(|seconds| (1..=crate::pool::MAX_IDLE_SECONDS).contains(seconds))
        .ok_or_else(|| {
            anyhow!(
                "storage-settings.json user_database_pools.idle_seconds must be an integer from 1 to {}",
                crate::pool::MAX_IDLE_SECONDS
            )
        })
}

/// Milliseconds a request waits for a free account-database slot
/// (`user_database_pools.connect_wait_ms`, 0–10000); absence keeps the default.
pub fn connect_wait_ms(settings: &Value) -> Result<u64> {
    match settings.pointer("/user_database_pools/connect_wait_ms") {
        None => Ok(crate::pool::DEFAULT_CONNECT_WAIT_MS),
        Some(value) => value
            .as_u64()
            .filter(|millis| *millis <= crate::pool::MAX_CONNECT_WAIT_MS)
            .ok_or_else(|| anyhow!(
                "storage-settings.json user_database_pools.connect_wait_ms must be an integer from 0 to {}",
                crate::pool::MAX_CONNECT_WAIT_MS
            )),
    }
}

/// Threads the runtime may add for blocking work (`process.max_blocking_threads`, 8–256);
/// absence keeps [`DEFAULT_MAX_BLOCKING_THREADS`].
pub fn max_blocking_threads(settings: &Value) -> Result<usize> {
    match settings.pointer("/process/max_blocking_threads") {
        None => Ok(DEFAULT_MAX_BLOCKING_THREADS),
        Some(value) => value
            .as_u64()
            .and_then(|threads| usize::try_from(threads).ok())
            .filter(|threads| (8..=256).contains(threads))
            .ok_or_else(|| anyhow!(
                "storage-settings.json process.max_blocking_threads must be an integer from 8 to 256"
            )),
    }
}

/// MEMORY-BOUND: `process.allocator` as (arena_max, trim_threshold_bytes); absence, or 0 in
/// either, keeps glibc's own value. `arena_max` is 1 to 8 x this machine's processors (glibc's
/// own default), `trim_threshold_bytes` 64 KiB to 1 GiB; any other key in the section is refused.
pub fn allocator(settings: &Value) -> Result<(u64, u64)> {
    let Some(section) = settings.pointer("/process/allocator") else {
        return Ok((0, 0));
    };
    let entries = section
        .as_object()
        .ok_or_else(|| anyhow!("storage-settings.json process.allocator must be an object"))?;
    if let Some(key) = entries.keys().find(|key| {
        ![
            "arena_max",
            "trim_threshold_bytes",
            "auto_release",
            "perturb_byte",
            "wipe_on_free",
        ]
        .contains(&key.as_str())
    }) {
        return Err(anyhow!("Unknown storage setting process.allocator.{key}"));
    }
    let processors = std::thread::available_parallelism().map_or(1, |n| n.get() as u64);
    let number = |key: &str, low: u64, high: u64| {
        match section.get(key) {
        None => Ok(0),
        Some(value) => value
            .as_u64()
            .filter(|n| *n == 0 || (low..=high).contains(n))
            .ok_or_else(|| {
                anyhow!(
                    "storage-settings.json process.allocator.{key} must be 0 (glibc default) or a whole number from {low} to {high}"
                )
            }),
    }
    };
    Ok((
        number("arena_max", 1, 8 * processors)?,
        number("trim_threshold_bytes", 64 * 1024, 1 << 30)?,
    ))
}

/// MEMORY-SECRECY R3: `process.allocator` (wipe_on_free, perturb_byte); absence is (false, 0),
/// both off. `wipe_on_free` is true or false, `perturb_byte` 0 (off) to 255.
pub fn wipe(settings: &Value) -> Result<(bool, u64)> {
    let Some(section) = settings.pointer("/process/allocator") else {
        return Ok((false, 0));
    };
    let wipe_on_free = match section.get("wipe_on_free") {
        None => false,
        Some(value) => value.as_bool().ok_or_else(|| {
            anyhow!("storage-settings.json process.allocator.wipe_on_free must be true or false")
        })?,
    };
    let perturb_byte = match section.get("perturb_byte") {
        None => 0,
        Some(value) => value.as_u64().filter(|n| *n <= 255).ok_or_else(|| {
            anyhow!("storage-settings.json process.allocator.perturb_byte must be 0 (off) or a whole number from 1 to 255")
        })?,
    };
    Ok((wipe_on_free, perturb_byte))
}

/// [`wipe`] from the live settings file, read once at process start.
pub fn start_wipe(roots: &[PathBuf]) -> Result<(bool, u64)> {
    wipe(&read_live_settings_from(roots)?)
}

/// MEMORY-BOUND M1b: `process.allocator.auto_release` as (enabled, interval_seconds,
/// min_free_bytes); absence, of the section or of a key, is (false, 60, 256 MiB): off.
/// interval_seconds is 15-3600, min_free_bytes 16 MiB-4 GiB; any other key is refused.
pub fn auto_release(settings: &Value) -> Result<(bool, u64, u64)> {
    let Some(section) = settings.pointer("/process/allocator/auto_release") else {
        return Ok((false, 60, 256 << 20));
    };
    let entries = section.as_object().ok_or_else(|| {
        anyhow!("storage-settings.json process.allocator.auto_release must be an object")
    })?;
    if let Some(key) = entries
        .keys()
        .find(|key| !["enabled", "interval_seconds", "min_free_bytes"].contains(&key.as_str()))
    {
        return Err(anyhow!(
            "Unknown storage setting process.allocator.auto_release.{key}"
        ));
    }
    let enabled = match section.get("enabled") {
        None => false,
        Some(value) => value.as_bool().ok_or_else(|| {
            anyhow!("storage-settings.json process.allocator.auto_release.enabled must be true or false")
        })?,
    };
    let number = |key: &str, low: u64, high: u64, absent: u64| {
        match section.get(key) {
        None => Ok(absent),
        Some(value) => value
            .as_u64()
            .filter(|n| (low..=high).contains(n))
            .ok_or_else(|| {
                anyhow!(
                    "storage-settings.json process.allocator.auto_release.{key} must be a whole number from {low} to {high}"
                )
            }),
    }
    };
    Ok((
        enabled,
        number("interval_seconds", 15, 3600, 60)?,
        number("min_free_bytes", 16 << 20, 4 << 30, 256 << 20)?,
    ))
}

/// MEMORY-BOUND M1b: the automatic release setting at process start; an error to log (the
/// release then stays off) when the file or the value is invalid.
pub fn start_auto_release(roots: &[PathBuf]) -> Result<(bool, u64, u64)> {
    auto_release(&read_live_settings_from(roots)?)
}

/// MEMORY-BOUND: the allocator setting at process start, read like
/// [`start_blocking_threads`]: (0, 0) when the file is missing, and an error to log when the
/// file or the value is invalid (the process then keeps glibc's values).
pub fn start_allocator(roots: &[PathBuf]) -> Result<(u64, u64)> {
    allocator(&read_live_settings_from(roots)?)
}

/// Runtime blocking threads unless the settings say otherwise.
pub const DEFAULT_MAX_BLOCKING_THREADS: usize = 64;

/// Days the Main Notes copy a permanently deleted chat left behind stays at least
/// (`deleted_sessions.retention_days`, at least 1); absence keeps
/// [`DEFAULT_DELETED_SESSION_RETENTION_DAYS`].
pub fn deleted_session_retention_days(settings: &Value) -> Result<u64> {
    let Some(value) = settings.pointer("/deleted_sessions/retention_days") else {
        return Ok(DEFAULT_DELETED_SESSION_RETENTION_DAYS);
    };
    value.as_u64().filter(|days| *days >= 1).ok_or_else(|| {
        anyhow!("storage-settings.json deleted_sessions.retention_days must be an integer of at least 1")
    })
}

/// Retention of deleted chats' Main Notes copies unless the settings say otherwise.
pub const DEFAULT_DELETED_SESSION_RETENTION_DAYS: u64 = 30;

/// The clean-up of the Main Notes copies permanently deleted chats left behind
/// (`deleted_sessions`). The default is everything off.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DeletedCleanup {
    /// Log once a day how much there is, in numbers only.
    pub count: bool,
    /// Erase what is past its time; an erased copy can be brought back for `copy_days`.
    pub erase: bool,
    /// Put the kept copies back; nothing is erased meanwhile.
    pub bring_back: bool,
    pub retention_days: u64,
    /// Most chats cleaned per account and day, and in one pass.
    pub erase_per_day: u64,
    pub erase_per_pass: u64,
    /// Days a copy of the erased records stays in the account's database.
    pub copy_days: u64,
}

/// Reads [`DeletedCleanup`]. An absent switch is off.
pub fn deleted_cleanup(settings: &Value) -> Result<DeletedCleanup> {
    let section = &settings["deleted_sessions"];
    let switch = |key: &str| match section.get(key) {
        None => Ok(false),
        Some(value) => value.as_bool().ok_or_else(|| {
            anyhow!("storage-settings.json deleted_sessions.{key} must be true or false")
        }),
    };
    let number = |key: &str, absent: u64, high: u64| {
        match section.get(key) {
        None => Ok(absent),
        Some(value) => value
            .as_u64()
            .filter(|n| (1..=high).contains(n))
            .ok_or_else(|| {
                anyhow!("storage-settings.json deleted_sessions.{key} must be a whole number from 1 to {high}")
            }),
    }
    };
    Ok(DeletedCleanup {
        count: switch("count")?,
        erase: switch("erase")?,
        bring_back: switch("bring_back")?,
        retention_days: deleted_session_retention_days(settings)?,
        erase_per_day: number("erase_per_day", 200, 10_000)?,
        erase_per_pass: number("erase_per_pass", 10, 100)?,
        copy_days: number("copy_days", 14, 90)?,
    })
}

/// [`deleted_cleanup`] of the settings file as it is right now. Unlike [`read_settings`] it
/// never falls back to the last good version: a broken file must not keep erasing on.
pub fn current_deleted_cleanup(root: &Path) -> Result<DeletedCleanup> {
    // Only the first root: a release's older copy must not stand in for a removed file.
    let file = if live::writable() {
        let Some(root) = live::roots().into_iter().next() else {
            return Ok(DeletedCleanup::default());
        };
        root.join(LIVE_SETTINGS)
    } else {
        settings_path(root)
    };
    match std::fs::read(file) {
        Ok(bytes) => deleted_cleanup(&parse(&bytes)?),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(DeletedCleanup::default()),
        Err(error) => Err(error.into()),
    }
}

/// Validate the optional administrator encryption switch; absence keeps encryption enabled.
pub fn admin_encryption_enabled(settings: &Value) -> Result<bool> {
    match settings.get("admin_database_encryption") {
        None => Ok(true),
        Some(value) => value["enabled"].as_bool().ok_or_else(|| {
            anyhow!("storage-settings.json requires admin_database_encryption.enabled boolean")
        }),
    }
}
