//! The process-wide gate that API writers and the loop's dispatch take (admission-lock design
//! G1, G2).
//!
//! It is a fair read/write lock. [`Gate::lock`] is the exclusive mode every gated writer has
//! always taken; [`Gate::shared`] is taken only by message admissions, which may then run at
//! the same time as each other but never while an exclusive holder runs. tokio's `RwLock`
//! queues waiters first in, first out (write-preferring), so a waiting exclusive holder stops
//! the admissions that arrive after it and is never starved, as with the `Mutex` it replaces.
//!
//! The checks of an admission that count and then act outside a database transaction are per
//! account: the run queue and one answer per panel in the chat's owner account, the member
//! turn limits in the sending account. So an admission also takes the account stripes of the
//! owner and the sender ([`Gate::accounts`]): two admissions that touch one account still run
//! one after the other, in arrival order (each stripe is first in, first out), as the exclusive
//! gate made them. A fixed set of stripes keeps memory bounded with nothing to clean up; two
//! accounts sharing a stripe only wait for each other. Stripes are taken low index first and
//! each once, and exclusive holders never take them, so no wait can form a cycle.
//!
//! Each exclusive hold is counted by its call site (counts and microseconds only, no content),
//! so the routes that still hold admissions back can be named. The holds and waits open now
//! are listed by [`open_holds`], so a stalled loop's watchdog can name who has the gate.
//!
//! Run steps queue in a line of their own ([`Gate::lock_step`]): only the first step in that
//! line waits for the gate itself, so a scheduler visit or claim ([`Gate::lock`]) waits for at
//! most the current hold and one step hold, never for every queued step. The exclusion is the
//! same for both: one holder at a time.

use std::collections::BTreeMap;
use std::future::Future;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::panic::Location;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Mutex as StdMutex, PoisonError};
use std::time::{Duration, Instant};

use tokio::sync::{Mutex, MutexGuard, RwLock, RwLockReadGuard, RwLockWriteGuard, TryLockError};

/// How many account stripes a gate has.
pub const STRIPES: usize = 64;

/// The gate. `Default` is an open gate.
pub struct Gate {
    lock: RwLock<()>,
    stripes: [Mutex<()>; STRIPES],
    /// The run steps' own line: held by the one step waiting for `lock`, from the start of its
    /// wait until the gate is granted ([`Gate::lock_step`]).
    step_turn: Mutex<()>,
    /// Exclusive holds asked of this gate, counted when asked.
    exclusive: AtomicU64,
    /// Admissions now waiting for their account stripes.
    waiting: AtomicUsize,
}

impl Default for Gate {
    fn default() -> Self {
        Self {
            lock: RwLock::new(()),
            stripes: std::array::from_fn(|_| Mutex::new(())),
            step_turn: Mutex::new(()),
            exclusive: AtomicU64::new(0),
            waiting: AtomicUsize::new(0),
        }
    }
}

/// An exclusive hold; its time is counted for its call site when it is dropped.
pub struct Exclusive<'a> {
    _guard: RwLockWriteGuard<'a, ()>,
    site: &'static Location<'static>,
    since: Instant,
    _open: Open,
    _mark: reentry::Mark,
}

/// A shared hold, taken by a message admission.
pub struct Shared<'a> {
    _guard: RwLockReadGuard<'a, ()>,
    _mark: reentry::Mark,
}

/// An admission's hold on its accounts' stripes; released when dropped.
pub struct Accounts<'a> {
    _low: MutexGuard<'a, ()>,
    _high: Option<MutexGuard<'a, ()>>,
}

impl Gate {
    /// An open gate.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Wait for the gate in exclusive mode: no other holder, shared or exclusive, runs until
    /// the returned hold is dropped.
    #[track_caller]
    pub fn lock(&self) -> impl Future<Output = Exclusive<'_>> + Send + '_ {
        let site = Location::caller();
        self.exclusive.fetch_add(1, Relaxed);
        let asked = Instant::now();
        reentry::check(site);
        async move {
            // Listed as waiting until the hold is taken, and as held until it is dropped.
            let open = Open::new(site, asked);
            self.write(site, asked, open).await
        }
    }

    /// [`Gate::lock`] for a run step: the same exclusive hold, taken after waiting in the run
    /// steps' own line, so at most one step at a time waits for the gate itself. The line is
    /// held only until the gate is granted (or the wait is dropped). The wait is counted from
    /// the call, line included, as for [`Gate::lock`].
    #[track_caller]
    pub fn lock_step(&self) -> impl Future<Output = Exclusive<'_>> + Send + '_ {
        let site = Location::caller();
        self.exclusive.fetch_add(1, Relaxed);
        let asked = Instant::now();
        reentry::check(site);
        async move {
            let open = Open::new(site, asked);
            let turn = self.step_turn.lock().await;
            let exclusive = self.write(site, asked, open).await;
            drop(turn);
            exclusive
        }
    }

    /// Wait for the write lock; count the wait from `asked` for `site`.
    async fn write(
        &self,
        site: &'static Location<'static>,
        asked: Instant,
        open: Open,
    ) -> Exclusive<'_> {
        let guard = self.lock.write().await;
        let since = Instant::now();
        open.taken(since);
        record(site, |counts| {
            let waited = micros(since - asked);
            counts.count += 1;
            counts.wait_us += waited;
            counts.max_wait_us = counts.max_wait_us.max(waited);
        });
        Exclusive {
            _guard: guard,
            site,
            since,
            _open: open,
            _mark: reentry::Mark::new(site),
        }
    }

    /// Take the gate in exclusive mode now, or fail when anyone holds it.
    #[track_caller]
    pub fn try_lock(&self) -> Result<Exclusive<'_>, TryLockError> {
        let site = Location::caller();
        self.exclusive.fetch_add(1, Relaxed);
        let guard = self.lock.try_write()?;
        record(site, |counts| counts.count += 1);
        let since = Instant::now();
        let open = Open::new(site, since);
        open.taken(since);
        Ok(Exclusive {
            _guard: guard,
            site,
            since,
            _open: open,
            _mark: reentry::Mark::new(site),
        })
    }

    /// Wait for the gate in shared mode (message admissions only): other shared holders run
    /// alongside, exclusive holders do not.
    #[track_caller]
    pub fn shared(&self) -> impl Future<Output = Shared<'_>> + Send + '_ {
        let site = Location::caller();
        reentry::check(site);
        async move {
            Shared {
                _guard: self.lock.read().await,
                _mark: reentry::Mark::new(site),
            }
        }
    }

    /// Wait for the stripes of `owner` (the chat's account) and `sender` (the account
    /// sending), after [`Gate::shared`].
    pub async fn accounts(&self, owner: &str, sender: &str) -> Accounts<'_> {
        let (low, high) = order(owner, sender);
        let waiting = Waiting::new(&self.waiting);
        let low = self.stripes[low].lock().await;
        let high = match high {
            Some(index) => Some(self.stripes[index].lock().await),
            None => None,
        };
        drop(waiting);
        Accounts {
            _low: low,
            _high: high,
        }
    }

    /// How many exclusive holds were asked of this gate.
    #[must_use]
    pub fn exclusive_count(&self) -> u64 {
        self.exclusive.load(Relaxed)
    }

    /// How many admissions are waiting for their account stripes now.
    #[must_use]
    pub fn accounts_waiting(&self) -> usize {
        self.waiting.load(Relaxed)
    }
}

/// Counts one admission waiting for its stripes until dropped (also when the admission is
/// dropped while it waits).
struct Waiting<'a>(&'a AtomicUsize);

impl<'a> Waiting<'a> {
    fn new(count: &'a AtomicUsize) -> Self {
        count.fetch_add(1, Relaxed);
        Self(count)
    }
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Relaxed);
    }
}

/// The stripe of `account`.
#[must_use]
pub fn stripe(account: &str) -> usize {
    let mut hasher = DefaultHasher::new();
    account.hash(&mut hasher);
    // The remainder is below `STRIPES`, so it fits.
    usize::try_from(hasher.finish() % STRIPES as u64).unwrap_or(0)
}

/// The stripes of `owner` and `sender`, low index first; the second is `None` when both
/// accounts are on the same stripe.
#[must_use]
pub fn order(owner: &str, sender: &str) -> (usize, Option<usize>) {
    let (a, b) = (stripe(owner), stripe(sender));
    match a.cmp(&b) {
        std::cmp::Ordering::Equal => (a, None),
        std::cmp::Ordering::Less => (a, Some(b)),
        std::cmp::Ordering::Greater => (b, Some(a)),
    }
}

impl Drop for Exclusive<'_> {
    fn drop(&mut self) {
        let held = micros(self.since.elapsed());
        record(self.site, |counts| {
            counts.hold_us += held;
            counts.max_hold_us = counts.max_hold_us.max(held);
        });
    }
}

/// One call site's exclusive holds since the process started.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SiteCounts {
    /// Holds taken.
    pub count: u64,
    /// Microseconds waited for them, summed.
    pub wait_us: u64,
    /// The longest wait in microseconds (LONG-RUN S1: the loops report it).
    pub max_wait_us: u64,
    /// Microseconds held, summed.
    pub hold_us: u64,
    /// The longest hold in microseconds.
    pub max_hold_us: u64,
}

type Sites = BTreeMap<(&'static str, u32), SiteCounts>;

static SITES: StdMutex<Sites> = StdMutex::new(BTreeMap::new());

fn record(site: &'static Location<'static>, change: impl FnOnce(&mut SiteCounts)) {
    let mut sites = SITES.lock().unwrap_or_else(PoisonError::into_inner);
    change(sites.entry((site.file(), site.line())).or_default());
}

fn micros(elapsed: Duration) -> u64 {
    u64::try_from(elapsed.as_micros()).unwrap_or(u64::MAX)
}

/// An exclusive hold asked or taken and not yet dropped: its site, when it was asked or taken,
/// and whether it is held.
type OpenEntry = (&'static Location<'static>, Instant, bool);

static OPEN: StdMutex<BTreeMap<u64, OpenEntry>> = StdMutex::new(BTreeMap::new());
static OPEN_IDS: AtomicU64 = AtomicU64::new(0);

/// Keeps one exclusive hold in [`OPEN`] until dropped (also when its wait is abandoned).
struct Open(u64);

impl Open {
    fn new(site: &'static Location<'static>, at: Instant) -> Self {
        let id = OPEN_IDS.fetch_add(1, Relaxed);
        open_map().insert(id, (site, at, false));
        Self(id)
    }

    fn taken(&self, at: Instant) {
        if let Some(entry) = open_map().get_mut(&self.0) {
            entry.1 = at;
            entry.2 = true;
        }
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        open_map().remove(&self.0);
    }
}

fn open_map() -> std::sync::MutexGuard<'static, BTreeMap<u64, OpenEntry>> {
    OPEN.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The exclusive holds open in this process now, as (file, line, held, seconds): `held` is
/// true for a holder (seconds held) and false for a waiter (seconds waited). Holders first,
/// then the longest waits. Call sites only, no content.
#[must_use]
pub fn open_holds() -> Vec<(&'static str, u32, bool, u64)> {
    let now = Instant::now();
    let mut holds: Vec<_> = open_map()
        .values()
        .map(|(site, at, held)| {
            (
                site.file(),
                site.line(),
                *held,
                now.duration_since(*at).as_secs(),
            )
        })
        .collect();
    holds.sort_by(|a, b| b.2.cmp(&a.2).then(b.3.cmp(&a.3)));
    holds
}

/// Every call site's exclusive holds in this process, as (file, line, counts).
#[must_use]
pub fn sites() -> Vec<(&'static str, u32, SiteCounts)> {
    SITES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .map(|(&(file, line), &counts)| (file, line, counts))
        .collect()
}

/// Debug and test builds only: a task that holds the gate and asks for it again panics with
/// both call sites, instead of hanging (exclusive) or hanging only while an exclusive holder
/// waits (shared). A hold counts for the task that took it, wherever it is dropped; a hold
/// cannot move to another task (it borrows the gate, so it is not `'static`). Release builds
/// keep nothing (`Mark` is empty).
mod reentry {
    use std::panic::Location;

    #[cfg(debug_assertions)]
    type Held = (tokio::task::Id, u64, &'static Location<'static>);

    #[cfg(debug_assertions)]
    static HELD: std::sync::Mutex<Vec<Held>> = std::sync::Mutex::new(Vec::new());
    #[cfg(debug_assertions)]
    static IDS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

    #[cfg(debug_assertions)]
    fn held() -> std::sync::MutexGuard<'static, Vec<Held>> {
        HELD.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Panics when the current task already holds the gate.
    #[cfg(debug_assertions)]
    pub(super) fn check(site: &'static Location<'static>) {
        let Some(task) = tokio::task::try_id() else {
            return;
        };
        let first = held()
            .iter()
            .find(|(id, _, _)| *id == task)
            .map(|(_, _, at)| *at);
        if let Some(first) = first {
            panic!("gate asked again at {site} by the task that holds it since {first}");
        }
    }

    #[cfg(not(debug_assertions))]
    pub(super) fn check(_site: &'static Location<'static>) {}

    /// The taking task's mark, removed when the hold is dropped.
    #[cfg(debug_assertions)]
    pub(super) struct Mark(Option<u64>);

    #[cfg(not(debug_assertions))]
    pub(super) struct Mark;

    impl Mark {
        #[cfg(debug_assertions)]
        pub(super) fn new(site: &'static Location<'static>) -> Self {
            let Some(task) = tokio::task::try_id() else {
                return Self(None);
            };
            let id = IDS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            held().push((task, id, site));
            Self(Some(id))
        }

        #[cfg(not(debug_assertions))]
        pub(super) fn new(_site: &'static Location<'static>) -> Self {
            Self
        }
    }

    #[cfg(debug_assertions)]
    impl Drop for Mark {
        fn drop(&mut self) {
            if let Some(id) = self.0 {
                held().retain(|(_, mark, _)| *mark != id);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHORT: Duration = Duration::from_millis(20);

    /// LONG-RUN S1: an exclusive hold that had to wait records its wait as the site's longest.
    /// The site is this test's own source line, so other tests cannot change its counts.
    #[tokio::test]
    async fn the_longest_wait_of_a_site_is_recorded() {
        let gate = std::sync::Arc::new(Gate::new());
        let held = gate.lock().await;
        let waiter = {
            let gate = gate.clone();
            tokio::spawn(async move {
                let line = line!() + 1;
                drop(gate.lock().await);
                line
            })
        };
        tokio::time::sleep(SHORT).await;
        drop(held);
        let line = waiter.await.expect("the task finishes");
        let (_, _, counts) = sites()
            .into_iter()
            .find(|(file, at, _)| file.ends_with("gate/src/lib.rs") && *at == line)
            .expect("the waiting site is recorded");
        assert_eq!(counts.count, 1);
        assert!(counts.max_wait_us >= 10_000, "{counts:?}");
        assert!(counts.wait_us >= counts.max_wait_us);
    }

    /// A stalled loop's watchdog names the holder and the waiters; both leave the list when
    /// dropped, an abandoned wait too.
    #[tokio::test]
    async fn open_holds_name_the_holder_and_its_waiters() {
        let gate = std::sync::Arc::new(Gate::new());
        let held_line = line!() + 1;
        let held = gate.lock().await;
        let waiter = {
            let gate = gate.clone();
            tokio::spawn(async move { drop(gate.lock().await) })
        };
        tokio::time::sleep(SHORT).await;
        let ours = || -> Vec<(&'static str, u32, bool, u64)> {
            open_holds()
                .into_iter()
                .filter(|h| h.0.ends_with("gate/src/lib.rs"))
                .collect()
        };
        let now = ours();
        assert!(now.iter().any(|h| h.1 == held_line && h.2), "{now:?}");
        assert!(now.iter().any(|h| !h.2), "{now:?}");
        waiter.abort();
        let _ = waiter.await;
        drop(held);
        assert!(
            ours().iter().all(|h| h.1 != held_line),
            "the hold left the list"
        );
    }

    #[tokio::test]
    async fn admissions_share_the_gate_and_an_exclusive_holder_excludes_them() {
        let gate = Gate::new();
        let first = gate.shared().await;
        // A second admission runs alongside the first.
        let second = gate.shared().await;
        // An exclusive holder waits for both.
        assert!(gate.try_lock().is_err());
        drop((first, second));
        let held = gate.lock().await;
        // While it holds the gate, an admission waits.
        assert!(tokio::time::timeout(SHORT, gate.shared()).await.is_err());
        drop(held);
        drop(gate.shared().await);
        assert_eq!(gate.exclusive_count(), 2);
    }

    #[tokio::test]
    async fn a_waiting_exclusive_holder_goes_before_later_admissions() {
        let gate = Gate::new();
        let early = gate.shared().await;
        // The writer queues behind the early admission ...
        let mut writer = Box::pin(gate.lock());
        assert!(tokio::time::timeout(SHORT, &mut writer).await.is_err());
        // ... and an admission arriving after it queues behind the writer.
        let mut later = Box::pin(gate.shared());
        assert!(tokio::time::timeout(SHORT, &mut later).await.is_err());
        drop(early);
        let held = writer.await;
        assert!(tokio::time::timeout(SHORT, &mut later).await.is_err());
        drop(held);
        drop(later.await);
    }

    #[tokio::test]
    async fn exclusive_holds_are_counted_by_call_site() {
        let gate = Gate::new();
        let line = line!() + 1;
        let held = gate.lock().await;
        drop(held);
        let counts = sites()
            .into_iter()
            .find(|&(file, at, _)| file == file!() && at == line)
            .map(|(_, _, counts)| counts)
            .expect("a matching account name");
        assert!(counts.count >= 1);
    }

    /// Two account names on different stripes, and one sharing the first one's stripe.
    fn accounts() -> (String, String, String) {
        let first = "account-0".to_owned();
        let names = (1..10_000).map(|n| format!("account-{n}"));
        let other = names
            .clone()
            .find(|name| stripe(name) != stripe(&first))
            .expect("a matching account name");
        let shared = names
            .into_iter()
            .find(|name| stripe(name) == stripe(&first))
            .expect("a matching account name");
        (first, other, shared)
    }

    /// Pushes `name` to `order` once it holds the gate (as a step or not), then lets it go.
    fn queue(
        gate: &std::sync::Arc<Gate>,
        order: &std::sync::Arc<StdMutex<Vec<String>>>,
        name: String,
        step: bool,
    ) -> tokio::task::JoinHandle<()> {
        let (gate, order) = (gate.clone(), order.clone());
        tokio::spawn(async move {
            let held = if step {
                gate.lock_step().await
            } else {
                gate.lock().await
            };
            order.lock().expect("the order list").push(name);
            tokio::task::yield_now().await;
            drop(held);
        })
    }

    /// The priority lane: with many steps queued, a scheduler hold asked after them is granted
    /// after the current hold and at most one queued step, not after all of them.
    #[tokio::test]
    async fn gate_step_lane_lets_a_scheduler_hold_pass_all_but_one_step() {
        let gate = std::sync::Arc::new(Gate::new());
        let order = std::sync::Arc::new(StdMutex::new(Vec::new()));
        let held = gate.lock_step().await;
        let mut tasks: Vec<_> = (0..6)
            .map(|n| queue(&gate, &order, format!("step-{n}"), true))
            .collect();
        tokio::time::sleep(SHORT).await;
        tasks.push(queue(&gate, &order, "scheduler".to_owned(), false));
        tokio::time::sleep(SHORT).await;
        drop(held);
        for task in tasks {
            task.await.expect("the task finishes");
        }
        let order = order.lock().expect("the order list").clone();
        let position = order
            .iter()
            .position(|name| name == "scheduler")
            .expect("the scheduler held the gate");
        assert!(position <= 1, "{order:?}");
        // The steps keep their own arrival order.
        let steps: Vec<_> = order.iter().filter(|name| *name != "scheduler").collect();
        let expected: Vec<_> = (0..6).map(|n| format!("step-{n}")).collect();
        assert_eq!(steps, expected.iter().collect::<Vec<_>>());
    }

    /// Neither side starves: steps progress while a scheduler asks for the gate in a loop, and
    /// a scheduler's holds progress while steps ask in a loop.
    #[tokio::test]
    async fn gate_step_lane_starves_neither_side() {
        use std::sync::atomic::AtomicBool;
        const LIMIT: Duration = Duration::from_secs(5);
        let gate = std::sync::Arc::new(Gate::new());
        let stop = std::sync::Arc::new(AtomicBool::new(false));
        let repeat = |step: bool| {
            let (gate, stop) = (gate.clone(), stop.clone());
            tokio::spawn(async move {
                let mut holds = 0_u64;
                while !stop.load(Relaxed) {
                    let held = if step {
                        gate.lock_step().await
                    } else {
                        gate.lock().await
                    };
                    holds += 1;
                    tokio::task::yield_now().await;
                    drop(held);
                }
                holds
            })
        };
        // A scheduler asking without pause; steps must still get through.
        let scheduler = repeat(false);
        let steps: Vec<_> = (0..4)
            .map(|_| {
                let gate = gate.clone();
                tokio::spawn(async move {
                    for _ in 0..20 {
                        let held = gate.lock_step().await;
                        tokio::task::yield_now().await;
                        drop(held);
                    }
                })
            })
            .collect();
        for step in steps {
            tokio::time::timeout(LIMIT, step)
                .await
                .expect("the steps finish in time")
                .expect("the task finishes");
        }
        stop.store(true, Relaxed);
        assert!(scheduler.await.expect("the task finishes") > 0);
        // Steps asking without pause; the scheduler's holds must still get through, and the
        // steps keep going between them.
        stop.store(false, Relaxed);
        let stepping: Vec<_> = (0..4).map(|_| repeat(true)).collect();
        tokio::time::sleep(SHORT).await;
        let held = tokio::time::timeout(LIMIT, async {
            for _ in 0..20 {
                let held = gate.lock().await;
                tokio::task::yield_now().await;
                drop(held);
            }
        })
        .await;
        stop.store(true, Relaxed);
        let mut steps = 0;
        for step in stepping {
            steps += step.await.expect("the task finishes");
        }
        assert!(held.is_ok(), "the scheduler starved");
        assert!(steps >= 20, "the steps stalled: {steps}");
    }

    /// A step's wait dropped in its own line or at the gate leaves the line free, and its wait
    /// leaves the open list.
    #[tokio::test]
    async fn gate_step_wait_dropped_leaves_the_line_free() {
        let gate = std::sync::Arc::new(Gate::new());
        // Held by another task: this task asking while holding would trip the re-take check.
        let (release, released) = tokio::sync::oneshot::channel::<()>();
        let (taken, is_taken) = tokio::sync::oneshot::channel::<()>();
        let held = {
            let gate = gate.clone();
            tokio::spawn(async move {
                let hold = gate.lock().await;
                let _ = taken.send(());
                let _ = released.await;
                drop(hold);
            })
        };
        is_taken.await.expect("the holder starts");
        // The first step takes the line and waits for the gate; the second waits in the line.
        let mut at_gate = Box::pin(gate.lock_step());
        assert!(tokio::time::timeout(SHORT, &mut at_gate).await.is_err());
        let mut in_line = Box::pin(gate.lock_step());
        assert!(tokio::time::timeout(SHORT, &mut in_line).await.is_err());
        assert!(gate.step_turn.try_lock().is_err());
        drop(in_line);
        drop(at_gate);
        assert!(gate.step_turn.try_lock().is_ok(), "the line was left held");
        let _ = release.send(());
        held.await.expect("the holder finishes");
        drop(gate.lock_step().await);
        assert!(gate.step_turn.try_lock().is_ok());
    }

    /// Debug builds: a task asking again for the gate it holds panics with both call sites,
    /// for every way of asking.
    #[cfg(debug_assertions)]
    #[tokio::test]
    async fn gate_asked_again_by_its_holder_panics() {
        for (first, second) in [(0, 0), (0, 1), (1, 2), (2, 0), (2, 2)] {
            let outcome = tokio::spawn(async move {
                let gate = Gate::new();
                let _held = match first {
                    0 => (Some(gate.lock().await), None),
                    1 => (Some(gate.lock_step().await), None),
                    _ => (None, Some(gate.shared().await)),
                };
                // Asking is enough; the panic comes before any wait.
                match second {
                    0 => drop(gate.lock()),
                    1 => drop(gate.lock_step()),
                    _ => drop(gate.shared()),
                }
            })
            .await;
            let panic = outcome.expect_err("asking again panics").into_panic();
            let text = panic.downcast_ref::<String>().expect("a message");
            assert!(
                text.contains("asked again") && text.matches("lib.rs").count() == 2,
                "{text}"
            );
        }
    }

    /// A dropped wait and a released hold leave no mark, so the task may ask again.
    #[tokio::test]
    async fn gate_holds_released_anywhere_let_the_task_ask_again() {
        let gate = std::sync::Arc::new(Gate::new());
        let (release, released) = tokio::sync::oneshot::channel::<()>();
        let (taken, is_taken) = tokio::sync::oneshot::channel::<()>();
        let holder = {
            let gate = gate.clone();
            tokio::spawn(async move {
                let hold = gate.lock().await;
                let _ = taken.send(());
                let _ = released.await;
                drop(hold);
            })
        };
        is_taken.await.expect("the holder starts");
        // A wait dropped before it is granted leaves no mark.
        for _ in 0..3 {
            let mut waiting = Box::pin(gate.lock_step());
            assert!(tokio::time::timeout(SHORT, &mut waiting).await.is_err());
        }
        let _ = release.send(());
        holder.await.expect("the holder finishes");
        // Released holds leave no mark either.
        drop(gate.lock().await);
        drop(gate.shared().await);
        drop(gate.lock_step().await);
        drop(gate.lock().await);
    }

    /// A step's counted wait starts when it is asked, so time spent in the steps' own line
    /// counts as waiting (the figures stay comparable with [`Gate::lock`]).
    #[tokio::test]
    async fn gate_step_wait_in_the_line_is_counted() {
        let gate = std::sync::Arc::new(Gate::new());
        let held = gate.lock_step().await;
        let first = {
            let gate = gate.clone();
            tokio::spawn(async move { drop(gate.lock_step().await) })
        };
        tokio::time::sleep(SHORT).await;
        let second = {
            let gate = gate.clone();
            tokio::spawn(async move {
                let line = line!() + 1;
                drop(gate.lock_step().await);
                line
            })
        };
        tokio::time::sleep(SHORT).await;
        drop(held);
        first.await.expect("the task finishes");
        let line = second.await.expect("the task finishes");
        let (_, _, counts) = sites()
            .into_iter()
            .find(|(file, at, _)| file.ends_with("gate/src/lib.rs") && *at == line)
            .expect("the waiting step is recorded");
        assert_eq!(counts.count, 1);
        assert!(counts.max_wait_us >= 10_000, "{counts:?}");
    }

    #[test]
    fn stripes_are_taken_low_first_and_once() {
        let (first, other, shared) = accounts();
        let (low, high) = order(&first, &other);
        assert!(low < high.expect("two stripes"));
        assert_eq!(order(&other, &first), (low, high));
        assert_eq!(order(&first, &first), (stripe(&first), None));
        assert_eq!(order(&first, &shared), (stripe(&first), None));
        assert!(stripe(&first) < STRIPES);
    }

    #[tokio::test]
    async fn one_accounts_admissions_wait_and_other_accounts_do_not() {
        let gate = Gate::new();
        let (first, other, _) = accounts();
        let held = gate.accounts(&first, &first).await;
        // Another account goes ahead.
        drop(gate.accounts(&other, &other).await);
        // The same account, as owner or as sender, waits for the holder.
        assert!(tokio::time::timeout(SHORT, gate.accounts(&first, &other))
            .await
            .is_err());
        assert!(tokio::time::timeout(SHORT, gate.accounts(&other, &first))
            .await
            .is_err());
        assert_eq!(gate.accounts_waiting(), 0);
        let mut queued = Box::pin(gate.accounts(&other, &first));
        assert!(tokio::time::timeout(SHORT, &mut queued).await.is_err());
        assert_eq!(gate.accounts_waiting(), 1);
        drop(held);
        drop(queued.await);
        assert_eq!(gate.accounts_waiting(), 0);
    }
}
