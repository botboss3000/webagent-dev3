---
status: roadmap
summary: Renewal records (administrator_host:<sid>) of finished sessions are never removed; they keep an idle lease every 120 s
---

# Remove renewal records of finished sessions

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
