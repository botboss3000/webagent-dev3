//! Application-wide requester slots. An absent canonical commit stays reserved for
//! [`LEFT_BEHIND_SECONDS`]; after that a slot whose run is in no account's run index is given back.
//!
//! When the slot table is brought up to date (admission-lock R5): a full pass (every account
//! changed since the last one) runs once at start-up, then every
//! `scheduler.slot_reconcile_seconds` (live setting, default 30), after each finished run (the
//! loop's writer), and before a reservation is refused (then the count is taken again). A
//! reservation below every limit does not walk the accounts: it waits only for the start-up
//! pass and first takes back, in its own transaction, the set-aside slot of every run resumed
//! since (a cheap check of the `released=2` rows), so a resumed run is counted before a new one.
//! Freed slots can therefore stay counted until the next pass, which is only stricter.
//! The case that remains: an open run with no slot row at all is counted at the latest one
//! periodic interval later. Reserve-before-create rules it out on every admission path (the slot
//! commits in `app.db` before the account transaction that writes the run, `participation.rs`
//! `activate_message` then `admit_shared_message`'s commit), so it needs a lost or restored
//! `app.db`, a process stalled for [`LEFT_BEHIND_SECONDS`] between those two commits (the
//! left-behind sweep then frees the slot first), or a run from before slots existed.
//!
//! Reserve before reopen (R6): every path that makes a stopped, paused, parked, failed or
//! in-recovery run go again first takes its slot back with [`StorageStore::retake_requester_slot`] and
//! only then saves the run as going: the resume route and recovery decisions
//! (`src/api/chat.rs`), a restored engine component, start-up recovery and a parked call
//! cancelled or expired (the engine, through `AdmissionEffects`). That write takes the `app.db`
//! writer lock, as every count does, so a count after it sees the run; this holds for
//! admissions in any process (the API's, and module automations admitted in a loop process),
//! because the lock is the database's, not a process's. A count before it is the designed case of a resumed run
//! taking its slot back without the limits' check (it waits its turn at claim).
use crate::StorageStore;
use anyhow::{anyhow, Result};
use serde_json::Value;
use sqlx::Row;
use webagent_access as access;
/// Test-only fault: taking back the slot of a run named here fails (as `app.db` busy past its
/// timeout would).
#[cfg(any(test, feature = "test-support"))]
pub static FAIL_RETAKE: std::sync::Mutex<std::collections::BTreeSet<String>> =
    std::sync::Mutex::new(std::collections::BTreeSet::new());
/// How long a held slot whose run is not (or no longer) in its account's run index keeps its
/// place: admission takes the slot before the run's own commit, so a younger one may be an
/// admission still in flight. Older ones were left behind (the chat was deleted, or that
/// commit failed) and would otherwise hold places in every line forever.
pub const LEFT_BEHIND_SECONDS: i64 = 600;
/// Least time between two passes of [`StorageStore::release_left_behind_slots`] per state root.
const LEFT_BEHIND_PASS_SECONDS: i64 = 60;
/// A new person refused because the agent serves its most people of the last 30 days.
pub const AGENT_USERS_FULL: &str = "Agent user limit reached";
/// A new run refused because the agent's owner has their plan's most runs going at once on all
/// their agents together.
pub const OWNER_RUNS_FULL: &str = "Owner run limit reached";
/// Whether `error` is a run or user limit refusing a new run: the run waits, or the sender is
/// told why; nothing failed.
pub fn limit_refusal(error: &anyhow::Error) -> bool {
    let text = error.to_string();
    text == "Account run limit reached" || text == AGENT_USERS_FULL || text == OWNER_RUNS_FULL
}
/// How long a person counts as one of an agent's users after their last message (seconds).
const AGENT_USER_WINDOW: i64 = 30 * 86_400;
/// One state root's slot reconcile: passes run one at a time under `lock`; `started` counts the
/// passes begun and `completed` holds the number of the newest pass that finished without error.
#[derive(Default)]
pub struct ReconcileFlight {
    pub lock: tokio::sync::Mutex<()>,
    pub started: std::sync::atomic::AtomicU64,
    pub completed: std::sync::atomic::AtomicU64,
}
/// The reconcile flight of the state root `root` (keyed like the left-behind sweep, so parallel
/// test roots never share one).
pub fn reconcile_flight(root: &std::path::Path) -> std::sync::Arc<ReconcileFlight> {
    static FLIGHTS: std::sync::LazyLock<
        std::sync::Mutex<
            std::collections::HashMap<std::path::PathBuf, std::sync::Arc<ReconcileFlight>>,
        >,
    > = std::sync::LazyLock::new(Default::default);
    FLIGHTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .entry(root.to_path_buf())
        .or_default()
        .clone()
}
/// PEOPLE-LINE: the agent's people-at-once line for the person of run `rid`. `ahead` counts the
/// agent's other people (not its owner, not administrators) who joined the line before them,
/// each by their earliest held slot there; only typed messages make a person (a page-event
/// run's slot does not, `page_event`). `typed` is whether this person holds a typed slot there:
/// a page-event-only person is not counted but still never overtakes a typed person admitted
/// before their run ([`line_holds`]). The one count the claim's rule and the place shown to a
/// waiting person share, so the two cannot disagree.
async fn people_ahead(
    conn: &mut sqlx::SqliteConnection,
    agent: &str,
    owner: &str,
    rid: &str,
) -> Result<(i64, bool)> {
    let own_first: Option<i64> = sqlx::query_scalar("SELECT MIN(sequence) FROM requester_run_slots WHERE agent_id=? AND released=0 AND page_event=0 AND requester_id=(SELECT requester_id FROM requester_run_slots WHERE run_id=?)")
        .bind(agent)
        .bind(rid)
        .fetch_one(&mut *conn)
        .await?;
    let ahead: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM (SELECT MIN(sequence) AS first FROM requester_run_slots WHERE agent_id=? AND released=0 AND admin=0 AND page_event=0 AND requester_id<>? GROUP BY requester_id) WHERE first < COALESCE(?,(SELECT sequence FROM requester_run_slots WHERE run_id=?))")
        .bind(agent)
        .bind(owner)
        .bind(own_first)
        .bind(rid)
        .fetch_one(&mut *conn)
        .await?;
    Ok((ahead, own_first.is_some()))
}

/// PEOPLE-LINE: whether the line holds back a run with `ahead` people before it at a limit of
/// `at_once`: a counted (typed) person waits while `at_once` people are ahead; a page-event-only
/// person takes no place, so they wait only while more than `at_once` are ahead (someone admitted
/// before them is still waiting). Their place in line, 1 being next, when held.
fn line_holds(ahead: i64, typed: bool, at_once: u32) -> Option<i64> {
    let place = ahead - i64::from(at_once) + i64::from(typed);
    (place > 0).then_some(place)
}

/// PEOPLE-LINE: the highest place shown to a waiting person; past it the chat says "more
/// than 20", so the number cannot measure an owner's traffic precisely.
pub const LINE_PLACE_SHOWN: u32 = 20;

impl StorageStore {
    /// PEOPLE-LINE: the place of `actor` in the people-at-once line of the agent their held slot
    /// in chat `sid` is on: 1 is next to start, [`LINE_PLACE_SHOWN`] + 1 stands for "more than
    /// that". `None` when the actor holds no slot there, the agent has no people limit, the actor
    /// is its owner or an administrator, or they are already within the limit (being served). A
    /// count only, of the actor's own place: it never names who else waits. Read only.
    pub async fn people_line_place(&self, sid: &str, actor: &str) -> Result<Option<u32>> {
        self.requester_slots_schema().await?;
        let held: Option<(String, String)> = sqlx::query_as(
            "SELECT run_id,agent_id FROM requester_run_slots WHERE session_id=? AND requester_id=? AND released=0 AND admin=0 ORDER BY sequence LIMIT 1",
        )
        .bind(sid)
        .bind(actor)
        .fetch_optional(&self.app_pool)
        .await?;
        let Some((rid, agent)) = held else {
            return Ok(None);
        };
        let access = self.resolve_live_access(actor, &agent).await?;
        let Some(at_once) = access.agent_limits.users_at_once else {
            return Ok(None);
        };
        if access.principal.administrator() || actor == access.agent_owner_id {
            return Ok(None);
        }
        let mut conn = self.app_pool.acquire().await?;
        let (ahead, typed) = people_ahead(&mut conn, &agent, &access.agent_owner_id, &rid).await?;
        Ok(line_holds(ahead, typed, at_once).map(|place| {
            u32::try_from(place)
                .unwrap_or(u32::MAX)
                .min(LINE_PLACE_SHOWN + 1)
        }))
    }

    pub async fn requester_slots_schema(&self) -> Result<()> {
        // Checked once per state root and process; every admission ran it before.
        static READY: std::sync::LazyLock<
            std::sync::Mutex<std::collections::HashSet<std::path::PathBuf>>,
        > = std::sync::LazyLock::new(Default::default);
        if READY
            .lock()
            .map_err(|_| anyhow!("Slot schema registry unavailable"))?
            .contains(&self.root)
        {
            return Ok(());
        }
        self.create_requester_slots().await?;
        READY
            .lock()
            .map_err(|_| anyhow!("Slot schema registry unavailable"))?
            .insert(self.root.clone());
        Ok(())
    }
    fn create_requester_slots(&self) -> impl std::future::Future<Output = Result<()>> + Send + '_ {
        webagent_boundary::future(self.create_requester_slots_body())
    }
    async fn create_requester_slots_body(&self) -> Result<()> {
        // The runs going now in every loop process, one row each (plain ids, the loop's index and
        // process id, whether an administrator asked, a time): the server-wide run ceiling and
        // the administrator's reserved slots are counted here at claim time.
        sqlx::query("CREATE TABLE IF NOT EXISTS running_runs(run_id TEXT PRIMARY KEY,idx INTEGER NOT NULL,holder TEXT NOT NULL,admin INTEGER NOT NULL,since INTEGER NOT NULL)")
            .execute(&self.app_pool)
            .await?;
        sqlx::query("CREATE TABLE IF NOT EXISTS requester_run_slots(run_id TEXT PRIMARY KEY,requester_id TEXT NOT NULL,owner_id TEXT NOT NULL,session_id TEXT NOT NULL,released INTEGER NOT NULL DEFAULT 0,sequence INTEGER NOT NULL,replaced_by TEXT); CREATE INDEX IF NOT EXISTS requester_run_slots_actor ON requester_run_slots(requester_id,released)").execute(&self.app_pool).await?;
        // A chat's accounts by session (board note delivery).
        sqlx::query("CREATE INDEX IF NOT EXISTS requester_run_slots_session ON requester_run_slots(session_id)")
            .execute(&self.app_pool)
            .await?;
        // `agent_id` and `admin` (the requester was an administrator when last checked) serve the
        // per-agent cap; `released` is 0 while held, 1 once the run finished and 2 while it is
        // stopped, paused, parked or in recovery (taken again when it resumes). `agent_owner`
        // (the agent's owner, who pays) serves the owner's total runs at once; `paid` (the owner
        // is on a paid tier) and `first_at` the paid-tier priority: `first_at` is when the slot
        // goes first in line and is no longer held back for paid owners (when it was taken for a
        // paid owner's agent, `free_max_wait_seconds` later for any other).
        for (column, declaration) in [
            ("replaced_by", "TEXT"),
            ("agent_id", "TEXT"),
            ("admin", "INTEGER NOT NULL DEFAULT 0"),
            ("agent_owner", "TEXT"),
            ("paid", "INTEGER NOT NULL DEFAULT 0"),
            ("first_at", "INTEGER NOT NULL DEFAULT 0"),
            // When the slot was last taken (Unix seconds; 0 for rows from before this column).
            ("reserved_at", "INTEGER NOT NULL DEFAULT 0"),
            // PEOPLE-LINE: 1 when the run was started by a website page event (`[Page event] `), not a
            // typed message: such a slot does not make its person count in the people line.
            ("page_event", "INTEGER NOT NULL DEFAULT 0"),
            // QUEUE-LEVELS: the run's level in the scheduler's line by the agent owner's plan
            // (0 Administrator, 1 Plus, 2 Free, 3 guest-owned), set each time the slot is
            // taken; rows from before this column count as Free.
            ("queue_level", "INTEGER NOT NULL DEFAULT 2"),
            // 1 when an outside agent started the run (`run.outside`): while it waits for an
            // approval its slot is set aside, so open questions never fill the owner's runs.
            ("outside", "INTEGER NOT NULL DEFAULT 0"),
        ] {
            let has: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM pragma_table_info('requester_run_slots') WHERE name=?",
            )
            .bind(column)
            .fetch_one(&self.app_pool)
            .await?;
            if has != 0 {
                continue;
            }
            if let Err(error) = sqlx::query(&format!(
                "ALTER TABLE requester_run_slots ADD COLUMN {column} {declaration}"
            ))
            .execute(&self.app_pool)
            .await
            {
                let has: i64 = sqlx::query_scalar(
                    "SELECT count(*) FROM pragma_table_info('requester_run_slots') WHERE name=?",
                )
                .bind(column)
                .fetch_one(&self.app_pool)
                .await?;
                if has == 0 {
                    return Err(error.into());
                }
            }
        }
        sqlx::query("CREATE INDEX IF NOT EXISTS requester_run_slots_agent ON requester_run_slots(agent_id,released,admin)")
            .execute(&self.app_pool)
            .await?;
        sqlx::query("CREATE INDEX IF NOT EXISTS requester_run_slots_owner ON requester_run_slots(agent_owner,released,admin)")
            .execute(&self.app_pool)
            .await?;
        // SLOT-INDEXES (11-28): released slot rows are kept (no retention rule yet), so the run
        // path must not scan the table. An account's held or set-aside slots (the reconcile
        // pass, per changed account), a run's place in line (each claim) and the next sequence
        // number (each admission) each read one index range instead of every row. `released`
        // leads so the per-session release keeps its session index. Idempotent; building all
        // three on 86,843 rows took 131 ms (tester, 11-28), once per process and state root.
        for statement in [
            "CREATE INDEX IF NOT EXISTS requester_run_slots_released_owner ON requester_run_slots(released,owner_id)",
            "CREATE INDEX IF NOT EXISTS requester_run_slots_queue ON requester_run_slots(released,admin,paid,sequence)",
            "CREATE INDEX IF NOT EXISTS requester_run_slots_sequence ON requester_run_slots(sequence)",
        ] {
            sqlx::query(statement).execute(&self.app_pool).await?;
        }
        // An agent's users of the last 30 days (plain ids, a time and the level they last used),
        // written by the admission that counts them; rows past the window are deleted there,
        // per agent. The owner's Dashboard counts people per level from `level_id`.
        sqlx::query("CREATE TABLE IF NOT EXISTS agent_users(agent_id TEXT NOT NULL,user_id TEXT NOT NULL,last_active INTEGER NOT NULL,level_id TEXT,PRIMARY KEY(agent_id,user_id)) WITHOUT ROWID")
            .execute(&self.app_pool)
            .await?;
        let has: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM pragma_table_info('agent_users') WHERE name='level_id'",
        )
        .fetch_one(&self.app_pool)
        .await?;
        if has == 0 {
            if let Err(error) = sqlx::query("ALTER TABLE agent_users ADD COLUMN level_id TEXT")
                .execute(&self.app_pool)
                .await
            {
                let has: i64 = sqlx::query_scalar(
                    "SELECT count(*) FROM pragma_table_info('agent_users') WHERE name='level_id'",
                )
                .fetch_one(&self.app_pool)
                .await?;
                if has == 0 {
                    return Err(error.into());
                }
            }
        }
        Ok(())
    }
    /// The start-up pass, as soon as the process reports ready, then a pass every
    /// `interval()` (read live before each wait). The first pass of a process reads every
    /// account (nothing is marked applied yet); reservations wait for it instead of walking
    /// the accounts themselves. It no longer waits a minute first: the cap on connected account
    /// databases (`user_database_pools.max_connected`) bounds what it and the start-up scans
    /// open together, which the minute's wait was for before that cap existed.
    pub async fn prime_requester_slots(&self, interval: impl Fn() -> std::time::Duration) {
        loop {
            if let Err(error) = self.reconcile_requester_slots().await {
                tracing::warn!("Requester slot reconciliation deferred: {error}");
            }
            tokio::time::sleep(interval()).await;
        }
    }
    /// Wait until this process has finished one full pass for this state root (the start-up
    /// pass): it is the one that counts runs a crash left without a slot. A caller shares the
    /// pass in flight (any completed pass serves) instead of starting a second walk; only when
    /// none has started does it run one itself.
    async fn first_pass_done(&self) -> Result<()> {
        use std::sync::atomic::Ordering::SeqCst;
        let flight = reconcile_flight(&self.root);
        if flight.completed.load(SeqCst) > 0 {
            return Ok(());
        }
        self.reconcile_after(&flight, 0).await
    }
    /// Bring the slot table up to date with every account changed since the last pass.
    ///
    /// One pass at a time per state root, single-flight: a caller takes the result of a pass
    /// that began after it arrived and finished without error while it waited, instead of
    /// walking the changed accounts again. So every caller still returns after a pass that
    /// started after it arrived (what its own pass gave before), and N callers arriving
    /// together wait for at most two passes, not N.
    pub async fn reconcile_requester_slots(&self) -> Result<()> {
        use std::sync::atomic::Ordering::SeqCst;
        let flight = reconcile_flight(&self.root);
        // Read before waiting: a pass numbered above this began after this caller arrived.
        let arrived = flight.started.load(SeqCst);
        self.reconcile_after(&flight, arrived).await
    }
    /// Take `flight`'s lock and return once a pass numbered above `arrived` has finished,
    /// running it here unless another caller's did.
    async fn reconcile_after(&self, flight: &ReconcileFlight, arrived: u64) -> Result<()> {
        use std::sync::atomic::Ordering::SeqCst;
        let waiting = webagent_chat::admission_metrics::RECONCILE_WAIT.start();
        let _one = flight.lock.lock().await;
        drop(waiting);
        if flight.completed.load(SeqCst) > arrived {
            webagent_chat::admission_metrics::RECONCILE_SHARED
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            return Ok(());
        }
        // Numbered before it reads anything, so a caller arriving from here on runs after it.
        let pass = flight.started.fetch_add(1, SeqCst) + 1;
        self.reconcile_pass().await?;
        flight.completed.store(pass, SeqCst);
        Ok(())
    }
    /// One reconcile pass; [`Self::reconcile_requester_slots`] runs it under its root's lock.
    fn reconcile_pass(&self) -> impl std::future::Future<Output = Result<()>> + Send + '_ {
        webagent_boundary::future(self.reconcile_pass_body())
    }
    async fn reconcile_pass_body(&self) -> Result<()> {
        let _pass = webagent_chat::admission_metrics::RECONCILE_PASS.start();
        self.requester_slots_schema().await?;
        self.sweep_left_behind_slots().await;
        // Read canonical WAL snapshots before the app writer. New admissions reserve
        // first. Absence cannot prove an interrupted canonical commit did not happen.
        let mut records = Vec::new();
        // The agent of each unfinished run found without a slot, so the level's runs at once
        // on that agent counts it.
        let mut agents: std::collections::HashMap<String, String> =
            std::collections::HashMap::new();
        // Records derive only from account contents, so an account unchanged since it was
        // applied is skipped; it is marked applied only after the slot transaction commits.
        let mut changed = self.changed_user_ids("requester_slots").await?;
        for (owner, mark) in &mut changed {
            let owner = owner.clone();
            let path = self
                .root
                .join("user_data")
                .join(&owner)
                .join(format!("{owner}.db"));
            if !path.exists() {
                continue;
            }
            webagent_chat::admission_metrics::RECONCILE_ACCOUNTS
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            // Reuse the account's cached pool: a fresh connection per account on every admission
            // spawned a thread and reopened the database. Range bounds use the docs key index.
            let pool = self.for_user(&owner).await?.pool.clone();
            // After opening (which can touch the log) and before reading: a write during
            // the read moves the mark and is applied next time.
            *mark = self.wal_mark(&owner);
            // Runs come from the plain run index (its status is saved with the run): a
            // finished run releases its unreleased slot, and only an unfinished run without a
            // slot is decrypted, to name its requester. This is what decrypting every run
            // record and releasing or inserting each did, since both writes were idempotent.
            let unreleased: Vec<(String, bool)> = sqlx::query_as(
                "SELECT run_id,outside FROM requester_run_slots WHERE owner_id=? AND released=0",
            )
            .bind(&owner)
            .fetch_all(&self.app_pool)
            .await?;
            let held: std::collections::HashSet<String> =
                unreleased.iter().map(|(rid, _)| rid.clone()).collect();
            for (rid, outside) in unreleased {
                let status: Option<String> =
                    sqlx::query_scalar("SELECT status FROM run_index WHERE id=?")
                        .bind(&rid)
                        .fetch_optional(&pool)
                        .await?;
                match status.as_deref() {
                    Some("completed" | "cancelled" | "failed") => {
                        records.push((
                            rid,
                            owner.clone(),
                            owner.clone(),
                            String::new(),
                            Slot::Finish,
                        ));
                    }
                    // User decision 11-23: a stopped, paused or parked run gives its slot back.
                    // A run in recovery waits for a person's retry or cancel the same way.
                    Some("stopped" | "paused" | "parked" | "recovery") => {
                        records.push((rid, owner.clone(), owner.clone(), String::new(), Slot::Set));
                    }
                    Some("waiting_approval") if outside => {
                        records.push((rid, owner.clone(), owner.clone(), String::new(), Slot::Set));
                    }
                    _ => {}
                }
            }
            // A run that resumed (back to queued, running or waiting) takes its slot again,
            // at the end of the line, without the admission limit: it waits its turn at claim.
            let set_aside: Vec<(String, bool)> = sqlx::query_as(
                "SELECT run_id,outside FROM requester_run_slots WHERE owner_id=? AND released=2",
            )
            .bind(&owner)
            .fetch_all(&self.app_pool)
            .await?;
            for (rid, outside) in set_aside {
                let status: Option<String> =
                    sqlx::query_scalar("SELECT status FROM run_index WHERE id=?")
                        .bind(&rid)
                        .fetch_optional(&pool)
                        .await?;
                match status.as_deref() {
                    Some("waiting_approval") if outside => {}
                    Some("queued" | "running" | "waiting_approval" | "waiting_external") => {
                        records.push((
                            rid,
                            owner.clone(),
                            owner.clone(),
                            String::new(),
                            Slot::Retake,
                        ));
                    }
                    Some("completed" | "cancelled" | "failed") => {
                        records.push((
                            rid,
                            owner.clone(),
                            owner.clone(),
                            String::new(),
                            Slot::Finish,
                        ));
                    }
                    _ => {}
                }
            }
            let open: Vec<String> = sqlx::query_scalar(
                "SELECT id FROM run_index WHERE status NOT IN ('completed','cancelled','failed') AND status NOT IN ('stopped','paused','parked','recovery')",
            )
            .fetch_all(&pool)
            .await?;
            for rid in open {
                let slotted: Option<i64> =
                    sqlx::query_scalar("SELECT released FROM requester_run_slots WHERE run_id=?")
                        .bind(&rid)
                        .fetch_optional(&self.app_pool)
                        .await?;
                // A finished run resumed (its slot given back) is counted again.
                if slotted == Some(1) {
                    records.push((
                        rid,
                        owner.clone(),
                        owner.clone(),
                        String::new(),
                        Slot::Retake,
                    ));
                    continue;
                }
                if slotted.is_some() {
                    continue;
                }
                let Some(raw) =
                    sqlx::query_scalar::<_, Vec<u8>>("SELECT value FROM docs WHERE key=?")
                        .bind(format!("run:{rid}"))
                        .fetch_optional(&pool)
                        .await?
                else {
                    continue;
                };
                let run = self.unseal(&raw)?;
                if run["id"].as_str() != Some(rid.as_str())
                    || matches!(
                        run["status"].as_str(),
                        Some("completed" | "cancelled" | "failed")
                    )
                {
                    continue;
                }
                let Some(sid) = run["session_id"].as_str() else {
                    continue;
                };
                if let Some(agent) = run["agent_id"].as_str() {
                    agents.insert(rid.clone(), agent.to_owned());
                }
                records.push((
                    rid.clone(),
                    run["requester_user_id"]
                        .as_str()
                        .unwrap_or(&owner)
                        .to_owned(),
                    owner.clone(),
                    sid.to_owned(),
                    Slot::Hold,
                ));
            }
            let rows=sqlx::query("SELECT key,value FROM docs WHERE (key>='manager_review:' AND key<'manager_review;') OR (key>='followup_queue:' AND key<'followup_queue;')").fetch_all(&pool).await?;
            // Follow-up review slots whose entry still exists; a held one whose entry was
            // pruned from its queue (C6) or whose queue is gone is released below.
            let mut entries_seen = std::collections::HashSet::new();
            for row in rows {
                let key: String = row.get("key");
                let value = self.unseal(&row.get::<Vec<u8>, _>("value"))?;
                if key.starts_with("followup_queue:") {
                    for entry in value["entries"].as_array().into_iter().flatten() {
                        let Some(id) = entry["id"].as_str() else {
                            continue;
                        };
                        let Some(sid) = value["session_id"].as_str() else {
                            continue;
                        };
                        let reviewing = entry["review_status"] == "reviewing";
                        let terminal = matches!(
                            entry["review_status"].as_str(),
                            Some("acceptable" | "unacceptable" | "review_error" | "cancelled")
                        ) || matches!(
                            entry["status"].as_str(),
                            Some("cancelled" | "rejected" | "delivered")
                        );
                        // Releasing a slot that is already released or absent changes
                        // nothing; every message admission used to repeat one such update
                        // for each finished follow-up the account ever had.
                        let slot = format!("followup-review:{owner}:{sid}:{id}");
                        entries_seen.insert(slot.clone());
                        if reviewing || (terminal && held.contains(&slot)) {
                            records.push((
                                slot,
                                owner.clone(),
                                owner.clone(),
                                sid.to_owned(),
                                Slot::finished(terminal),
                            ));
                        }
                    }
                    continue;
                }
                let review = key.starts_with("manager_review:");
                let run = if review { &value["run"] } else { &value };
                let Some(rid) = run["id"].as_str() else {
                    continue;
                };
                let Some(sid) = run["session_id"].as_str() else {
                    continue;
                };
                let terminal = if review {
                    matches!(
                        value["status"].as_str(),
                        Some("unacceptable" | "review_error" | "cancelled")
                    )
                } else {
                    matches!(
                        run["status"].as_str(),
                        Some("completed" | "cancelled" | "failed")
                    )
                };
                if review && value["status"] == "acceptable" {
                    continue;
                }
                if terminal && !held.contains(rid) {
                    continue;
                }
                records.push((
                    rid.to_owned(),
                    run["requester_user_id"]
                        .as_str()
                        .unwrap_or(&owner)
                        .to_owned(),
                    owner.clone(),
                    sid.to_owned(),
                    Slot::finished(terminal),
                ));
            }
            let prefix = format!("followup-review:{owner}:");
            for slot in held.iter().filter(|slot| slot.starts_with(&prefix)) {
                if !entries_seen.contains(slot) {
                    records.push((
                        slot.clone(),
                        owner.clone(),
                        owner.clone(),
                        String::new(),
                        Slot::Finish,
                    ));
                }
            }
        }
        let now = webagent_host_core::now() as i64;
        let mut tx = self.app_pool.begin().await?;
        for (rid, actor, owner, sid, slot) in records {
            match slot {
                Slot::Finish => {
                    sqlx::query(
                        "UPDATE requester_run_slots SET released=1 WHERE run_id=? AND owner_id=?",
                    )
                    .bind(rid)
                    .bind(owner)
                    .execute(&mut *tx)
                    .await?;
                }
                Slot::Set => {
                    sqlx::query("UPDATE requester_run_slots SET released=2 WHERE run_id=? AND owner_id=? AND released=0")
                        .bind(rid)
                        .bind(owner)
                        .execute(&mut *tx)
                        .await?;
                }
                Slot::Retake => {
                    sqlx::query("UPDATE requester_run_slots SET released=0,sequence=(SELECT COALESCE(MAX(sequence),0)+1 FROM requester_run_slots),reserved_at=? WHERE run_id=? AND owner_id=? AND released IN (1,2)")
                        .bind(now)
                        .bind(rid)
                        .bind(owner)
                        .execute(&mut *tx)
                        .await?;
                }
                Slot::Hold => {
                    let agent = agents.get(&rid).cloned();
                    sqlx::query("INSERT OR IGNORE INTO requester_run_slots(run_id,requester_id,owner_id,session_id,sequence,agent_id,reserved_at) VALUES(?,?,?,?,(SELECT COALESCE(MAX(sequence),0)+1 FROM requester_run_slots),?,?)").bind(rid).bind(actor).bind(owner).bind(sid).bind(agent).bind(now).execute(&mut *tx).await?;
                }
            }
        }
        tx.commit().await?;
        Self::mark_seen("requester_slots", changed)
    }
    /// Reserve before reopen (R6): take back `run`'s slot (set aside or given back) before the
    /// run is saved as going again, without the limits' check: a resume is never refused. A
    /// run without any slot row gets one, as a full pass's Hold would. The account is
    /// re-checked by this process's next full pass even if nothing else in it changes, so a
    /// run that is then not saved as going (a crash, a failed save) has its slot set aside or
    /// given back again there.
    pub async fn retake_requester_slot(&self, run: &Value) -> Result<()> {
        let rid = run["id"]
            .as_str()
            .ok_or_else(|| anyhow!("Run id missing"))?;
        #[cfg(any(test, feature = "test-support"))]
        if FAIL_RETAKE.lock().unwrap().contains(rid) {
            return Err(anyhow!("Injected slot retake failure"));
        }
        let sid = run["session_id"]
            .as_str()
            .ok_or_else(|| anyhow!("Run session missing"))?;
        let owner = self.current_user_id();
        let actor = run["requester_user_id"].as_str().unwrap_or(owner);
        let agent = run["agent_id"].as_str();
        let now = webagent_host_core::now() as i64;
        self.requester_slots_schema().await?;
        let mut tx = self.app_pool.begin().await?;
        // The writer lock first (as every count takes it), then the slot.
        sqlx::query("UPDATE requester_run_slots SET released=0,sequence=(SELECT COALESCE(MAX(sequence),0)+1 FROM requester_run_slots),reserved_at=? WHERE run_id=? AND owner_id=? AND released IN (1,2)")
            .bind(now)
            .bind(rid)
            .bind(owner)
            .execute(&mut *tx)
            .await?;
        sqlx::query("INSERT OR IGNORE INTO requester_run_slots(run_id,requester_id,owner_id,session_id,sequence,agent_id,reserved_at) VALUES(?,?,?,?,(SELECT COALESCE(MAX(sequence),0)+1 FROM requester_run_slots),?,?)")
            .bind(rid)
            .bind(actor)
            .bind(owner)
            .bind(sid)
            .bind(agent)
            .bind(now)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Self::forget_seen("requester_slots", owner)
    }
    pub async fn reserve_requester_run(&self, run: &Value) -> Result<()> {
        self.reserve_requester_slot(run).await.map(|_| ())
    }

    /// Reserve (or confirm) `run`'s slot and return the requester's live access. A new run is
    /// refused on the agent past the caller's level's runs at once, its
    /// people of the last 30 days (people already counted keep working) and the owner's total
    /// runs at once (a test account also past its own cap); a run whose slot was set aside while
    /// it was stopped, paused or parked takes it again without that check (it then waits its
    /// turn at claim, so resuming never fails or loses work).
    async fn reserve_requester_slot(&self, run: &Value) -> Result<access::authority::LiveAccess> {
        self.first_pass_done().await?;
        match self.reserve_counted(run, false).await {
            // Admission-lock R5: a refusal may rest on a slot freed since the last pass. Bring
            // the table up to date (a pass that starts after this caller arrived) and count
            // again; only that second refusal is final and raises the owner's alert.
            Err(error) if limit_refusal(&error) => {
                webagent_chat::admission_metrics::REFUSAL_PASSES
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                self.reconcile_requester_slots().await?;
                self.reserve_counted(run, true).await
            }
            reserved => reserved,
        }
    }
    /// The slots set aside (`released=2`) whose run is going again in its owner's run index
    /// (resumed, retried or approved since the last pass), read before the reservation's
    /// transaction so no account is opened while it holds the `app.db` writer.
    async fn resumed_set_aside(&self) -> Result<Vec<(String, String)>> {
        let _check = webagent_chat::admission_metrics::RETAKE_CHECK.start();
        let rows: Vec<(String, String, bool)> = sqlx::query_as(
            "SELECT run_id,owner_id,outside FROM requester_run_slots WHERE released=2",
        )
        .fetch_all(&self.app_pool)
        .await?;
        let mut resumed = Vec::new();
        for (rid, owner, outside) in rows {
            let pool = self.for_user(&owner).await?.pool.clone();
            let status: Option<String> =
                sqlx::query_scalar("SELECT status FROM run_index WHERE id=?")
                    .bind(&rid)
                    .fetch_optional(&pool)
                    .await?;
            if matches!(
                status.as_deref(),
                Some("queued" | "running" | "waiting_external")
            ) || (status.as_deref() == Some("waiting_approval") && !outside)
            {
                resumed.push((rid, owner));
            }
        }
        Ok(resumed)
    }
    /// One counted reservation (see [`Self::reserve_requester_slot`]); `alert` raises the
    /// owner's alert on a refusal.
    fn reserve_counted<'a>(
        &'a self,
        run: &'a Value,
        alert: bool,
    ) -> impl std::future::Future<Output = Result<access::authority::LiveAccess>> + Send + 'a {
        webagent_boundary::future(self.reserve_counted_body(run, alert))
    }
    /// The requester's access for chat `sid`'s slot: their own hidden chat of the built-in
    /// Designer, while it is on, counts at its Member level (as `shared_chat::live_access` lets
    /// them in, read from the same records); every other chat counts at plain access. Keep in step
    /// with `designer_chat` in crates/modules/chat/access/src/lib.rs.
    pub async fn slot_access(
        &self,
        actor: &str,
        sid: &str,
        agent: &str,
    ) -> Result<access::authority::LiveAccess> {
        use webagent_configuration::designer;
        if agent == designer::AGENT && designer::enabled() {
            let hidden = self
                .core
                .get_shared(&webagent_host_core::key("session", sid))
                .await?
                .is_some_and(|session| session["designer_hidden"] == true);
            let directory = if hidden {
                webagent_chat::shared::DirectoryRepository::new(&self.app_pool, &self.core)
                    .directory(sid)
                    .await?
            } else {
                None
            };
            if directory.is_some_and(|d| d["agent_id"] == agent && d["owner_id"] == actor) {
                access::authority::validate_live_access(actor, agent)?;
                return self
                    .for_agent(agent)
                    .await?
                    .access_repository()
                    .designer_member_access(actor, agent)
                    .await;
            }
        }
        self.resolve_live_access(actor, agent).await
    }
    async fn reserve_counted_body(
        &self,
        run: &Value,
        alert: bool,
    ) -> Result<access::authority::LiveAccess> {
        let rid = run["id"]
            .as_str()
            .ok_or_else(|| anyhow!("Run id missing"))?;
        let sid = run["session_id"]
            .as_str()
            .ok_or_else(|| anyhow!("Run session missing"))?;
        let actor = run["requester_user_id"]
            .as_str()
            .unwrap_or(self.current_user_id());
        let agent = run["agent_id"].as_str().unwrap_or("shared_default");
        let access = self.slot_access(actor, sid, agent).await?;
        // #432: a refused agent (its owner is restricted) holds no slot and raises no owner
        // alert; its run is let through to the claim, where the session check refuses it and
        // the scheduler ends it stopped (engine scheduler.rs), instead of waiting forever on its
        // zero limits.
        if access.blocked.is_some() {
            return Ok(access);
        }
        let admin = i64::from(access.principal.administrator());
        let now = webagent_host_core::now() as i64;
        let paid = i64::from(access.owner_paid());
        let queue_level = access.queue_level();
        let first_at = if access.owner_paid() {
            now
        } else {
            now + i64::from(access.run_limits.free_max_wait_seconds)
        };
        let mut owner_alert = None;
        let mut agent_alerts = Vec::new();
        // Checked once per state root and process; a pass normally made it already.
        self.requester_slots_schema().await?;
        let resumed = self.resumed_set_aside().await?;
        let slot_transaction = webagent_chat::admission_metrics::SLOT_TRANSACTION.start();
        let mut tx = self.app_pool.begin().await?;
        // Force app writer ownership before reading count; two canonical owners must
        // never both observe the same spare account capacity.
        sqlx::query("UPDATE requester_run_slots SET released=released WHERE run_id=?")
            .bind(rid)
            .execute(&mut *tx)
            .await?;
        // A resumed run is counted before this one: its set-aside slot is taken back in this
        // transaction, before any count (the Retake of a full pass, for these rows only).
        for (resumed_rid, owner) in &resumed {
            sqlx::query("UPDATE requester_run_slots SET released=0,sequence=(SELECT COALESCE(MAX(sequence),0)+1 FROM requester_run_slots),reserved_at=? WHERE run_id=? AND owner_id=? AND released=2")
                .bind(now)
                .bind(resumed_rid)
                .bind(owner)
                .execute(&mut *tx)
                .await?;
        }
        let existing=sqlx::query("SELECT requester_id,owner_id,session_id,released FROM requester_run_slots WHERE run_id=?").bind(rid).fetch_optional(&mut *tx).await?;
        if let Some(row) = existing {
            let released = row.get::<i64, _>("released");
            if row.get::<String, _>("requester_id") != actor
                || row.get::<String, _>("owner_id") != self.current_user_id()
                || row.get::<String, _>("session_id") != sid
                || matches!(
                    run["status"].as_str(),
                    Some("completed" | "cancelled" | "failed")
                )
            {
                return Err(anyhow!("Requester reservation mismatch"));
            }
            // A finished run whose slot was given back and that runs again (a failed run
            // resumed) takes it again like a set-aside one, without the limits' check.
            if released == 1 || released == 2 {
                sqlx::query("UPDATE requester_run_slots SET released=0,sequence=(SELECT COALESCE(MAX(sequence),0)+1 FROM requester_run_slots),first_at=?,reserved_at=?,queue_level=? WHERE run_id=?")
                    .bind(first_at)
                    .bind(now)
                    .bind(queue_level)
                    .bind(rid)
                    .execute(&mut *tx)
                    .await?;
            }
            // A slot from before the owner was recorded takes its class now.
            sqlx::query("UPDATE requester_run_slots SET agent_id=?,admin=?,agent_owner=?,paid=?,first_at=CASE WHEN agent_owner IS NULL THEN ? ELSE first_at END WHERE run_id=?")
                .bind(agent)
                .bind(admin)
                .bind(&access.agent_owner_id)
                .bind(paid)
                .bind(first_at)
                .bind(rid)
                .execute(&mut *tx)
                .await?;
        } else {
            if let Some(limit) = access.account_run_limit() {
                let count: i64 = sqlx::query_scalar(
                    "SELECT COUNT(*) FROM requester_run_slots WHERE requester_id=? AND released=0",
                )
                .bind(actor)
                .fetch_one(&mut *tx)
                .await?;
                if count >= i64::from(limit) {
                    return Err(anyhow!("Account run limit reached"));
                }
            }
            agent_alerts = match agent_admission(&mut tx, &access, actor).await {
                Ok(alerts) => alerts,
                Err(error) => {
                    drop(tx);
                    if let Some((kind, limit)) = refused_alert(&access, &error).filter(|_| alert) {
                        self.owner_alert(&access, &kind, 100, limit).await;
                    }
                    return Err(error);
                }
            };
            if let Some(runs) = access.owner_totals().runs_at_once {
                let going: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM requester_run_slots WHERE agent_owner=? AND released=0 AND admin=0")
                    .bind(&access.agent_owner_id)
                    .fetch_one(&mut *tx)
                    .await?;
                if going >= i64::from(runs) {
                    drop(tx);
                    if alert {
                        self.owner_alert(
                            &access,
                            webagent_engine::usage_ledger::ALERT_RUNS,
                            100,
                            runs,
                        )
                        .await;
                    }
                    return Err(anyhow!(OWNER_RUNS_FULL));
                }
                let before = u64::try_from(going).unwrap_or(0);
                owner_alert =
                    webagent_engine::usage_ledger::crossed(before, before + 1, u64::from(runs))
                        .into_iter()
                        .next()
                        .map(|level| (level, runs));
            }
            sqlx::query("INSERT INTO requester_run_slots(run_id,requester_id,owner_id,session_id,sequence,agent_id,admin,agent_owner,paid,first_at,reserved_at,queue_level) VALUES(?,?,?,?,(SELECT COALESCE(MAX(sequence),0)+1 FROM requester_run_slots),?,?,?,?,?,?,?)").bind(rid).bind(actor).bind(self.current_user_id()).bind(sid).bind(agent).bind(admin).bind(&access.agent_owner_id).bind(paid).bind(first_at).bind(now).bind(queue_level).execute(&mut *tx).await?;
        }
        // PEOPLE-LINE: admission marked a run started by a website page event (`page_event`).
        if run["page_event"] == true {
            sqlx::query("UPDATE requester_run_slots SET page_event=1 WHERE run_id=?")
                .bind(rid)
                .execute(&mut *tx)
                .await?;
        }
        if run["outside"].is_object() {
            sqlx::query("UPDATE requester_run_slots SET outside=1 WHERE run_id=?")
                .bind(rid)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        drop(slot_transaction);
        if let Some((level, runs)) = owner_alert {
            self.owner_alert(
                &access,
                webagent_engine::usage_ledger::ALERT_RUNS,
                level,
                runs,
            )
            .await;
        }
        for (kind, level, limit) in agent_alerts {
            self.owner_alert(&access, &kind, level, limit).await;
        }
        Ok(access)
    }

    /// What the owner's Dashboard shows from the slot table and `agent_users` (plain columns):
    /// runs going now on all `owner`'s agents, people with a run going on `agent` now (as its
    /// at-once limit counts them), and its people of the last 30 days per level.
    pub async fn dashboard_counts(
        &self,
        agent: &str,
        owner: &str,
    ) -> Result<(i64, i64, Vec<(Option<String>, i64)>)> {
        self.requester_slots_schema().await?;
        let runs: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM requester_run_slots WHERE agent_owner=? AND released=0 AND admin=0")
            .bind(owner)
            .fetch_one(&self.app_pool)
            .await?;
        let people: i64 = sqlx::query_scalar("SELECT COUNT(DISTINCT requester_id) FROM requester_run_slots WHERE agent_id=? AND released=0 AND admin=0 AND page_event=0 AND requester_id<>?")
            .bind(agent)
            .bind(owner)
            .fetch_one(&self.app_pool)
            .await?;
        let levels: Vec<(Option<String>, i64)> = sqlx::query_as("SELECT level_id,COUNT(*) FROM agent_users WHERE agent_id=? AND last_active>=? GROUP BY level_id")
            .bind(agent)
            .bind(webagent_host_core::now() as i64 - AGENT_USER_WINDOW)
            .fetch_all(&self.app_pool)
            .await?;
        Ok((runs, people, levels))
    }

    /// Raise one of the owner's limit alerts (a notice for them, once a day per level). A
    /// failed write is logged: the alert is a courtesy, the limit itself already held.
    async fn owner_alert(
        &self,
        access: &access::authority::LiveAccess,
        kind: &str,
        level: u32,
        limit: u32,
    ) {
        let day = webagent_engine::usage_ledger::day(webagent_host_core::now());
        if let Err(error) = webagent_engine::usage_ledger::raise_owner_alert(
            &self.app_pool,
            &access.agent_owner_id,
            kind,
            day,
            level,
            limit,
        )
        .await
        {
            tracing::warn!("Owner alert not raised: {error}");
        }
    }

    /// Whether `run` may start now (C5). In one writer transaction on the slot table: the
    /// requester's place among their held slots on the agent is within their level's runs at
    /// once there (a test account's also within its cap); the requester is among the first of
    /// the agent's people at once by when each joined the line (their earliest held slot
    /// there), so people past that limit wait in arrival order and never expire; for a
    /// non-administrator, its place
    /// among the owner's held slots is within the owner's total, among the agent's held
    /// non-administrator slots is within the built-in agent cap (half the server's ceiling,
    /// at least 2), and fewer runs are going in all loops than the
    /// ceiling less `reserved_admin_runs` (an administrator: the whole ceiling), which then
    /// counts this run (`running_runs`). Places follow the slot sequence, so each line is
    /// served in order.
    pub async fn requester_claim_ready(&self, run: &Value) -> Result<bool> {
        self.requester_claim_ready_within(run, "", webagent_engine::ports::Capacity::UNBOUNDED)
            .await
    }

    pub async fn requester_claim_ready_within(
        &self,
        run: &Value,
        holder: &str,
        capacity: webagent_engine::ports::Capacity,
    ) -> Result<bool> {
        let access = match self.reserve_requester_slot(run).await {
            // #519: let through like a blocked agent below; the scheduler ends the run stopped.
            Err(error) if webagent_storage::agent_stop::is_stopped(&error) => return Ok(true),
            other => other?,
        };
        // #432: no place to wait for; see `reserve_counted_body`.
        if access.blocked.is_some() {
            return Ok(true);
        }
        let rid = run["id"]
            .as_str()
            .ok_or_else(|| anyhow!("Run id missing"))?;
        let limits = access.run_limits;
        let admin = access.principal.administrator();
        let mut tx = self.app_pool.begin_with("BEGIN IMMEDIATE").await?;
        if let Some(limit) = access.account_run_limit() {
            let rank: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM requester_run_slots WHERE requester_id=(SELECT requester_id FROM requester_run_slots WHERE run_id=?) AND released=0 AND sequence <= (SELECT sequence FROM requester_run_slots WHERE run_id=?)")
                .bind(rid)
                .bind(rid)
                .fetch_one(&mut *tx)
                .await?;
            if rank > i64::from(limit) {
                return Ok(false);
            }
        }
        // The caller's level's runs at once on this agent, in the same line order.
        if let Some(runs) = access.agent_limits.runs_at_once {
            let place: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM requester_run_slots WHERE requester_id=(SELECT requester_id FROM requester_run_slots WHERE run_id=?) AND agent_id=? AND released=0 AND sequence <= (SELECT sequence FROM requester_run_slots WHERE run_id=?)")
                .bind(rid)
                .bind(&access.agent_id)
                .bind(rid)
                .fetch_one(&mut *tx)
                .await?;
            if place > i64::from(runs) {
                return Ok(false);
            }
        }
        // The agent's people at once (guest limits decision 6): a person waits in line until
        // fewer than the limit of the agent's other people (not the owner, not administrators)
        // joined it before them. Someone already being served stays ahead while any of their
        // runs is held, so they keep going; the line survives restarts in `app.db`.
        // PEOPLE-LINE: a person runs at most one page-event run at a time on an agent: a later one
        // waits until the earlier ends. The page-event text can be faked, so this bounds what a
        // fake gains (every other limit here still applies to it).
        let earlier_page_event: Option<i64> = sqlx::query_scalar("SELECT 1 FROM requester_run_slots AS mine JOIN requester_run_slots AS other ON other.requester_id=mine.requester_id AND other.agent_id=mine.agent_id AND other.released=0 AND other.page_event=1 AND other.sequence<mine.sequence WHERE mine.run_id=? AND mine.page_event=1 LIMIT 1")
            .bind(rid)
            .fetch_optional(&mut *tx)
            .await?;
        if earlier_page_event.is_some() {
            return Ok(false);
        }
        if let Some(at_once) = access.agent_limits.users_at_once {
            let (ahead, typed) =
                people_ahead(&mut *tx, &access.agent_id, &access.agent_owner_id, rid).await?;
            if line_holds(ahead, typed, at_once).is_some() {
                return Ok(false);
            }
        }
        if !admin {
            if let Some(cap) = webagent_access::run_limits::RunLimits::agent_cap(capacity.ceiling) {
                let place: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM requester_run_slots WHERE agent_id=? AND released=0 AND admin=0 AND sequence <= (SELECT sequence FROM requester_run_slots WHERE run_id=?)")
                    .bind(&access.agent_id)
                    .bind(rid)
                    .fetch_one(&mut *tx)
                    .await?;
                if place > i64::try_from(cap).unwrap_or(i64::MAX) {
                    return Ok(false);
                }
            }
            // The owner's runs at once on all their agents, in the same line order.
            if let Some(runs) = access.owner_totals().runs_at_once {
                let place: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM requester_run_slots WHERE agent_owner=? AND released=0 AND admin=0 AND sequence <= (SELECT sequence FROM requester_run_slots WHERE run_id=?)")
                    .bind(&access.agent_owner_id)
                    .bind(rid)
                    .fetch_one(&mut *tx)
                    .await?;
                if place > i64::from(runs) {
                    return Ok(false);
                }
            }
            // Paid-tier priority (spec 8.3): Free runs (agents of owners not on a paid tier)
            // together hold at most `free_cap` slots; a Free run waits for a place among them
            // until its longest wait has passed (slowed, never starved). Started runs are never
            // stopped, and with no paid reserve nothing is held back.
            if let Some(cap) = limits
                .free_cap(capacity.ceiling)
                .filter(|_| !access.owner_paid())
            {
                let held_back: Option<i64> = sqlx::query_scalar(
                    "SELECT 1 FROM requester_run_slots WHERE run_id=? AND first_at>?",
                )
                .bind(rid)
                .bind(webagent_host_core::now() as i64)
                .fetch_optional(&mut *tx)
                .await?;
                if held_back.is_some() {
                    let place: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM requester_run_slots WHERE released=0 AND admin=0 AND paid=0 AND sequence <= (SELECT sequence FROM requester_run_slots WHERE run_id=?)")
                        .bind(rid)
                        .fetch_one(&mut *tx)
                        .await?;
                    if place > i64::try_from(cap).unwrap_or(i64::MAX) {
                        return Ok(false);
                    }
                }
            }
        }
        // The server's ceiling, over the runs going in every loop process: an ordinary run
        // starts while fewer than the ceiling less the administrator's reserved slots are going,
        // an administrator's while fewer than the whole ceiling. Its place is taken here, in the
        // same transaction, so two loops never both take the last one.
        if capacity.ceiling != 0 {
            let going: i64 =
                sqlx::query_scalar("SELECT COUNT(*) FROM running_runs WHERE run_id<>?")
                    .bind(rid)
                    .fetch_one(&mut *tx)
                    .await?;
            let limit = if admin {
                Some(capacity.ceiling)
            } else {
                limits.ordinary_ceiling(capacity.ceiling)
            };
            if limit.is_some_and(|limit| going >= i64::try_from(limit).unwrap_or(i64::MAX)) {
                return Ok(false);
            }
            let index = webagent_engine::partition::own().unwrap_or_default().index;
            sqlx::query("INSERT OR REPLACE INTO running_runs(run_id,idx,holder,admin,since) VALUES(?,?,?,?,unixepoch())")
                .bind(rid)
                .bind(index)
                .bind(holder)
                .bind(admin)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(true)
    }

    /// Give back the server run place `run` holds: its run stopped, or its claim failed after
    /// admission said yes.
    pub async fn release_run_place(&self, run: &str) -> Result<()> {
        self.requester_slots_schema().await?;
        sqlx::query("DELETE FROM running_runs WHERE run_id=?")
            .bind(run)
            .execute(&self.app_pool)
            .await?;
        Ok(())
    }

    /// Give back the run places held by loop processes that are no longer live members.
    pub async fn release_places_of_gone_loops(&self, live: &[String]) -> Result<()> {
        self.requester_slots_schema().await?;
        sqlx::query(
            "DELETE FROM running_runs WHERE holder NOT IN (SELECT value FROM json_each(?))",
        )
        .bind(serde_json::to_string(live)?)
        .execute(&self.app_pool)
        .await?;
        Ok(())
    }

    /// Give back every run place loop `index` held: at its start, its earlier process is gone.
    pub async fn release_places_of_loop(&self, index: u32) -> Result<()> {
        self.requester_slots_schema().await?;
        sqlx::query("DELETE FROM running_runs WHERE idx=?")
            .bind(index)
            .execute(&self.app_pool)
            .await?;
        Ok(())
    }

    /// Give back every slot of chat `sid` stored in this account: the chat was deleted, and its
    /// runs' records with it, so the account's slot reconcile can no longer find them.
    pub async fn release_session_slots(&self, sid: &str) -> Result<()> {
        self.requester_slots_schema().await?;
        sqlx::query(
            "UPDATE requester_run_slots SET released=1 WHERE session_id=? AND owner_id=? AND released<>1",
        )
        .bind(sid)
        .bind(self.current_user_id())
        .execute(&self.app_pool)
        .await?;
        Ok(())
    }

    /// [`Self::release_left_behind_slots`] at most once per [`LEFT_BEHIND_PASS_SECONDS`] for
    /// this state root. Best effort: a failure leaves the slots for a later pass.
    fn sweep_left_behind_slots(&self) -> impl std::future::Future<Output = ()> + Send + '_ {
        webagent_boundary::future(self.sweep_left_behind_slots_body())
    }
    async fn sweep_left_behind_slots_body(&self) {
        static LAST: std::sync::LazyLock<
            std::sync::Mutex<std::collections::HashMap<std::path::PathBuf, i64>>,
        > = std::sync::LazyLock::new(Default::default);
        let now = webagent_host_core::now() as i64;
        {
            let Ok(mut last) = LAST.lock() else {
                return;
            };
            let at = last.entry(self.root.clone()).or_insert(0);
            if now - *at < LEFT_BEHIND_PASS_SECONDS {
                return;
            }
            *at = now;
        }
        match self.release_left_behind_slots(now).await {
            Ok(0) => {}
            Ok(released) => tracing::info!(released, "Left-behind run slots given back"),
            Err(error) => tracing::warn!("Left-behind run slots not checked: {error}"),
        }
    }

    /// Give back the held and set-aside slots taken more than [`LEFT_BEHIND_SECONDS`] before
    /// `now` whose run is not going by its account's plain run index: no row there (and no
    /// pending manager review, whose run has none yet) or a finished run. Follow-up review slots
    /// are the account reconcile's. Reads only the slot table and the accounts holding such
    /// slots, never every account. Returns how many slots were given back.
    pub fn release_left_behind_slots(
        &self,
        now: i64,
    ) -> impl std::future::Future<Output = Result<u64>> + Send + '_ {
        webagent_boundary::future(self.release_left_behind_slots_body(now))
    }
    async fn release_left_behind_slots_body(&self, now: i64) -> Result<u64> {
        self.requester_slots_schema().await?;
        let before = now - LEFT_BEHIND_SECONDS;
        let old: Vec<(String, String)> = sqlx::query_as(
            "SELECT run_id,owner_id FROM requester_run_slots WHERE released<>1 AND reserved_at<=? AND substr(run_id,1,16)<>'followup-review:' ORDER BY owner_id",
        )
        .bind(before)
        .fetch_all(&self.app_pool)
        .await?;
        let mut gone = Vec::new();
        let mut account: Option<(String, Option<sqlx::SqlitePool>)> = None;
        for (rid, owner) in old {
            if account.as_ref().map(|(id, _)| id) != Some(&owner) {
                let path = self
                    .root
                    .join("user_data")
                    .join(&owner)
                    .join(format!("{owner}.db"));
                let pool = if path.exists() {
                    Some(self.for_user(&owner).await?.pool.clone())
                } else {
                    None
                };
                account = Some((owner.clone(), pool));
            }
            let Some((_, Some(pool))) = &account else {
                // The account's storage is gone, and every run in it.
                gone.push((rid, owner));
                continue;
            };
            let status: Option<String> =
                sqlx::query_scalar("SELECT status FROM run_index WHERE id=?")
                    .bind(&rid)
                    .fetch_optional(pool)
                    .await?;
            let ended = match status.as_deref() {
                None => sqlx::query_scalar::<_, i64>("SELECT 1 FROM docs WHERE key=?")
                    .bind(format!("manager_review:{rid}"))
                    .fetch_optional(pool)
                    .await?
                    .is_none(),
                Some(status) => matches!(status, "completed" | "cancelled" | "failed"),
            };
            if ended {
                gone.push((rid, owner));
            }
        }
        let mut released = 0;
        let mut tx = self.app_pool.begin().await?;
        for (rid, owner) in gone {
            // Still old: a slot taken again meanwhile is a live admission's.
            released += sqlx::query("UPDATE requester_run_slots SET released=1 WHERE run_id=? AND owner_id=? AND released<>1 AND reserved_at<=?")
                .bind(rid)
                .bind(owner)
                .bind(before)
                .execute(&mut *tx)
                .await?
                .rows_affected();
        }
        tx.commit().await?;
        Ok(released)
    }
}

/// The agent's limits for a new run of `actor`, inside the slot reservation's transaction:
/// their level's runs at once there, then (for a person not seen there in 30 days) its people
/// of the last 30 days, whom this run then counts with the level they use. Its people at once
/// never refuse a run (guest limits decision 6): a person past them waits in line at claim
/// ([`StorageStore::requester_claim_ready_within`]); here they only raise the owner's alerts, and a
/// limit of 0 (an agent that serves nobody) refuses as a full agent would. Operators and
/// administrators have no such limits. Returns the owner alerts (kind, percent, limit) this
/// run's place crossed, raised once the transaction commits.
async fn agent_admission(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    access: &access::authority::LiveAccess,
    actor: &str,
) -> Result<Vec<(String, u32, u32)>> {
    let limits = access.agent_limits;
    let mut alerts = Vec::new();
    if limits == access::authority::AgentLimits::default() {
        return Ok(alerts);
    }
    let agent = access.agent_id.as_str();
    let mine: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM requester_run_slots WHERE requester_id=? AND agent_id=? AND released=0",
    )
    .bind(actor)
    .bind(agent)
    .fetch_one(&mut **tx)
    .await?;
    if limits
        .runs_at_once
        .is_some_and(|runs| mine >= i64::from(runs))
    {
        return Err(anyhow!("Account run limit reached"));
    }
    if limits.users_at_once == Some(0) {
        return Err(anyhow!(AGENT_USERS_FULL));
    }
    if let (0, Some(at_once)) = (mine, limits.users_at_once) {
        let others: i64 = sqlx::query_scalar("SELECT COUNT(DISTINCT requester_id) FROM requester_run_slots WHERE agent_id=? AND released=0 AND admin=0 AND page_event=0 AND requester_id<>? AND requester_id<>?")
            .bind(agent)
            .bind(actor)
            .bind(&access.agent_owner_id)
            .fetch_one(&mut **tx)
            .await?;
        alerts.extend(crossed_alerts(
            webagent_engine::usage_ledger::ALERT_AGENT_AT_ONCE,
            agent,
            others,
            at_once,
        ));
    }
    // Otherwise a stranger's outside agent could fill the agent with throw-away guests and shut
    // new people out.
    if access.outside_visitor {
        return Ok(alerts);
    }
    let now = webagent_host_core::now() as i64;
    sqlx::query("DELETE FROM agent_users WHERE agent_id=? AND last_active<?")
        .bind(agent)
        .bind(now - AGENT_USER_WINDOW)
        .execute(&mut **tx)
        .await?;
    if let Some(users) = limits.users {
        let known: Option<i64> =
            sqlx::query_scalar("SELECT 1 FROM agent_users WHERE agent_id=? AND user_id=?")
                .bind(agent)
                .bind(actor)
                .fetch_optional(&mut **tx)
                .await?;
        if known.is_none() {
            let count: i64 =
                sqlx::query_scalar("SELECT COUNT(*) FROM agent_users WHERE agent_id=?")
                    .bind(agent)
                    .fetch_one(&mut **tx)
                    .await?;
            if count >= i64::from(users) {
                return Err(anyhow!(AGENT_USERS_FULL));
            }
            alerts.extend(crossed_alerts(
                webagent_engine::usage_ledger::ALERT_AGENT_USERS,
                agent,
                count,
                users,
            ));
        }
    }
    sqlx::query("INSERT INTO agent_users(agent_id,user_id,last_active,level_id) VALUES(?,?,?,?) ON CONFLICT(agent_id,user_id) DO UPDATE SET last_active=excluded.last_active,level_id=excluded.level_id")
        .bind(agent)
        .bind(actor)
        .bind(now)
        .bind(&access.capability_level.id)
        .execute(&mut **tx)
        .await?;
    Ok(alerts)
}

/// The owner alerts one more person on `agent` crosses: `before` of `limit` were counted.
fn crossed_alerts(kind: &str, agent: &str, before: i64, limit: u32) -> Vec<(String, u32, u32)> {
    let before = u64::try_from(before).unwrap_or(0);
    webagent_engine::usage_ledger::crossed(before, before + 1, u64::from(limit))
        .into_iter()
        .map(|level| {
            (
                webagent_engine::usage_ledger::agent_alert(kind, agent),
                level,
                limit,
            )
        })
        .collect()
}

/// The owner alert (kind, limit) for an agent limit that refused a new run: the agent's people
/// of the last 30 days, or a level's runs at once there.
fn refused_alert(
    access: &access::authority::LiveAccess,
    error: &anyhow::Error,
) -> Option<(String, u32)> {
    use webagent_engine::usage_ledger as ledger;
    let limits = access.agent_limits;
    let (kind, limit) = match error.to_string().as_str() {
        AGENT_USERS_FULL => (ledger::ALERT_AGENT_USERS, limits.users?),
        "Account run limit reached" => (ledger::ALERT_LEVEL_LIMITS, 0),
        _ => return None,
    };
    Some((ledger::agent_alert(kind, &access.agent_id), limit))
}

/// What a reconcile does to one slot row.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Slot {
    /// Insert a held slot for an unfinished run that has none.
    Hold,
    /// The run finished: released for good.
    Finish,
    /// The run is stopped, paused, parked or in recovery: set aside until it resumes.
    Set,
    /// The run resumed: held again, at the end of the line.
    Retake,
}

impl Slot {
    fn finished(terminal: bool) -> Self {
        if terminal {
            Self::Finish
        } else {
            Self::Hold
        }
    }
}
