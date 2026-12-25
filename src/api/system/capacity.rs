//! The administrator Capacity page's one answer, `GET /api/v3/admin/system/capacity` (release R1):
//! can this server take more load, and is anything already refusing people? Built only from
//! numbers that already exist (loop heartbeat rows, run places, held run slots, the run limits,
//! the account-database slot queue, this container's cgroup and `/proc` files, the access-check
//! comparison). Read-only: no write, no per-account work, no ids in the answer. One fill at a
//! time, cached for [`CACHE_SECONDS`], so any number of open pages cost at most one fill per
//! cache period. Numbers that arrive with release R2 or R3 are reported as not measured yet.
use super::*;
use std::time::Instant;
use webagent_access_host_storage::AccessRepositoryStore;

/// Seconds one assembled answer is served before the next fill.
const CACHE_SECONDS: u64 = 2;

/// The live display thresholds (descriptors in `config/system/capacity.settings.json`).
const SETTINGS: &str = "config/system/capacity.json";
const SETTINGS_LIMIT: u64 = 4096;

/// When a number turns from Normal to Watch, and when the page calls its numbers stale.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Thresholds {
    /// Percent of a number's own limit at which it shows Watch (it shows Problem at the limit).
    watch_percent: u64,
    /// Age in seconds after which the page says its numbers are stale.
    stale_after_seconds: u64,
    /// MEMORY-BOUND: when the memory alert is raised and cleared.
    memory: webagent_system::memory::AlertRule,
}

/// Used only when the live file cannot be read or holds an invalid value (the answer says so).
const SHIPPED: Thresholds = Thresholds {
    watch_percent: 70,
    stale_after_seconds: 15,
    memory: webagent_system::memory::SHIPPED_ALERT,
};

fn parse_thresholds(bytes: &[u8]) -> anyhow::Result<Thresholds> {
    let value: Value = serde_json::from_slice(bytes)?;
    let number = |key: &str, low: u64, high: u64| {
        value[key]
            .as_u64()
            .filter(|n| (low..=high).contains(n))
            .ok_or_else(|| anyhow::anyhow!("{key} must be a whole number from {low} to {high}"))
    };
    Ok(Thresholds {
        watch_percent: number("watch_percent", 1, 99)?,
        stale_after_seconds: number("stale_after_seconds", 5, 600)?,
        memory: webagent_system::memory::AlertRule::parse(&value).map_err(anyhow::Error::msg)?,
    })
}

/// The administrator save's check of `config/system/capacity.json` (the configuration
/// files route): the same rules the page and the memory watch read it with.
pub(crate) fn check_settings(value: &Value) -> anyhow::Result<()> {
    parse_thresholds(&serde_json::to_vec(value)?).map(|_| ())
}

/// MEMORY-BOUND: the memory alert's rule in force (shipped values when the file is unreadable).
pub(crate) fn memory_rule() -> webagent_system::memory::AlertRule {
    thresholds().0.memory
}

/// The thresholds and whether they came from the live file.
fn thresholds() -> (Thresholds, bool) {
    match webagent_configuration::live::parsed(SETTINGS, SETTINGS_LIMIT, parse_thresholds) {
        Ok(found) => (found, true),
        Err(_) => (SHIPPED, false),
    }
}

/// The configured run limits the page judges run places against.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Limits {
    loops: u64,
    /// `scheduler.max_active_runs`; 0 means no ceiling.
    max_active_runs: u64,
    reserved_admin_runs: u64,
    /// Ordinary runs start while fewer than this many runs are going.
    ordinary_limit: Option<u64>,
    /// Non-administrator runs one agent may hold at once (built in: half the ceiling, at least 2).
    agent_cap: Option<u64>,
}

/// This process's container and process counters; `None` where a file could not be read.
#[derive(Clone, Debug, Default, PartialEq)]
struct Process {
    tasks: Option<u64>,
    tasks_max: Option<u64>,
    memory: Option<u64>,
    memory_max: Option<u64>,
    cpu_throttled: Option<u64>,
    threads: Option<u64>,
    open_descriptors: Option<u64>,
    load_average: Option<String>,
}

/// Everything the answer is assembled from; each `Err` is the reason a section is unavailable.
struct Inputs {
    loops: Result<Value, String>,
    limits: Result<Limits, String>,
    /// Held run slots in all, and the most non-administrator slots any one agent holds.
    held: Result<(u64, u64), String>,
    /// Account-database slots: open, bound, requests waiting.
    databases: (u64, u64, u64),
    process: Process,
    access: Value,
    thresholds: (Thresholds, bool),
    /// The storage values in force in this API process and in each loop process.
    storage: Value,
    /// MEMORY-BOUND: `{"api": report, "loops": [{"index", "memory"}]}`, each report from
    /// `webagent_system::memory::report` (a loop's as of its last counters row).
    memory: Value,
}

#[derive(Clone, Copy, Debug, PartialEq, PartialOrd)]
enum Level {
    Normal,
    Watch,
    Problem,
}

impl Level {
    fn name(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Watch => "watch",
            Self::Problem => "problem",
        }
    }
}

/// A number against its own limit: Problem at or over it, Watch from `watch_percent` of it.
/// No limit (`None` or 0) is always Normal.
fn against(now: u64, limit: Option<u64>, watch_percent: u64) -> Level {
    match limit {
        Some(limit) if limit > 0 && now >= limit => Level::Problem,
        Some(limit)
            if limit > 0 && now.saturating_mul(100) >= limit.saturating_mul(watch_percent) =>
        {
            Level::Watch
        }
        _ => Level::Normal,
    }
}

/// Collects the verdict: the worst level seen and one plain reason per number not Normal.
struct Verdict {
    level: Level,
    reasons: Vec<String>,
}

impl Verdict {
    fn note(&mut self, level: Level, reason: impl FnOnce() -> String) -> Level {
        if level > Level::Normal {
            self.reasons.push(reason());
        }
        if level > self.level {
            self.level = level;
        }
        level
    }
    fn unavailable(&mut self, section: &str, reason: &str) -> Value {
        self.note(Level::Problem, || format!("{section} unavailable"));
        json!({"available": false, "reason": reason})
    }
}

/// A section release R1 cannot fill: shown as "not measured yet", never as zero or a problem.
fn not_measured(release: &str) -> Value {
    json!({"measured": false, "arrives_in": release})
}

/// `{now, max, level}` for one number against its limit.
fn gauge(verdict: &mut Verdict, what: &str, now: u64, max: Option<u64>, watch: u64) -> Value {
    let level = verdict.note(against(now, max, watch), || match max {
        Some(max) => format!("{what} {now} of {max}"),
        None => format!("{what} {now}"),
    });
    json!({"now": now, "max": max, "level": level.name()})
}

/// The whole answer. Pure: every input, including `now`, comes from the caller.
fn capacity_view(inputs: &Inputs, now: i64) -> Value {
    let (thresholds, live_thresholds) = inputs.thresholds;
    let watch = thresholds.watch_percent;
    let mut verdict = Verdict {
        level: Level::Normal,
        reasons: Vec::new(),
    };
    if !live_thresholds {
        verdict.note(Level::Watch, || {
            format!("{SETTINGS} unreadable; using the shipped thresholds")
        });
    }

    let loops = match &inputs.loops {
        Ok(view) => {
            let members = view["members"].as_array().cloned().unwrap_or_default();
            if members.is_empty() {
                verdict.note(Level::Problem, || "no agent loop has reported".to_owned());
            }
            for member in &members {
                if member["state"] != "serving" {
                    verdict.note(Level::Problem, || {
                        format!(
                            "loop {} {}",
                            member["index"],
                            member["state"].as_str().unwrap_or("unknown")
                        )
                    });
                }
            }
            json!({
                "available": true,
                "count": view["loops"],
                "serving": members.iter().filter(|m| m["state"] == "serving").count(),
                "accounts_total": view["accounts_total"],
                "members": members,
                "pass_time": not_measured("R2"),
                "lock_wait": not_measured("R2"),
            })
        }
        Err(reason) => verdict.unavailable("loops", reason),
    };

    let runs = match (&inputs.limits, &inputs.loops, &inputs.held) {
        (Ok(limits), Ok(view), Ok((held, busiest))) => {
            let holding = view["runs_in_progress"].as_u64().unwrap_or(0);
            let ceiling = (limits.max_active_runs > 0).then_some(limits.max_active_runs);
            json!({
                "available": true,
                "holding_places": gauge(&mut verdict, "run places", holding, ceiling, watch),
                "ordinary_limit": limits.ordinary_limit,
                "reserved_admin_runs": limits.reserved_admin_runs,
                "held_slots": held,
                "busiest_agent": gauge(&mut verdict, "busiest agent's runs", *busiest, limits.agent_cap, watch),
                "waiting_for_place": not_measured("R2"),
                "start_wait": not_measured("R2"),
                "claim_refusals": not_measured("R2"),
            })
        }
        (Err(reason), _, _) | (_, Err(reason), _) | (_, _, Err(reason)) => {
            verdict.unavailable("runs", reason)
        }
    };

    // An idle account database keeps its slot until another account needs it (then the least
    // recently used one is evicted), so "all slots open" is normal under use and not judged; a
    // request waiting for a slot is the signal.
    let (open, bound, waiting) = inputs.databases;
    let open_gauge = json!({"now": open, "max": bound, "level": Level::Normal.name()});
    if waiting > 0 {
        verdict.note(Level::Watch, || {
            format!("{waiting} requests waiting for an account database")
        });
    }
    let databases = json!({
        "available": true,
        "open": open_gauge,
        "waiting": waiting,
        "refused": not_measured("R2"),
        "loops": not_measured("R2"),
    });

    let process = &inputs.process;
    let mut counted = |what: &str, now: Option<u64>, max: Option<u64>| match now {
        Some(now) => gauge(&mut verdict, what, now, max, watch),
        None => verdict.unavailable(what, "not_readable"),
    };
    let tasks = counted("API container tasks", process.tasks, process.tasks_max);
    let memory = counted("API container memory", process.memory, process.memory_max);
    let api = json!({
        "available": true,
        "tasks": tasks,
        "memory_bytes": memory,
        "cpu_throttled": process.cpu_throttled,
        "threads": process.threads,
        "open_descriptors": process.open_descriptors,
        "load_average": process.load_average,
        "lock_wait": not_measured("R2"),
    });

    // MEMORY-BOUND: program memory (anon) against each container's limit, judged with the
    // memory alert's value; the alert itself is the watch's (`memory_watch`).
    let alert_percent = thresholds.memory.alert_percent;
    let api_report = &inputs.memory["api"];
    let loop_reports = inputs.memory["loops"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    for (what, report) in std::iter::once(("API".to_owned(), api_report)).chain(
        loop_reports
            .iter()
            .map(|row| (format!("loop {}", row["index"]), &row["memory"])),
    ) {
        let container = &report["container"];
        if let (Some(anon), Some(max)) = (container["anon"].as_u64(), container["max"].as_u64()) {
            let percent = u128::from(anon) * 100 / u128::from(max.max(1));
            if percent >= u128::from(alert_percent) {
                verdict.note(Level::Watch, || {
                    format!("{what} program memory at {percent} % of its container limit")
                });
            }
        }
    }

    let access = match inputs.access["kinds"].as_object() {
        Some(kinds) => {
            let mut total = 0;
            let kinds: serde_json::Map<String, Value> = kinds
                .iter()
                .map(|(kind, row)| {
                    let disagreements = row["disagreements"].as_u64().unwrap_or(0);
                    total += disagreements;
                    let counts = json!({
                        "checks": row["checks"],
                        "changed": row["changed"],
                        "disagreements": disagreements,
                    });
                    (kind.clone(), counts)
                })
                .collect();
            verdict.note(
                if total > 0 {
                    Level::Problem
                } else {
                    Level::Normal
                },
                || format!("{total} access-check disagreements"),
            );
            json!({"available": true, "mode": inputs.access["mode"], "disagreements": total, "kinds": kinds})
        }
        None => verdict.unavailable("access checks", "not_readable"),
    };

    json!({
        "schema_version": 1,
        "sampled_at": now,
        "age_seconds": 0,
        "verdict": {"state": verdict.level.name(), "reasons": verdict.reasons},
        "thresholds": {
            "watch_percent": thresholds.watch_percent,
            "stale_after_seconds": thresholds.stale_after_seconds,
            "memory_alert_percent": thresholds.memory.alert_percent,
            "memory_clear_percent": thresholds.memory.clear_percent,
            "memory_alert_seconds": thresholds.memory.alert_seconds,
            "source": if live_thresholds { "live" } else { "shipped" },
        },
        "limits": inputs.limits.as_ref().ok().map(|l| json!({
            "loops": l.loops,
            "max_active_runs": l.max_active_runs,
            "reserved_admin_runs": l.reserved_admin_runs,
            "ordinary_limit": l.ordinary_limit,
            "agent_cap": l.agent_cap,
            "db_bound": bound,
        })),
        "loops": loops,
        "runs": runs,
        "databases": databases,
        "api": api,
        "refusals": not_measured("R2"),
        "worker": not_measured("R3"),
        "access_checks": access,
        "storage_in_force": inputs.storage,
        "memory": inputs.memory,
    })
}

/// The run limits from the live loop settings and access policy.
fn limits(app: &App) -> anyhow::Result<Limits> {
    let runtime = serde_json::to_value(crate::loop_runtime::Config::read(&app.runtime_path)?)?;
    let scheduler = &runtime["scheduler"];
    let ceiling = scheduler["max_active_runs"].as_u64().unwrap_or(0);
    let run_limits =
        crate::access::run_limits::RunLimits::from_policy(&app.store.read_access_policy()?)?;
    let global = usize::try_from(ceiling).unwrap_or(usize::MAX);
    let wide = |n: usize| u64::try_from(n).unwrap_or(u64::MAX);
    Ok(Limits {
        loops: scheduler["loops"].as_u64().unwrap_or(1),
        max_active_runs: ceiling,
        reserved_admin_runs: u64::from(run_limits.reserved_admin_runs),
        ordinary_limit: run_limits.ordinary_ceiling(global).map(wide),
        agent_cap: crate::access::run_limits::RunLimits::agent_cap(global).map(wide),
    })
}

/// Held slots in all and the most non-administrator slots one agent holds; no ids are read out.
async fn held(app: &App) -> anyhow::Result<(u64, u64)> {
    let rows: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT COALESCE(SUM(admin=0),0),COUNT(*) FROM requester_run_slots WHERE released=0 GROUP BY agent_id",
    )
    .fetch_all(&app.store.app_pool)
    .await?;
    let wide = |n: i64| u64::try_from(n).unwrap_or(0);
    Ok((
        rows.iter().map(|row| wide(row.1)).sum(),
        rows.iter().map(|row| wide(row.0)).max().unwrap_or(0),
    ))
}

/// A cgroup or `/proc` file's first number; "max" (no limit) and unreadable files are `None`.
fn number(path: &str) -> Option<u64> {
    std::fs::read_to_string(path).ok()?.trim().parse().ok()
}

/// The value after `key` in a "key value" line file such as `cpu.stat` or `/proc/self/status`.
fn field(path: &str, key: &str) -> Option<u64> {
    std::fs::read_to_string(path)
        .ok()?
        .lines()
        .find_map(|line| {
            line.strip_prefix(key)?
                .trim_start_matches(':')
                .split_whitespace()
                .next()?
                .parse()
                .ok()
        })
}

/// This container's tasks, memory and throttling and this process's threads and descriptors.
fn process() -> Process {
    Process {
        tasks: number("/sys/fs/cgroup/pids.current"),
        tasks_max: number("/sys/fs/cgroup/pids.max"),
        memory: number("/sys/fs/cgroup/memory.current"),
        memory_max: number("/sys/fs/cgroup/memory.max"),
        cpu_throttled: field("/sys/fs/cgroup/cpu.stat", "nr_throttled "),
        threads: field("/proc/self/status", "Threads:"),
        open_descriptors: std::fs::read_dir("/proc/self/fd")
            .ok()
            .map(|entries| entries.filter_map(Result::ok).count() as u64),
        load_average: std::fs::read_to_string("/proc/loadavg")
            .ok()
            .map(|s| s.split_whitespace().take(3).collect::<Vec<_>>().join(" ")),
    }
}

/// The allocator values the settings file holds now, read the way a process reads them at its
/// start (blocking file read). An invalid or missing section is glibc's own values with the
/// automatic release off, which is what a process started now would run with.
fn allocator_file() -> webagent_system::memory::FileSetting {
    use webagent_system::memory::{AllocatorSetting, AutoRelease, FileSetting, AUTO_RELEASE_OFF};
    let roots = webagent_configuration::live::roots();
    FileSetting {
        allocator: {
            // Read the way `main` reads them: each part falls back to off on its own.
            let (arena_max, trim_threshold_bytes) =
                webagent_storage::settings::start_allocator(&roots).unwrap_or((0, 0));
            let (wipe_on_free, perturb_byte) =
                webagent_storage::settings::start_wipe(&roots).unwrap_or((false, 0));
            AllocatorSetting {
                arena_max,
                trim_threshold_bytes,
                perturb_byte,
                wipe_on_free,
            }
        },
        auto_release: webagent_storage::settings::start_auto_release(&roots)
            .map(|(enabled, interval_seconds, min_free_bytes)| AutoRelease {
                enabled,
                interval_seconds,
                min_free_bytes,
            })
            .unwrap_or(AUTO_RELEASE_OFF),
    }
}

/// The file's values when the read task itself failed: glibc's own values, release off.
fn allocator_file_defaults() -> webagent_system::memory::FileSetting {
    webagent_system::memory::FileSetting {
        allocator: webagent_system::memory::AllocatorSetting::default(),
        auto_release: webagent_system::memory::AUTO_RELEASE_OFF,
    }
}

/// Read every input once.
async fn fill(app: &App) -> Value {
    let reason = |error: anyhow::Error| {
        tracing::warn!(error = %error, "capacity input unreadable");
        "not_readable".to_owned()
    };
    let loops = super::loops(State(app.clone()))
        .await
        .map(|Json(view)| view)
        .map_err(|_| "not_readable".to_owned());
    let slots = webagent_storage::pool::connected_slots();
    let bound = u64::try_from(webagent_storage::pool::max_connected_users()).unwrap_or(0);
    let free = u64::try_from(slots.available()).unwrap_or(0);
    let waiting = u64::try_from(slots.waiting()).unwrap_or(0);
    let file = tokio::task::spawn_blocking(allocator_file)
        .await
        .unwrap_or_else(|_| allocator_file_defaults());
    let (process, mut api_storage, mut api_memory) = tokio::task::spawn_blocking(|| {
        let memory = webagent_system::memory::report(
            webagent_system::memory::container(),
            webagent_system::memory::allocator(),
            crate::now(),
        );
        (process(), webagent_storage::pool::in_force(), memory)
    })
    .await
    .unwrap_or_default();
    api_storage["counters"] = webagent_storage::pool::counters();
    // KEPT-COPIES: the limits this process's cache keeps to, beside its counters.
    let (budget, record_limit) = app.store.kept_copy_limits();
    api_storage["counters"]["kept_copies"]["budget_bytes"] = json!(budget);
    api_storage["counters"]["kept_copies"]["record_limit_bytes"] = json!(record_limit);
    // What each loop process recorded when it started (`loop_members.settings`) and its slot
    // counters as of its last report (`loop_members.counters`, every few seconds).
    let loop_storage = match sqlx::query_as::<_, (i64, Option<String>, Option<String>)>(
        "SELECT idx,settings,counters FROM loop_members ORDER BY idx",
    )
    .fetch_all(&app.store.app_pool)
    .await
    {
        Ok(rows) => {
            let parse = |text: Option<String>| {
                text.and_then(|text| serde_json::from_str::<Value>(&text).ok())
            };
            json!(rows
                .into_iter()
                .map(|(index, settings, counters)| json!({
                    "index": index,
                    "settings": parse(settings),
                    "counters": parse(counters),
                }))
                .collect::<Vec<_>>())
        }
        Err(error) => json!(reason(error.into())),
    };
    // DISPATCH-TOTALS: each loop process's last dispatch_work counters, newest first, including
    // processes that have stopped (30 days), so a gate can sum them across restarts.
    let dispatch_work_totals = match sqlx::query_as::<_, (i64, i64, i64, String)>(
        "SELECT idx,started_at,updated_at,totals FROM dispatch_work_totals
        ORDER BY updated_at DESC LIMIT 500",
    )
    .fetch_all(&app.store.app_pool)
    .await
    {
        Ok(rows) => json!(rows
            .into_iter()
            .map(|(index, started_at, updated_at, totals)| json!({
                "index": index, "started_at": started_at, "updated_at": updated_at,
                "dispatch_work": serde_json::from_str::<Value>(&totals).ok(),
            }))
            .collect::<Vec<_>>()),
        Err(error) => json!(reason(error.into())),
    };
    // MEMORY-BOUND: each process's values come from its own start; `restart_pending` says the
    // settings file now holds others (null: the row does not carry its setting).
    let pending = |memory: &Value| {
        webagent_system::memory::restart_pending(memory, file).map_or(Value::Null, Value::Bool)
    };
    api_memory["restart_pending"] = pending(&api_memory);
    let loop_memory: Vec<Value> = loop_storage
        .as_array()
        .map(|rows| {
            rows.iter()
                .map(|row| {
                    let mut memory = row["counters"]["memory"].clone();
                    if memory.is_object() {
                        memory["restart_pending"] = pending(&memory);
                    }
                    json!({"index": row["index"], "memory": memory})
                })
                .collect()
        })
        .unwrap_or_default();
    let inputs = Inputs {
        loops,
        limits: limits(app).map_err(reason),
        held: held(app).await.map_err(reason),
        databases: (bound.saturating_sub(free), bound, waiting),
        process,
        access: webagent_engine::runtime::revision_shadow::report(&app.store.app_pool).await,
        thresholds: thresholds(),
        storage: json!({"api": api_storage, "loops": loop_storage,
            "dispatch_work_totals": dispatch_work_totals}),
        memory: json!({"api": api_memory, "loops": loop_memory,
            "file": webagent_system::memory::file_report(file)}),
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0));
    capacity_view(&inputs, now)
}

static CACHE: tokio::sync::Mutex<Option<(Instant, Value)>> = tokio::sync::Mutex::const_new(None);

/// The Capacity answer (administrator only; read-only; content-free).
pub(super) async fn capacity(State(app): State<App>) -> Api {
    // Held across the fill, so concurrent requests wait for one fill instead of each filling.
    let mut cached = CACHE.lock().await;
    if let Some((at, value)) = cached.as_ref() {
        let age = at.elapsed().as_secs();
        if age < CACHE_SECONDS {
            let mut value = value.clone();
            value["age_seconds"] = json!(age);
            return Ok(Json(value));
        }
    }
    let value = fill(&app).await;
    *cached = Some((Instant::now(), value.clone()));
    Ok(Json(value))
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMITS: Limits = Limits {
        loops: 2,
        max_active_runs: 10,
        reserved_admin_runs: 1,
        ordinary_limit: Some(9),
        agent_cap: Some(5),
    };

    fn member(index: i64, state: &str) -> Value {
        json!({"index": index, "state": state, "heartbeat_age_seconds": 1, "started_at": 100,
            "runs_in_progress": 0, "accounts": 3})
    }

    fn inputs() -> Inputs {
        Inputs {
            loops: Ok(
                json!({"schema_version": 1, "loops": 2, "accounts_total": 6, "runs_in_progress": 1,
                "members": [member(0, "serving"), member(1, "serving")]}),
            ),
            limits: Ok(LIMITS),
            held: Ok((4, 1)),
            databases: (14, 192, 0),
            process: Process {
                tasks: Some(123),
                tasks_max: Some(1024),
                memory: Some(500),
                memory_max: None,
                cpu_throttled: Some(0),
                threads: Some(40),
                open_descriptors: Some(60),
                load_average: Some("0.5 0.4 0.3".into()),
            },
            access: json!({"mode": "shadow", "kinds": {"fence": {"checks": 9, "changed": 1, "disagreements": 0}}}),
            thresholds: (SHIPPED, true),
            storage: json!({"api": {"max_connected": 256, "max_connections": 4, "tasks_max": 2048},
                "loops": [{"index": 0, "settings": {"max_connected": 256, "max_connections": 4}}]}),
            memory: json!({"api": {"container": {"current": 600, "max": 2000, "anon": 500,
                "inactive_file": 10}, "allocator": {"taken": 450, "in_use": 300, "free": 150,
                "mapped": 20}, "at": 999},
                "loops": [{"index": 0, "memory": null}]}),
        }
    }

    #[test]
    fn levels_follow_the_limit_and_the_watch_share() {
        assert_eq!(against(6, Some(10), 70), Level::Normal);
        assert_eq!(against(7, Some(10), 70), Level::Watch);
        assert_eq!(against(10, Some(10), 70), Level::Problem);
        assert_eq!(against(11, Some(10), 70), Level::Problem);
        assert_eq!(against(500, None, 70), Level::Normal);
        assert_eq!(against(500, Some(0), 70), Level::Normal);
    }

    #[test]
    fn a_quiet_server_is_normal_and_shows_each_number_against_its_limit() {
        let view = capacity_view(&inputs(), 1000);
        assert_eq!(view["schema_version"], 1);
        assert_eq!(view["verdict"]["state"], "normal", "{view}");
        assert_eq!(
            view["runs"]["holding_places"],
            json!({"now": 1, "max": 10, "level": "normal"})
        );
        assert_eq!(view["runs"]["ordinary_limit"], 9);
        assert_eq!(view["runs"]["held_slots"], 4);
        assert_eq!(view["databases"]["open"]["max"], 192);
        assert_eq!(view["api"]["tasks"]["now"], 123);
        assert_eq!(view["loops"]["serving"], 2);
        assert_eq!(view["access_checks"]["disagreements"], 0);
        assert_eq!(view["thresholds"]["source"], "live");
        // R2 and R3 numbers say so instead of reading as zero.
        assert_eq!(
            view["refusals"],
            json!({"measured": false, "arrives_in": "R2"})
        );
        assert_eq!(view["worker"]["arrives_in"], "R3");
        assert_eq!(view["runs"]["start_wait"]["measured"], false);
    }

    #[test]
    fn near_or_at_a_limit_turns_watch_then_problem() {
        let mut near = inputs();
        near.loops.as_mut().unwrap()["runs_in_progress"] = json!(8);
        let view = capacity_view(&near, 0);
        assert_eq!(view["verdict"]["state"], "watch");
        assert_eq!(view["verdict"]["reasons"], json!(["run places 8 of 10"]));
        near.loops.as_mut().unwrap()["runs_in_progress"] = json!(10);
        let view = capacity_view(&near, 0);
        assert_eq!(view["verdict"]["state"], "problem");
        assert_eq!(view["verdict"]["reasons"], json!(["run places 10 of 10"]));
    }

    #[test]
    fn all_database_slots_open_is_normal_and_only_waiting_requests_count() {
        let mut full = inputs();
        full.databases = (192, 192, 0);
        let view = capacity_view(&full, 0);
        assert_eq!(view["verdict"]["state"], "normal", "{view}");
        assert_eq!(view["databases"]["open"]["level"], "normal");
        full.databases = (192, 192, 3);
        let view = capacity_view(&full, 0);
        assert_eq!(view["verdict"]["state"], "watch");
        assert_eq!(view["databases"]["waiting"], 3);
        assert_eq!(
            view["verdict"]["reasons"],
            json!(["3 requests waiting for an account database"])
        );
    }

    #[test]
    fn a_loop_not_serving_or_a_disagreement_is_a_problem() {
        let mut stale = inputs();
        stale.loops.as_mut().unwrap()["members"][1] = member(1, "stale");
        let view = capacity_view(&stale, 0);
        assert_eq!(view["verdict"]["state"], "problem");
        assert_eq!(view["verdict"]["reasons"], json!(["loop 1 stale"]));
        let mut disagree = inputs();
        disagree.access["kinds"]["fence"]["disagreements"] = json!(2);
        let view = capacity_view(&disagree, 0);
        assert_eq!(view["verdict"]["state"], "problem");
        assert_eq!(view["access_checks"]["disagreements"], 2);
    }

    #[test]
    fn an_unreadable_input_is_unavailable_and_a_problem_never_zero() {
        let mut broken = inputs();
        broken.held = Err("not_readable".into());
        broken.process.tasks = None;
        broken.access = json!({});
        let view = capacity_view(&broken, 0);
        assert_eq!(view["verdict"]["state"], "problem");
        assert_eq!(
            view["runs"],
            json!({"available": false, "reason": "not_readable"})
        );
        assert_eq!(view["api"]["tasks"]["available"], false);
        assert_eq!(view["access_checks"]["available"], false);
        let mut no_loops = inputs();
        no_loops.loops = Err("not_readable".into());
        let view = capacity_view(&no_loops, 0);
        assert_eq!(view["loops"]["available"], false);
        assert_eq!(view["runs"]["available"], false);
    }

    #[test]
    fn shipped_thresholds_are_used_and_reported_when_the_file_is_bad() {
        let mut fallback = inputs();
        fallback.thresholds = (SHIPPED, false);
        let view = capacity_view(&fallback, 0);
        assert_eq!(view["thresholds"]["source"], "shipped");
        assert_eq!(view["verdict"]["state"], "watch");
        assert!(parse_thresholds(br#"{"watch_percent":100,"stale_after_seconds":15}"#).is_err());
        assert!(parse_thresholds(br#"{"watch_percent":70}"#).is_err());
        assert_eq!(
            parse_thresholds(br#"{"watch_percent":80,"stale_after_seconds":20}"#).unwrap(),
            Thresholds {
                watch_percent: 80,
                stale_after_seconds: 20,
                memory: webagent_system::memory::SHIPPED_ALERT,
            }
        );
        // MEMORY-BOUND: the memory values are checked here too, so a save refuses them.
        let memory = br#"{"watch_percent":80,"stale_after_seconds":20,"memory_alert_percent":70,
            "memory_clear_percent":70}"#;
        assert!(parse_thresholds(memory).is_err());
        assert!(check_settings(&serde_json::from_slice(memory).unwrap()).is_err());
    }

    /// MEMORY-BOUND: each process's memory is reported as read; program memory at or above the
    /// alert value turns the verdict to Watch; a loop with no memory figures is not judged.
    #[test]
    fn memory_is_reported_and_judged_against_the_alert_value() {
        let view = capacity_view(&inputs(), 0);
        assert_eq!(view["memory"]["api"]["allocator"]["free"], 150);
        assert_eq!(view["memory"]["loops"][0]["memory"], Value::Null);
        assert_eq!(view["thresholds"]["memory_alert_percent"], 80);
        assert_eq!(view["verdict"]["state"], "normal", "{view}");
        let mut high = inputs();
        high.memory["api"]["container"]["anon"] = json!(1700);
        let view = capacity_view(&high, 0);
        assert_eq!(view["verdict"]["state"], "watch", "{view}");
        assert!(view["verdict"]["reasons"]
            .to_string()
            .contains("API program memory at 85 %"));
    }

    #[test]
    fn the_shipped_settings_file_parses_and_the_fallback_values_are_fixed() {
        // The file is live: its values may be changed on the server, within the checked range.
        let bytes = include_bytes!("../../../config/system/capacity.json");
        parse_thresholds(bytes).unwrap();
        let fallback = br#"{"watch_percent":70,"stale_after_seconds":15,"memory_alert_percent":80,
            "memory_clear_percent":70,"memory_alert_seconds":60}"#;
        assert_eq!(parse_thresholds(fallback).unwrap(), SHIPPED);
    }

    #[test]
    fn the_storage_values_in_force_are_reported_as_recorded() {
        let view = capacity_view(&inputs(), 0);
        assert_eq!(view["storage_in_force"]["api"]["max_connections"], 4);
        assert_eq!(view["storage_in_force"]["api"]["tasks_max"], 2048);
        assert_eq!(
            view["storage_in_force"]["loops"][0]["settings"]["max_connected"],
            256
        );
        // Reported only: it never changes the verdict.
        assert_eq!(view["verdict"]["state"], "normal");
    }

    #[test]
    fn the_answer_holds_no_ids() {
        let text = capacity_view(&inputs(), 0).to_string();
        for id in [
            "user_id",
            "run_id",
            "session_id",
            "agent_id",
            "requester",
            "last_example",
        ] {
            assert!(!text.contains(id), "{id} in {text}");
        }
    }
}
