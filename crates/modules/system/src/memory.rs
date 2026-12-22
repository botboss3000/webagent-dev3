//! MEMORY-BOUND (API memory build M1): this process's allocator and container memory, the
//! allocator setting applied at process start, the administrator's release of free allocator
//! memory, and the rule of the memory alert. Content-free numbers only.
//!
//! The allocator figures come from glibc (`mallinfo2`) and exist only on Linux with glibc (the
//! release images); elsewhere they are `None` and the setting is not applied.
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// glibc's own figures for this process, in bytes, summed over every arena.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Allocator {
    /// Taken from the system by the arenas (`arena`).
    pub taken: u64,
    /// In use by the program (`uordblks`).
    pub in_use: u64,
    /// Free inside the arenas, kept by the allocator (`fordblks`).
    pub free: u64,
    /// Large blocks mapped on their own (`hblkhd`).
    pub mapped: u64,
}

impl Allocator {
    /// What the program holds: in use plus the large blocks mapped on their own (those are in
    /// the process's `RssAnon` but not in `uordblks`).
    pub fn held(self) -> u64 {
        self.in_use.saturating_add(self.mapped)
    }

    fn to_value(self) -> Value {
        json!({"taken": self.taken, "in_use": self.in_use, "free": self.free, "mapped": self.mapped})
    }
}

/// glibc's figures now. Takes each arena's lock briefly: call it from the Capacity answer, the
/// administrator's release or [`allocator_every`], never per request.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
pub fn allocator() -> Option<Allocator> {
    // SAFETY: `mallinfo2` takes no argument and returns a plain struct by value; it only reads
    // the allocator's statistics under the allocator's own locks (glibc 2.33 or later; the
    // release images run 2.36).
    let info = unsafe { libc::mallinfo2() };
    let bytes = |n: usize| u64::try_from(n).unwrap_or(u64::MAX);
    Some(Allocator {
        taken: bytes(info.arena),
        in_use: bytes(info.uordblks),
        free: bytes(info.fordblks),
        mapped: bytes(info.hblkhd),
    })
}

/// No glibc: no allocator figures.
#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
pub fn allocator() -> Option<Allocator> {
    None
}

/// [`allocator`] at most once per `interval`; the figures of the last read in between.
pub fn allocator_every(interval: Duration) -> Option<Allocator> {
    /// When the figures were last read, and what they were.
    type LastRead = Option<(Instant, Option<Allocator>)>;
    static LAST: OnceLock<Mutex<LastRead>> = OnceLock::new();
    let mut last = LAST
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((at, figures)) = *last {
        if at.elapsed() < interval {
            return figures;
        }
    }
    let figures = allocator();
    *last = Some((Instant::now(), figures));
    figures
}

/// This process's container memory from its own cgroup files, in bytes; `None` where a file
/// could not be read (or `memory.max` says `max`, no limit).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Container {
    pub current: Option<u64>,
    pub max: Option<u64>,
    /// Program memory (`anon` in `memory.stat`): what the alert compares with the limit.
    pub anon: Option<u64>,
    /// File pages the kernel can drop first (`inactive_file`).
    pub inactive_file: Option<u64>,
}

impl Container {
    fn to_value(self) -> Value {
        json!({"current": self.current, "max": self.max, "anon": self.anon,
            "inactive_file": self.inactive_file})
    }
}

/// The value of `key` in a `memory.stat` text ("key value" lines).
pub fn stat_value(text: &str, key: &str) -> Option<u64> {
    text.lines().find_map(|line| {
        let (name, value) = line.split_once(' ')?;
        (name == key).then(|| value.trim().parse().ok()).flatten()
    })
}

/// A cgroup number file's value; `max` (no limit) and unreadable text are `None`.
pub fn limit_value(text: &str) -> Option<u64> {
    text.trim().parse().ok()
}

/// Read this process's container memory (the container's cgroup namespace shows it at
/// `/sys/fs/cgroup`). Blocking file reads: call off the async executor.
pub fn container() -> Container {
    let read = |name: &str| std::fs::read_to_string(format!("/sys/fs/cgroup/{name}")).ok();
    let stat = read("memory.stat").unwrap_or_default();
    Container {
        current: read("memory.current").as_deref().and_then(limit_value),
        max: read("memory.max").as_deref().and_then(limit_value),
        anon: stat_value(&stat, "anon"),
        inactive_file: stat_value(&stat, "inactive_file"),
    }
}

/// MEMORY-BOUND M1c: this process's own program memory in bytes (`RssAnon` in
/// `/proc/self/status`); `None` when it cannot be read. A loop container holds every loop
/// process, so the container's `anon` is not one process's figure; this is.
pub fn process_anon() -> Option<u64> {
    rss_anon(&std::fs::read_to_string("/proc/self/status").ok()?)
}

/// The `RssAnon:` line of a `/proc/<pid>/status` text, in bytes (the file gives kB).
pub fn rss_anon(status: &str) -> Option<u64> {
    status.lines().find_map(|line| {
        let rest = line.strip_prefix("RssAnon:")?;
        let mut words = rest.split_whitespace();
        let kib: u64 = words.next()?.parse().ok()?;
        (words.next() == Some("kB")).then(|| kib.saturating_mul(1024))
    })
}

/// The memory part of a counters row or the Capacity answer: container figures, allocator
/// figures (or `null`) and when they were read (seconds since the epoch).
pub fn report(container: Container, allocator: Option<Allocator>, at: u64) -> Value {
    json!({"container": container.to_value(),
        "allocator": allocator.map(Allocator::to_value),
        "allocator_setting": allocator_in_force().to_value(),
        "process": {"anon": process_anon()},
        "auto_release": auto_release_report(),
        "at": at})
}

/// `process.allocator` in the storage settings: 0 keeps glibc's own value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AllocatorSetting {
    /// Most allocator arenas (`M_ARENA_MAX`); 0 = glibc default (8 x processors).
    pub arena_max: u64,
    /// Free bytes at the top of an arena before it is given back (`M_TRIM_THRESHOLD`); 0 =
    /// glibc's dynamic default.
    pub trim_threshold_bytes: u64,
    /// MEMORY-SECRECY R3 option A: glibc fills freed chunks with this byte and new ones with its
    /// complement (`M_PERTURB`); 0 = off. Blocks in glibc's per-thread cache escape it.
    pub perturb_byte: u64,
    /// MEMORY-SECRECY R3 option B: every freed Rust heap block is zeroed before it goes back
    /// ([`crate::wipe`]).
    pub wipe_on_free: bool,
}

impl AllocatorSetting {
    /// The setting as the Capacity answer shows it: 0 keeps glibc's own value.
    fn to_value(self) -> Value {
        json!({"arena_max": self.arena_max, "trim_threshold_bytes": self.trim_threshold_bytes,
            "perturb_byte": self.perturb_byte, "wipe_on_free": self.wipe_on_free})
    }
}

/// What `apply` really changed in this process (0 = glibc's own value), set once at start.
static ALLOCATOR_IN_FORCE: Mutex<AllocatorSetting> = Mutex::new(AllocatorSetting {
    arena_max: 0,
    trim_threshold_bytes: 0,
    perturb_byte: 0,
    wipe_on_free: false,
});

/// Record what this process runs with; values glibc refused stay 0.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn record_in_force(setting: AllocatorSetting) {
    *ALLOCATOR_IN_FORCE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = setting;
}

/// The allocator setting this process applied at its start (glibc's own values when the file
/// was missing or invalid, or glibc refused a value).
pub fn allocator_in_force() -> AllocatorSetting {
    *ALLOCATOR_IN_FORCE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// glibc's `M_PERTURB` (`malloc.h`), not exported by every `libc` crate version.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
const M_PERTURB: libc::c_int = -6;

/// Apply `setting` with `mallopt` and switch the freed-block wipe. Call it first in `main`,
/// before any thread or runtime exists (arenas made earlier keep glibc's values). Returns what
/// could not be applied.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
pub fn apply(setting: AllocatorSetting) -> Result<(), String> {
    crate::wipe::switch(setting.wipe_on_free);
    let mut refused = Vec::new();
    for (name, parameter, value) in [
        ("arena_max", libc::M_ARENA_MAX, setting.arena_max),
        (
            "trim_threshold_bytes",
            libc::M_TRIM_THRESHOLD,
            setting.trim_threshold_bytes,
        ),
        ("perturb_byte", M_PERTURB, setting.perturb_byte),
    ] {
        if value == 0 {
            continue;
        }
        let Ok(value) = libc::c_int::try_from(value) else {
            refused.push(name);
            continue;
        };
        // SAFETY: `mallopt` only changes the allocator's tuning parameters; it is called here
        // from `main` before any other thread exists, as glibc requires for these.
        if unsafe { libc::mallopt(parameter, value) } != 1 {
            refused.push(name);
        }
    }
    record_in_force(AllocatorSetting {
        arena_max: if refused.contains(&"arena_max") {
            0
        } else {
            setting.arena_max
        },
        trim_threshold_bytes: if refused.contains(&"trim_threshold_bytes") {
            0
        } else {
            setting.trim_threshold_bytes
        },
        perturb_byte: if refused.contains(&"perturb_byte") {
            0
        } else {
            setting.perturb_byte
        },
        wipe_on_free: crate::wipe::is_on(),
    });
    if refused.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "allocator setting not applied: {}",
            refused.join(", ")
        ))
    }
}

/// No glibc: nothing to apply; a non-zero setting is reported as not applied.
#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
pub fn apply(setting: AllocatorSetting) -> Result<(), String> {
    // The wipe is ours, not glibc's: it works on every platform.
    crate::wipe::switch(setting.wipe_on_free);
    *ALLOCATOR_IN_FORCE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = AllocatorSetting {
        wipe_on_free: setting.wipe_on_free,
        ..AllocatorSetting::default()
    };
    if setting
        == (AllocatorSetting {
            wipe_on_free: setting.wipe_on_free,
            ..AllocatorSetting::default()
        })
    {
        Ok(())
    } else {
        Err("allocator setting not applied: no glibc on this platform".into())
    }
}

/// The administrator's release: give free allocator memory back to the system
/// (`malloc_trim(0)`) and report program memory and allocator figures before and after.
/// Walks every arena (tens of milliseconds): call off the async executor, never automatically.
pub fn release_free() -> Value {
    let before = (container().anon, allocator());
    let released = trim();
    let after = (container().anon, allocator());
    json!({
        "released": released,
        "before": {"anon": before.0, "allocator": before.1.map(Allocator::to_value)},
        "after": {"anon": after.0, "allocator": after.1.map(Allocator::to_value)},
    })
}

/// `malloc_trim(0)`: give the arenas' free pages back to the system; true when some were.
fn trim() -> bool {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: `malloc_trim` takes a padding size and only returns free pages of the arenas to
    // the system under the allocator's own locks; memory in use is not touched.
    let released = unsafe { libc::malloc_trim(0) } == 1;
    #[cfg(not(all(target_os = "linux", target_env = "gnu")))]
    let released = false;
    released
}

/// MEMORY-BOUND M1b: `process.allocator.auto_release` in the storage settings, read once at
/// process start. Off unless the file switches it on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AutoRelease {
    pub enabled: bool,
    /// How often the kept free memory is looked at (15-3600 s).
    pub interval_seconds: u64,
    /// Program memory minus the allocator's memory in use from which free memory is given back.
    pub min_free_bytes: u64,
}

/// The setting when the file has none, or an invalid one: off.
pub const AUTO_RELEASE_OFF: AutoRelease = AutoRelease {
    enabled: false,
    interval_seconds: 60,
    min_free_bytes: 256 << 20,
};

static AUTO_RELEASE: Mutex<AutoRelease> = Mutex::new(AUTO_RELEASE_OFF);
static AUTO_RELEASE_TASK: AtomicBool = AtomicBool::new(false);
static RELEASES: AtomicU64 = AtomicU64::new(0);
static LAST_RELEASE_AT: AtomicU64 = AtomicU64::new(0);
static LAST_GIVEN_BACK: AtomicU64 = AtomicU64::new(0);
static LONGEST_MS: AtomicU64 = AtomicU64::new(0);

/// Record the setting read at start (`main`).
pub fn set_auto_release(setting: AutoRelease) {
    *AUTO_RELEASE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = setting;
}

/// The setting in force in this process.
pub fn auto_release() -> AutoRelease {
    *AUTO_RELEASE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// True for the first caller only: a process that runs both the API and a loop starts one
/// release task, so two releases never run at once.
pub fn claim_auto_release_task() -> bool {
    !AUTO_RELEASE_TASK.swap(true, Ordering::AcqRel)
}

/// When the automatic release gives free memory back, driven by the caller's clock (seconds)
/// so tests use a fake one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Releaser {
    last_check: Option<u64>,
}

impl Releaser {
    /// Whether to release now: on, at least `interval_seconds` since the last check, and
    /// program memory (`anon`) minus the allocator's memory in use at or above
    /// `min_free_bytes`. A missing number never releases.
    pub fn decide(
        &mut self,
        now: u64,
        setting: AutoRelease,
        anon: Option<u64>,
        in_use: Option<u64>,
    ) -> bool {
        if !setting.enabled {
            return false;
        }
        if self
            .last_check
            .is_some_and(|last| now.saturating_sub(last) < setting.interval_seconds)
        {
            return false;
        }
        self.last_check = Some(now);
        match (anon, in_use) {
            (Some(anon), Some(in_use)) => anon.saturating_sub(in_use) >= setting.min_free_bytes,
            _ => false,
        }
    }
}

/// One automatic check at `now` (blocking: reads the cgroup, takes the arenas' locks; call it
/// off the async executor, from the one release task). Releases when `releaser` says so and
/// records the counters.
pub fn auto_release_step(releaser: &mut Releaser, now: u64) {
    let setting = auto_release();
    if !setting.enabled {
        return;
    }
    // This process's own program memory, never the container's (M1c); unreadable = no release.
    let anon = process_anon();
    let in_use = allocator().map(Allocator::held);
    if !releaser.decide(now, setting, anon, in_use) {
        return;
    }
    let started = Instant::now();
    trim();
    let took = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    let after = process_anon();
    RELEASES.fetch_add(1, Ordering::Relaxed);
    LAST_RELEASE_AT.store(now, Ordering::Relaxed);
    LAST_GIVEN_BACK.store(
        anon.zip(after)
            .map_or(0, |(before, after)| before.saturating_sub(after)),
        Ordering::Relaxed,
    );
    LONGEST_MS.fetch_max(took, Ordering::Relaxed);
}

/// The automatic release's setting and counters since this process started.
pub fn auto_release_report() -> Value {
    let setting = auto_release();
    let load = |counter: &AtomicU64| counter.load(Ordering::Relaxed);
    json!({"enabled": setting.enabled, "interval_seconds": setting.interval_seconds,
        "min_free_bytes": setting.min_free_bytes, "releases": load(&RELEASES),
        "last_release_at": load(&LAST_RELEASE_AT), "last_given_back_bytes": load(&LAST_GIVEN_BACK),
        "longest_ms": load(&LONGEST_MS)})
}

/// The allocator values the settings file holds now, read the way a starting process reads
/// them: an invalid or missing section is glibc's own values with the release off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileSetting {
    pub allocator: AllocatorSetting,
    pub auto_release: AutoRelease,
}

/// The settings file's values as the Capacity answer shows them, beside each process's own.
pub fn file_report(file: FileSetting) -> Value {
    json!({"allocator_setting": file.allocator.to_value(),
        "auto_release": {"enabled": file.auto_release.enabled,
            "interval_seconds": file.auto_release.interval_seconds,
            "min_free_bytes": file.auto_release.min_free_bytes}})
}

/// Whether a process's `report` (its values from its start) differs from the file now, so the
/// file "takes effect at next restart": any allocator value, the release switch, and, while the
/// release is on, its interval and threshold. `None` when the report carries no setting (a
/// process started before it was reported, or an unreadable row).
pub fn restart_pending(report: &Value, file: FileSetting) -> Option<bool> {
    let number = |value: &Value| value.as_u64();
    let allocator = report.get("allocator_setting")?;
    let release = report.get("auto_release")?;
    let running = (
        number(&allocator["arena_max"])?,
        number(&allocator["trim_threshold_bytes"])?,
        release["enabled"].as_bool()?,
    );
    let wanted = (
        file.allocator.arena_max,
        file.allocator.trim_threshold_bytes,
        file.auto_release.enabled,
    );
    // A process started before these two were reported ran with both off.
    let wipe_running = (
        allocator
            .get("perturb_byte")
            .map_or(Some(0), Value::as_u64)?,
        allocator
            .get("wipe_on_free")
            .map_or(Some(false), Value::as_bool)?,
    );
    if running != wanted
        || wipe_running != (file.allocator.perturb_byte, file.allocator.wipe_on_free)
    {
        return Some(true);
    }
    if !running.2 {
        return Some(false);
    }
    Some(
        number(&release["interval_seconds"])? != file.auto_release.interval_seconds
            || number(&release["min_free_bytes"])? != file.auto_release.min_free_bytes,
    )
}

/// When the memory alert is raised and cleared (`config/system/capacity.json`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AlertRule {
    /// Program memory as a percent of the container limit at which the alert is raised.
    pub alert_percent: u64,
    /// The percent below which a raised alert is cleared (and can be raised again).
    pub clear_percent: u64,
    /// How long memory must stay at or above `alert_percent` before the alert is raised.
    pub alert_seconds: u64,
}

/// The shipped values, used when the live file cannot be read.
pub const SHIPPED_ALERT: AlertRule = AlertRule {
    alert_percent: 80,
    clear_percent: 70,
    alert_seconds: 60,
};

impl AlertRule {
    /// The three values from the Capacity thresholds file; a missing key keeps the shipped
    /// value. Refused: a value outside its range, or a clear value not below the alert value.
    pub fn parse(settings: &Value) -> Result<Self, String> {
        let number = |key: &str, low: u64, high: u64, shipped: u64| match settings.get(key) {
            None => Ok(shipped),
            Some(value) => value
                .as_u64()
                .filter(|n| (low..=high).contains(n))
                .ok_or_else(|| format!("{key} must be a whole number from {low} to {high}")),
        };
        let rule = Self {
            alert_percent: number("memory_alert_percent", 50, 99, SHIPPED_ALERT.alert_percent)?,
            clear_percent: number("memory_clear_percent", 10, 98, SHIPPED_ALERT.clear_percent)?,
            alert_seconds: number(
                "memory_alert_seconds",
                15,
                3600,
                SHIPPED_ALERT.alert_seconds,
            )?,
        };
        if rule.clear_percent >= rule.alert_percent {
            return Err("memory_clear_percent must be below memory_alert_percent".into());
        }
        Ok(rule)
    }
}

/// What one observation changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    /// Raise one alert now.
    Raise,
    /// A raised alert cleared; the next crossing raises again.
    Clear,
}

/// The memory alert of one container (API or loop), driven by observations with their time,
/// so tests use a fake clock. A missing sample (unreadable file, no limit, a missing or stale
/// loop row) raises nothing and clears nothing; it only restarts the time above the limit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Watch {
    above_since: Option<u64>,
    raised: bool,
}

impl Watch {
    /// One observation at `now` (seconds): program memory `anon` against the limit `max`.
    pub fn observe(
        &mut self,
        sample: Option<(u64, u64)>,
        now: u64,
        rule: AlertRule,
    ) -> Option<Change> {
        let Some((anon, max)) = sample.filter(|(_, max)| *max > 0) else {
            self.above_since = None;
            return None;
        };
        let percent = u128::from(anon) * 100 / u128::from(max);
        if self.raised {
            if percent < u128::from(rule.clear_percent) {
                self.raised = false;
                self.above_since = None;
                return Some(Change::Clear);
            }
            return None;
        }
        if percent < u128::from(rule.alert_percent) {
            self.above_since = None;
            return None;
        }
        let since = *self.above_since.get_or_insert(now);
        if now.saturating_sub(since) >= rule.alert_seconds {
            self.raised = true;
            return Some(Change::Raise);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RULE: AlertRule = SHIPPED_ALERT;
    const GIB: u64 = 1 << 30;

    #[test]
    fn alert_is_raised_after_the_time_above_and_cleared_below_the_clear_value() {
        let mut watch = Watch::default();
        let high = Some((GIB * 85 / 100, GIB));
        assert_eq!(watch.observe(high, 1000, RULE), None);
        assert_eq!(watch.observe(high, 1059, RULE), None);
        assert_eq!(watch.observe(high, 1060, RULE), Some(Change::Raise));
        // Raised once: staying high raises nothing more; 75 % is above the clear value.
        assert_eq!(watch.observe(high, 2000, RULE), None);
        assert_eq!(watch.observe(Some((GIB * 75 / 100, GIB)), 2015, RULE), None);
        assert_eq!(
            watch.observe(Some((GIB * 60 / 100, GIB)), 2030, RULE),
            Some(Change::Clear)
        );
        // Re-armed: a new crossing needs its own 60 s.
        assert_eq!(watch.observe(high, 2045, RULE), None);
        assert_eq!(watch.observe(high, 2105, RULE), Some(Change::Raise));
    }

    #[test]
    fn a_dip_or_a_missing_sample_restarts_the_time_and_never_raises() {
        let mut watch = Watch::default();
        let high = Some((GIB * 90 / 100, GIB));
        assert_eq!(watch.observe(high, 0, RULE), None);
        assert_eq!(watch.observe(Some((GIB / 2, GIB)), 30, RULE), None);
        assert_eq!(watch.observe(high, 45, RULE), None);
        assert_eq!(watch.observe(None, 60, RULE), None);
        assert_eq!(watch.observe(Some((GIB, 0)), 75, RULE), None);
        assert_eq!(watch.observe(high, 90, RULE), None);
        assert_eq!(watch.observe(high, 149, RULE), None);
        assert_eq!(watch.observe(high, 150, RULE), Some(Change::Raise));
        // A missing sample while raised neither clears nor raises again.
        assert_eq!(watch.observe(None, 160, RULE), None);
        assert_eq!(watch.observe(high, 400, RULE), None);
    }

    #[test]
    fn alert_rule_bounds_and_order_are_checked() {
        assert_eq!(AlertRule::parse(&json!({})), Ok(SHIPPED_ALERT));
        let rule = AlertRule::parse(
            &json!({"memory_alert_percent": 90, "memory_clear_percent": 80,
            "memory_alert_seconds": 120}),
        )
        .unwrap();
        assert_eq!(
            (rule.alert_percent, rule.clear_percent, rule.alert_seconds),
            (90, 80, 120)
        );
        for bad in [
            json!({"memory_alert_percent": 70}),
            json!({"memory_alert_percent": 80, "memory_clear_percent": 80}),
            json!({"memory_alert_percent": 100}),
            json!({"memory_clear_percent": 5}),
            json!({"memory_alert_seconds": 10}),
            json!({"memory_alert_percent": "80"}),
        ] {
            assert!(AlertRule::parse(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn cgroup_files_parse() {
        let stat = "anon 1453000000\nfile 500\ninactive_file 120\nanon_thp 0\n";
        assert_eq!(stat_value(stat, "anon"), Some(1_453_000_000));
        assert_eq!(stat_value(stat, "inactive_file"), Some(120));
        assert_eq!(stat_value(stat, "active_file"), None);
        assert_eq!(limit_value("2147483648\n"), Some(2_147_483_648));
        assert_eq!(limit_value("max\n"), None);
    }

    /// The allocator figures of this test process are real numbers; the reads are cached.
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    #[test]
    fn allocator_figures_are_read() {
        let kept: Vec<Vec<u8>> = (0..64).map(|_| vec![1u8; 4096]).collect();
        let figures = allocator().unwrap();
        assert!(figures.in_use > 0 && figures.taken > 0, "{figures:?}");
        assert!(
            figures.in_use <= figures.taken + figures.mapped,
            "{figures:?}"
        );
        let first = allocator_every(Duration::from_secs(3600));
        assert_eq!(allocator_every(Duration::from_secs(3600)), first);
        drop(kept);
        let report = report(Container::default(), Some(figures), 7);
        assert_eq!(report["allocator"]["in_use"], json!(figures.in_use));
        assert_eq!(report["container"]["anon"], Value::Null);
        assert_eq!(report["at"], 7);
    }

    /// M1b: off never releases; below the threshold nothing; the interval holds between
    /// checks; a missing number never releases.
    #[test]
    fn automatic_release_follows_its_setting_and_interval() {
        const MIB: u64 = 1 << 20;
        let on = AutoRelease {
            enabled: true,
            interval_seconds: 60,
            min_free_bytes: 256 * MIB,
        };
        let mut releaser = Releaser::default();
        assert!(!releaser.decide(0, AUTO_RELEASE_OFF, Some(4096 * MIB), Some(MIB)));
        assert!(!releaser.decide(0, on, Some(300 * MIB), Some(100 * MIB)));
        // The check at 0 counts: 59 s later is too early even with plenty kept free.
        assert!(!releaser.decide(59, on, Some(2000 * MIB), Some(100 * MIB)));
        assert!(releaser.decide(60, on, Some(2000 * MIB), Some(100 * MIB)));
        assert!(!releaser.decide(100, on, Some(2000 * MIB), Some(100 * MIB)));
        assert!(!releaser.decide(120, on, None, Some(100 * MIB)));
        assert!(!releaser.decide(180, on, Some(2000 * MIB), None));
        assert!(releaser.decide(240, on, Some(356 * MIB), Some(100 * MIB)));
        assert!(!releaser.decide(300, on, Some(50 * MIB), Some(100 * MIB)));
        // M1c: large mapped blocks count as held. 600 MiB of program memory with 100 MiB in use
        // and 300 MiB mapped keeps 200 MiB free: below 256 MiB, so no release.
        let figures = Allocator {
            taken: 150 * MIB,
            in_use: 100 * MIB,
            free: 50 * MIB,
            mapped: 300 * MIB,
        };
        assert_eq!(figures.held(), 400 * MIB);
        assert!(!releaser.decide(360, on, Some(600 * MIB), Some(figures.held())));
        assert!(releaser.decide(420, on, Some(600 * MIB), Some(figures.in_use)));
    }

    #[test]
    fn the_release_task_is_claimed_once_and_reported_off_by_default() {
        assert_eq!(auto_release(), AUTO_RELEASE_OFF);
        assert_eq!(auto_release_report()["enabled"], false);
        let first = claim_auto_release_task();
        assert!(!claim_auto_release_task());
        let _ = first;
    }

    /// M1c: the process's own program memory comes from `RssAnon` in kB; anything else is none.
    #[test]
    fn the_process_program_memory_is_read_from_rss_anon() {
        let status =
            "Name:\twebagent-v3\nVmRSS:\t  900000 kB\nRssAnon:\t  716800 kB\nRssFile:\t 1000 kB\n";
        assert_eq!(rss_anon(status), Some(716_800 * 1024));
        assert_eq!(rss_anon("Name:\tx\nVmRSS:\t1 kB\n"), None);
        assert_eq!(rss_anon("RssAnon:\t12 MB\n"), None);
        assert_eq!(rss_anon("RssAnon:\tmany kB\n"), None);
        #[cfg(target_os = "linux")]
        assert!(process_anon().is_some_and(|bytes| bytes > 0));
    }

    /// The Capacity page's "takes effect at next restart" marker: only a difference that would
    /// change what the process does counts, and a row without the setting says nothing.
    #[test]
    fn a_changed_file_is_a_pending_restart_only_when_it_would_change_the_process() {
        const MIB: u64 = 1 << 20;
        let file = |arena_max, trim, enabled, interval, min_free| FileSetting {
            allocator: AllocatorSetting {
                arena_max,
                trim_threshold_bytes: trim,
                ..AllocatorSetting::default()
            },
            auto_release: AutoRelease {
                enabled,
                interval_seconds: interval,
                min_free_bytes: min_free,
            },
        };
        let report = |arena_max: u64, trim: u64, enabled: bool, interval: u64, min_free: u64| {
            json!({"allocator_setting": {"arena_max": arena_max, "trim_threshold_bytes": trim},
                "auto_release": {"enabled": enabled, "interval_seconds": interval,
                    "min_free_bytes": min_free}})
        };
        let running = report(0, 32 * MIB, true, 300, 1024 * MIB);
        assert_eq!(
            restart_pending(&running, file(0, 32 * MIB, true, 300, 1024 * MIB)),
            Some(false)
        );
        for changed in [
            file(2, 32 * MIB, true, 300, 1024 * MIB),
            file(0, 0, true, 300, 1024 * MIB),
            file(0, 32 * MIB, false, 300, 1024 * MIB),
            file(0, 32 * MIB, true, 60, 1024 * MIB),
            file(0, 32 * MIB, true, 300, 256 * MIB),
        ] {
            assert_eq!(restart_pending(&running, changed), Some(true));
        }
        // Off in the process: the interval and threshold in the file change nothing.
        let off = report(0, 32 * MIB, false, 60, 256 * MIB);
        assert_eq!(
            restart_pending(&off, file(0, 32 * MIB, false, 300, 1024 * MIB)),
            Some(false)
        );
        assert_eq!(
            restart_pending(&off, file(0, 32 * MIB, true, 60, 256 * MIB)),
            Some(true)
        );
        // The wipe settings count; a row from before they were reported ran with both off.
        let mut wiping = file(0, 32 * MIB, true, 300, 1024 * MIB);
        wiping.allocator.wipe_on_free = true;
        assert_eq!(restart_pending(&running, wiping), Some(true));
        wiping.allocator.wipe_on_free = false;
        wiping.allocator.perturb_byte = 0x5a;
        assert_eq!(restart_pending(&running, wiping), Some(true));
        let mut reported = running.clone();
        reported["allocator_setting"]["perturb_byte"] = json!(0x5a);
        assert_eq!(restart_pending(&reported, wiping), Some(false));
        // A report without the setting, or with a damaged one, is not guessed at.
        assert_eq!(
            restart_pending(&json!({}), file(0, 0, false, 60, 256 * MIB)),
            None
        );
        assert_eq!(
            restart_pending(
                &json!({"allocator_setting": {"arena_max": "many"}, "auto_release": {}}),
                file(0, 0, false, 60, 256 * MIB)
            ),
            None
        );
    }

    #[test]
    fn the_file_report_shows_the_values_a_new_process_would_start_with() {
        let shown = file_report(FileSetting {
            allocator: AllocatorSetting {
                arena_max: 2,
                trim_threshold_bytes: 33_554_432,
                ..AllocatorSetting::default()
            },
            auto_release: AUTO_RELEASE_OFF,
        });
        assert_eq!(
            shown,
            json!({"allocator_setting": {"arena_max": 2, "trim_threshold_bytes": 33_554_432,
                    "perturb_byte": 0, "wipe_on_free": false},
                "auto_release": {"enabled": false, "interval_seconds": 60,
                    "min_free_bytes": 268_435_456}})
        );
    }

    #[test]
    fn the_report_names_the_allocator_setting_in_force() {
        let answer = report(Container::default(), None, 0);
        assert!(answer["allocator_setting"]["arena_max"].is_u64());
        assert!(answer["allocator_setting"]["trim_threshold_bytes"].is_u64());
        assert!(answer["allocator_setting"]["perturb_byte"].is_u64());
        assert!(answer["allocator_setting"]["wipe_on_free"].is_boolean());
    }

    #[test]
    fn a_zero_setting_applies_nothing() {
        assert_eq!(apply(AllocatorSetting::default()), Ok(()));
    }
}
