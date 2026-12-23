---
status: not pursued
summary: Renewal records (administrator_host:<sid>) of open sessions; measured 0 records 2026-12-22; not pursued 2026-12-23
---

# Remove renewal records of finished sessions

**Not pursued 2026-12-23** (roadmap triage with the user). Rejected for now: measured 0 records on 12-22, so there is nothing to clean. What would bring it back: the "Take it up when" conditions at the end.

A long build call writes `administrator_host:<sid>` (administration `tools.rs`
`register_renewal`), and the renewal watcher (`watch.rs` `renew_jobs`) leases it until the record
goes. It goes only when authority changes (the watcher revokes and deletes it), when the session
is stopped or restricted (`crates/app-runs`), or when the session itself is deleted (session-scoped
storage). A session whose builds simply finished keeps its record: since 12-21 it costs one idle
broker lease every 120 s (`config/administration/job-renewal.json`), and a record whose run record
is gone fails its authority lookup as "unavailable" and is skipped, kept, every pass. The list is
capped at 32 records per user, so many stale records could also crowd out a live one.

Removal is not just "delete when the lease renewed nothing": the same lease keeps the session's
open broker tasks owned (the broker orphans a task after 300 s without one), and the document
store has no compare-and-delete, so a delete can race a new build call rewriting the record.
A safe design needs either a broker reply that also says whether any open task was kept alive
(then: nothing renewed and nothing kept alive for a whole idle period removes the record), or a
store compare-and-delete keyed on `registered_at`; and a record whose run record is gone should be
removed after a bounded number of "unavailable" passes rather than kept forever.

## Findings 2026-12-22 (session "running-chat-lookup", for "Optimization coordinator")

- **The lease is not idle.** With no build job running, a lease still keeps the session's open
  broker tasks owned (`build-service/host.py`, `administrator_host_lease`:
  `scheduler.store.keep_alive(..., SESSION_TASK_KEEP_ALIVE_SECONDS)` "while it waits on the
  user"). A record is therefore still needed after a session's builds end, while that chat stays
  open. Sessions that are stopped, restricted or deleted, or whose authority changed, already lose
  the record. "Remove when the session finished" has nothing extra to remove.
- **The broker reply cannot prove a record is unused.** It returns only `{"updated": n}` (jobs
  renewed), not whether an open task was kept alive.
- **Measured on development (counts only, read-only):** 0 `administrator_host:` records and 0
  `administrator_renewed:` states in the administrator's database, so 0 with a missing run record
  and 0 for open sessions without an open task. With no records, a pass leases nothing. (The
  broker does not log lease calls, so its journal says nothing about lease activity.)

**Decision (Optimization coordinator, 2026-12-22):** nothing to build now.
- *Option B* (drop a record after 5 consecutive passes in which the store answered "run record
  does not exist"; read errors count nothing; re-read before delete) has nothing to clean.
- *Option A* (a broker lease reply that also reports kept-alive open tasks, then remove a record
  after a whole idle period that renewed no job and kept no task, with a compare-and-delete on
  `registered_at`) is parked. It needs a broker install for no measured gain.

**Take it up when** more than 20 records belong to open sessions without an open broker task, a
renewal pass costs more than about 1 s, or records whose run record is gone start to appear.
