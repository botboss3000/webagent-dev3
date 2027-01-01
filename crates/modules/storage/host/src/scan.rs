//! Periodic scans visit only accounts that have work now. Each open account database
//! holds a connection, and each connection an OS thread, so polling every account kept
//! one thread per account alive. An account has work now while a run is queued, running or
//! waiting on an external job, or a command, notice, background task, review, naming job,
//! cleanup or module input waits; stopped, paused and parked runs and finished records add
//! nothing (they change only when someone acts, which writes the account). Deadlines kept in
//! `app.db` (`account_due`: approval expiry, the automation schedule) bring an account back
//! when they pass. An account not written since it was found idle is skipped; one written
//! since stays visible to every scanner for a short window. As the fallback for anything
//! missed, every idle account is looked at again once every 10 minutes, each at its own point
//! in the interval so the accounts never come back together: it is opened and evaluated only
//! if its database file, its write-ahead log or its stored deadline kinds changed since it was
//! found idle (whether it has work is decided by its contents and those kinds alone, and any
//! write changes one of the two files, a checkpoint included), and visited only if that finds
//! work. An account found busy stays busy without being opened again until one of those
//! changes. One result is shared by all of a process's scanners for up to a second, and
//! recomputed after any wake hint. C9: the file marks come from a change watch on each
//! account folder ([`MARKS`]), so a scan reads no file of an account nobody wrote.
use crate::StorageStore;
use anyhow::{anyhow, Result};
use serde_json::Value;
use sqlx::Row;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime};
use webagent_accounts_host::AccountsStore;
use webagent_engine::due;

/// Every idle account is evaluated again once per this interval, at its own offset in it.
pub const RECHECK: u64 = 600;
/// A write that left no work stays visible long enough for the slowest periodic scan (10 s)
/// to see the account.
pub const WINDOW: Duration = Duration::from_secs(15);
/// How long a write that left no work keeps an account visible to every scanner.
pub const WRITTEN_WINDOW: Duration = if cfg!(any(test, feature = "test-support")) {
    Duration::from_millis(300)
} else {
    WINDOW
};
/// How long one scan result serves every periodic scanner of the process. Root tests read
/// their own writes at once without a wake hint, so they always scan afresh.
const SHARE: Duration = if cfg!(any(test, feature = "test-support")) {
    Duration::ZERO
} else {
    Duration::from_secs(1)
};

/// Work a periodic scan acts on now, by plain status or row presence: runs queued, running or
/// waiting on an external job, unacknowledged loop commands, unrelayed notifications, queued
/// reasoning cleanup, live or undelivered background tasks (the background index predicate
/// `background_scan` uses), host leases, queued reviews and naming jobs.
const PENDING: &str =
    "SELECT EXISTS(SELECT 1 FROM run_index WHERE status IN ('queued','running','waiting_external'))
    OR EXISTS(SELECT 1 FROM loop_commands WHERE acknowledged_at IS NULL)
    OR EXISTS(SELECT 1 FROM notification_stage)
    OR EXISTS(SELECT 1 FROM reasoning_cleanup)
    OR EXISTS(SELECT 1 FROM background_task_index WHERE status IN ('queued','running')
        OR (status='completed' AND NOT EXISTS(SELECT 1 FROM background_task_delivery d
            WHERE d.id=background_task_index.id)))
    OR EXISTS(SELECT 1 FROM docs WHERE (key>='administrator_host:' AND key<'administrator_host;')
        OR (key>='manager_pending:' AND key<'manager_pending;')
        OR (key>='session_naming:' AND key<'session_naming;'))";
/// Approval waits: work only through their expiry deadline, which the scheduler stores.
const WAITING: &str =
    "SELECT EXISTS(SELECT 1 FROM run_index WHERE status IN ('waiting_approval','parked'))";
/// Records kept after their work finishes, so their status decides.
const RECORDS: &str =
    "SELECT key,value FROM docs WHERE (key>='followup_queue:' AND key<'followup_queue;')
    OR (key>='manager_review:' AND key<'manager_review;')
    OR (key>='module_state:' AND key<'module_state;')";

/// What a kept record asks of the scan.
#[derive(Debug, PartialEq)]
pub enum Need {
    /// Nothing until someone writes the account.
    Nothing,
    /// Work now: visit on every scan.
    Now,
    /// Live automation schedules only: the automation service's stored next tick decides.
    Schedule,
}

/// Whether a kept record still has work: an unreviewed follow-up, an open manager review
/// (deadlines run on the clock), or a package with pending input or live schedules.
pub fn record_pending(key: &str, value: &Value) -> Need {
    let now = |busy: bool| if busy { Need::Now } else { Need::Nothing };
    if key.starts_with("followup_queue:") {
        now(value["entries"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|entry| {
                !matches!(
                    entry["review_status"].as_str(),
                    Some("acceptable" | "unacceptable" | "review_error" | "cancelled")
                ) && !matches!(
                    entry["status"].as_str(),
                    Some("cancelled" | "rejected" | "delivered")
                )
            }))
    } else if key.starts_with("manager_review:") {
        now(!matches!(
            value["status"].as_str(),
            Some("acceptable" | "unacceptable" | "review_error" | "cancelled")
        ))
    } else {
        let busy = |field: &Value| {
            field.as_array().is_some_and(|v| !v.is_empty())
                || field.as_object().is_some_and(|v| !v.is_empty())
        };
        let state = &value["state"];
        let unfinished = state["occurrences"]
            .as_object()
            .into_iter()
            .flatten()
            .any(|(_, o)| {
                !matches!(
                    o["status"].as_str(),
                    Some("completed" | "failed" | "cancelled" | "skipped")
                )
            });
        if busy(&value["pending"]) || busy(&value["admission_results"]) || unfinished {
            return Need::Now;
        }
        let scheduled = state["definitions"]
            .as_object()
            .into_iter()
            .flatten()
            .any(|(_, d)| d["status"] == "active");
        match (scheduled, key == "module_state:automation") {
            (false, _) => Need::Nothing,
            (true, true) => Need::Schedule,
            (true, false) => Need::Now,
        }
    }
}

/// An account's write-ahead log as last seen: length and modification time, `None` when it
/// is absent or empty. Any commit changes it; a checkpoint only removes or empties it.
pub type WalMark = Option<(u64, SystemTime)>;

/// An account's database file and write-ahead log as last seen. Any commit changes the log
/// and any checkpoint the file, so equal marks mean unchanged contents.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct WriteMarks {
    pub wal: WalMark,
    pub db: WalMark,
}

/// The deadline kinds stored for an account, as flags (they change what counts as work).
fn kind_flags(kinds: Option<&HashSet<&str>>) -> u8 {
    kinds.map_or(0, |kinds| {
        u8::from(kinds.contains(due::APPROVAL)) | (u8::from(kinds.contains(due::AUTOMATION)) << 1)
    })
}

pub struct Idle {
    pub mark: WalMark,
    /// C7: the database file and the deadline kinds when the account was found idle; while
    /// both and the log are unchanged its recheck answers "still idle" without opening it.
    pub db: WalMark,
    pub kinds: u8,
    pub recheck_at: Instant,
    /// A write that left no work keeps the account visible until then.
    pub written_until: Option<Instant>,
}

pub enum Decision {
    Skip,
    Visit,
    /// Open the account and decide from its contents. `written`: it was written since it was
    /// last found idle (otherwise this is its first evaluation in this process).
    Evaluate {
        visit: bool,
        written: bool,
    },
}

pub static IDLE: LazyLock<Mutex<HashMap<String, Idle>>> = LazyLock::new(Default::default);
/// C7: accounts found to have work, with their marks and deadline kinds at that evaluation.
/// While all three are unchanged the account still has work and is visited without being
/// opened again. A busy account is never skipped, so a stale entry costs a visit, never work.
pub static BUSY: LazyLock<Mutex<HashMap<String, (WriteMarks, u8)>>> =
    LazyLock::new(Default::default);
static SEEN: LazyLock<Mutex<HashMap<(&'static str, String), WalMark>>> =
    LazyLock::new(Default::default);
/// C7: when each hint-driven scanner last finished each account, with the account's marks
/// taken before it looked.
static LOOKED: LazyLock<Mutex<HashMap<(&'static str, String), (WriteMarks, Instant)>>> =
    LazyLock::new(Default::default);

/// The account list of one state root and the `(count, max rowid)` of `user_accounts` it was
/// read at. Accounts are only ever added (`account_rows.rs` is the one writer and deletes
/// none), so an unchanged pair means an unchanged list.
struct Accounts {
    root: PathBuf,
    version: (i64, i64),
    /// Those of the clients' groups among `users`.
    clients: Vec<String>,
    users: Vec<String>,
}

static ACCOUNTS: LazyLock<Mutex<Option<Accounts>>> = LazyLock::new(Default::default);

/// C9: every account file mark this process reads. Each account folder gets one change
/// watch (one per folder, not per file: about 10,000 for 10,000 accounts per process, within
/// the system's per-user limit; a refused watch falls back to reading that folder's files on
/// every call, as before), so the once-a-second scan reads only files written since it last
/// read them. Without change notification (other platforms) every call reads the files.
static MARKS: LazyLock<webagent_platform::watch::Marks> =
    LazyLock::new(webagent_platform::watch::Marks::new);
/// Whether a refused account-folder watch was logged (once per process).
static REFUSAL_LOGGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The latest scan result of this process: its state root, the wake sequence read before it
/// was computed, when it was computed, the accounts it found and every stored deadline.
struct Shared {
    root: PathBuf,
    wake: u64,
    at: Instant,
    users: Vec<String>,
    deadlines: Vec<(String, u64)>,
}

/// Held while scanning, so concurrent scanners wait for one scan and reuse it.
static SHARED: LazyLock<tokio::sync::Mutex<Option<Shared>>> = LazyLock::new(Default::default);

fn registry_error<T>(_: T) -> anyhow::Error {
    anyhow!("Account scan registry unavailable")
}

pub fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Each account's own point in the recheck interval, so accounts that went idle together
/// (a restart) are not evaluated together.
pub fn offset(user: &str) -> u64 {
    let hash = user.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)
    });
    hash % RECHECK
}

/// The account's next recheck after `now` (Unix seconds `unix`): the next time its offset
/// comes round, at least one second away.
pub fn next_recheck(user: &str, now: Instant, unix: u64) -> Instant {
    let into = (unix + offset(user)) % RECHECK;
    now + Duration::from_secs(RECHECK - into)
}

pub fn decide(
    entry: Option<&mut Idle>,
    written: impl Fn(&WalMark) -> bool,
    now: Instant,
) -> Decision {
    match entry {
        Some(idle) if !written(&idle.mark) => {
            if idle.written_until.is_some_and(|until| now < until) {
                Decision::Visit
            } else if now < idle.recheck_at {
                Decision::Skip
            } else {
                Decision::Evaluate {
                    visit: false,
                    written: false,
                }
            }
        }
        Some(_) => Decision::Evaluate {
            visit: true,
            written: true,
        },
        None => Decision::Evaluate {
            visit: true,
            written: false,
        },
    }
}

/// Merge a scan's accounts with the deadlines that have passed by `now` (Unix seconds).
pub fn with_deadlines(users: &[String], deadlines: &[(String, u64)], now: u64) -> Vec<String> {
    let mut seen: HashSet<&str> = users.iter().map(String::as_str).collect();
    let mut out = users.to_vec();
    for (user, at) in deadlines {
        if *at <= now && seen.insert(user.as_str()) {
            out.push(user.clone());
        }
    }
    out
}

/// Whether the log changed from `recorded`: a new or longer log, or a later time. An absent or
/// emptied log is a checkpoint, not a write.
pub fn moved(recorded: &WalMark, current: &WalMark) -> bool {
    current.is_some() && current != recorded
}

impl StorageStore {
    pub fn wal_mark(&self, user: &str) -> WalMark {
        self.file_mark(user, "db-wal")
    }

    /// C9: read through [`MARKS`], so an unchanged account folder costs no file-system read.
    fn file_mark(&self, user: &str, suffix: &str) -> WalMark {
        let folder = self.root.join("user_data").join(user);
        MARKS.mark(&folder, &format!("{user}.{suffix}"))
    }

    /// The account's database file and log marks now (no database access).
    pub fn write_marks(&self, user: &str) -> WriteMarks {
        WriteMarks {
            wal: self.wal_mark(user),
            db: self.file_mark(user, "db"),
        }
    }

    /// Every account id, read again only when `user_accounts` gained a row (one counting
    /// statement instead of listing every account on each scan and slot reconcile). In a loop
    /// process, only the accounts it serves (see `webagent_engine::partition`).
    pub async fn account_ids(&self) -> Result<Vec<String>> {
        let version = self.accounts_repository().account_list_version().await?;
        let clients = webagent_accounts_host::groups::client_user_ids(self).await?;
        if let Some(cached) = ACCOUNTS
            .lock()
            .map_err(registry_error)?
            .as_ref()
            .filter(|cached| {
                cached.root == self.root && cached.version == version && cached.clients == clients
            })
        {
            return Ok(cached.users.clone());
        }
        let mut users = self.accounts_repository().all_user_ids().await?;
        users.extend(clients.iter().cloned());
        users.sort_unstable();
        webagent_engine::partition::retain_owned(&mut users);
        *ACCOUNTS.lock().map_err(registry_error)? = Some(Accounts {
            root: self.root.clone(),
            version,
            clients,
            users: users.clone(),
        });
        Ok(users)
    }

    /// What this account handle asks of a periodic scan. `scheduled`: the deadline kinds
    /// stored for it, which replace "work now" for approval waits and automation schedules.
    async fn pending_work(&self, scheduled: &HashSet<&str>) -> Result<bool> {
        if sqlx::query_scalar::<_, bool>(PENDING)
            .fetch_one(&self.pool)
            .await?
        {
            return Ok(true);
        }
        // An approval wait the scheduler has not yet seen has no stored expiry: visit it.
        if !scheduled.contains(due::APPROVAL)
            && sqlx::query_scalar::<_, bool>(WAITING)
                .fetch_one(&self.pool)
                .await?
        {
            return Ok(true);
        }
        for row in sqlx::query(RECORDS).fetch_all(&self.pool).await? {
            let key: String = row.get("key");
            match record_pending(&key, &self.unseal(&row.get::<Vec<u8>, _>("value"))?) {
                Need::Nothing => {}
                Need::Schedule if scheduled.contains(due::AUTOMATION) => {}
                Need::Now | Need::Schedule => return Ok(true),
            }
        }
        Ok(false)
    }

    /// Accounts a periodic scan must visit now, shared by every scanner of the process: a
    /// result is reused for up to [`SHARE`] unless a wake hint arrived since it was taken
    /// (message admission and run ends send one), so new work is never served stale. Stored
    /// deadlines are compared with the clock on every call, so a reused result still brings
    /// an account back the moment its deadline passes.
    pub async fn scan_user_ids(&self) -> Result<Vec<String>> {
        self.shared_scan(SHARE).await
    }

    pub async fn shared_scan(&self, share: Duration) -> Result<Vec<String>> {
        let mut slot = SHARED.lock().await;
        // Read before scanning: a hint during the scan makes this result stale at once.
        let wake = webagent_engine::wake::sequence();
        if let Some(shared) = slot.as_ref().filter(|shared| {
            shared.root == self.root && shared.wake == wake && shared.at.elapsed() < share
        }) {
            return Ok(with_deadlines(&shared.users, &shared.deadlines, unix_now()));
        }
        let at = Instant::now();
        let (users, deadlines) = self.scan_user_ids_now().await?;
        let result = with_deadlines(&users, &deadlines, unix_now());
        *slot = Some(Shared {
            root: self.root.clone(),
            wake,
            at,
            users,
            deadlines,
        });
        Ok(result)
    }

    /// Accounts a periodic scan must visit now, and every stored deadline. The administrator
    /// is always visited; an account is skipped while it has not been written since it was
    /// found to have no work now, until its periodic revisit or one of its deadlines.
    pub async fn scan_user_ids_now(&self) -> Result<(Vec<String>, Vec<(String, u64)>)> {
        let now = Instant::now();
        // Only the deadlines of work the scan's consumers do; keep-alive reads its own.
        let rows: Vec<_> = due::all(&self.app_pool)
            .await?
            .into_iter()
            .filter(|(_, kind, _)| kind == due::APPROVAL || kind == due::AUTOMATION)
            .collect();
        let mut kinds: HashMap<&str, HashSet<&str>> = HashMap::new();
        for (user, kind, _) in &rows {
            kinds
                .entry(user.as_str())
                .or_default()
                .insert(kind.as_str());
        }
        let none = HashSet::new();
        let mut visits = Vec::new();
        for user in self.account_ids().await? {
            if user == "admin" {
                visits.push(user);
                continue;
            }
            let flags = kind_flags(kinds.get(user.as_str()));
            let marks = self.write_marks(&user);
            if BUSY
                .lock()
                .map_err(registry_error)?
                .get(&user)
                .is_some_and(|busy| *busy == (marks, flags))
            {
                visits.push(user);
                continue;
            }
            let decision = {
                let mut idle = IDLE.lock().map_err(registry_error)?;
                let entry = idle.get_mut(&user);
                match decide(entry, |mark| moved(mark, &marks.wal), now) {
                    // The recheck of an account whose file, log and deadline kinds are all as
                    // they were when it was found idle: still idle, without opening it.
                    Decision::Evaluate {
                        visit: false,
                        written: false,
                    } if idle
                        .get(&user)
                        .is_some_and(|i| i.db == marks.db && i.kinds == flags) =>
                    {
                        if let Some(entry) = idle.get_mut(&user) {
                            entry.recheck_at = next_recheck(&user, now, unix_now());
                        }
                        Decision::Skip
                    }
                    // Changed deadline kinds change what counts as work: evaluate now.
                    Decision::Skip if idle.get(&user).is_some_and(|i| i.kinds != flags) => {
                        Decision::Evaluate {
                            visit: false,
                            written: false,
                        }
                    }
                    decision => decision,
                }
            };
            let visit = match decision {
                Decision::Skip => false,
                Decision::Visit => true,
                Decision::Evaluate { visit, written } => {
                    let account = self.for_user(&user).await?;
                    // Taken after opening (its schema writes are not "new") and before reading,
                    // so a write during the read moves the mark and is evaluated next time.
                    let marks = self.write_marks(&user);
                    let mark = marks.wal;
                    let scheduled = kinds.get(user.as_str()).unwrap_or(&none);
                    // An unreadable account counts as busy rather than silently skipped.
                    let pending = account.pending_work(scheduled).await;
                    let mut idle = IDLE.lock().map_err(registry_error)?;
                    let mut busy = BUSY.lock().map_err(registry_error)?;
                    if pending.as_ref().map_or(true, |pending| *pending) {
                        idle.remove(&user);
                        // Only a read that succeeded is remembered; a failed one is tried again.
                        if pending.is_ok() {
                            busy.insert(user.clone(), (marks, flags));
                        } else {
                            busy.remove(&user);
                        }
                        true
                    } else {
                        busy.remove(&user);
                        let recheck_at = next_recheck(&user, now, unix_now());
                        idle.insert(
                            user.clone(),
                            Idle {
                                mark,
                                db: marks.db,
                                kinds: flags,
                                recheck_at,
                                // Every scanner sees a written account once, whichever
                                // of them happened to evaluate it.
                                written_until: written.then_some(now + WRITTEN_WINDOW),
                            },
                        );
                        visit
                    }
                }
            };
            if visit {
                visits.push(user);
            }
        }
        if MARKS.refusals() > 0 && !REFUSAL_LOGGED.swap(true, std::sync::atomic::Ordering::Relaxed)
        {
            tracing::warn!(
                "Some account folders cannot be watched; their file times are read each scan"
            );
        }
        let deadlines = rows.into_iter().map(|(user, _, at)| (user, at)).collect();
        Ok((visits, deadlines))
    }

    /// C7: the shared scan's accounts `scanner` must look at now, each with its marks: those
    /// written or checkpointed since the scanner last finished them ([`StorageStore::looked`]), and
    /// any it finished `fallback` ago or more (its own time-based work). A wake hint then costs
    /// each scanner a visit of the accounts that changed, not of every busy account.
    pub async fn scan_user_ids_for(
        &self,
        scanner: &'static str,
        fallback: Duration,
    ) -> Result<Vec<(String, WriteMarks)>> {
        let users = self.scan_user_ids().await?;
        let looked = LOOKED.lock().map_err(registry_error)?;
        Ok(users
            .into_iter()
            .filter_map(|user| {
                let marks = self.write_marks(&user);
                let unchanged = looked
                    .get(&(scanner, user.clone()))
                    .is_some_and(|(seen, at)| *seen == marks && at.elapsed() < fallback);
                (!unchanged).then_some((user, marks))
            })
            .collect())
    }

    /// Record that `scanner` finished `user` as of `marks` (from [`StorageStore::scan_user_ids_for`]).
    /// Call it only when nothing was left for later (a worker limit reached, a step deferred).
    pub fn looked(scanner: &'static str, user: String, marks: WriteMarks) {
        if let Ok(mut looked) = LOOKED.lock() {
            looked.insert((scanner, user), (marks, Instant::now()));
        }
    }

    /// Accounts written since `scan` last applied them, each with its log mark now. A caller
    /// that opens the account replaces the mark with [`StorageStore::wal_mark`] taken after opening
    /// and before reading (opening can touch the log), then passes the list to
    /// [`StorageStore::mark_seen`] once the contents have been applied.
    pub async fn changed_user_ids(&self, scan: &'static str) -> Result<Vec<(String, WalMark)>> {
        let users = self.account_ids().await?;
        let seen = SEEN.lock().map_err(registry_error)?;
        Ok(users
            .into_iter()
            .filter_map(|user| {
                let mark = self.wal_mark(&user);
                seen.get(&(scan, user.clone()))
                    .is_none_or(|applied| moved(applied, &mark))
                    .then_some((user, mark))
            })
            .collect())
    }

    /// Record that `scan` applied these accounts' contents as of the given log marks.
    /// Forget that `scan` applied `user`'s contents, so its next pass looks at the account
    /// again although its log did not move (a change made elsewhere must be re-checked there).
    pub fn forget_seen(scan: &'static str, user: &str) -> Result<()> {
        SEEN.lock()
            .map_err(registry_error)?
            .remove(&(scan, user.to_owned()));
        Ok(())
    }
    pub fn mark_seen(scan: &'static str, applied: Vec<(String, WalMark)>) -> Result<()> {
        let mut seen = SEEN.lock().map_err(registry_error)?;
        for (user, since) in applied {
            seen.insert((scan, user), since);
        }
        Ok(())
    }
}
