---
title: "Work attempts"
status: living
summary: "Work attempts on tracker entries: claims with leases, lapses, live settings, and what broker tasks claim and finish by themselves; a part of Issue Reporting"
index: false
covers: crates/modules/issue_reporting/src/attempts.rs, config/issue_reporting/**, crates/modules/administration/host/api/known_issues.rs
---

# Work attempts

Part of [Issue Reporting](../issue-reporting.md).

An `in_progress` entry means someone is working on it now, not that someone once claimed it
(`src/attempts.rs`). `work_attempts(id, entry_id, worker, broker_task, started_at,
last_seen_at, lease_minutes, lease_expires_at, state, ended_at, end_reason, handoff_note,
takeover_of, had_effect, noted)` holds one row per try; a partial unique index allows one
`active` attempt per entry.

- `claim` (`entries`, optional `broker_id` and `lease_minutes`) starts an attempt per entry and
  returns `attempts` (`{entry, attempt, lease_expires_at, takeover_of}`). A task's `begin` event adopts
  a live attempt on its issues that names no task, and its `released` event also finishes its
  attempts that lapsed while they were still the newest on the entry. An entry held by a
  live attempt is skipped with who holds it; `force` with a `reason` ends that attempt
  `taken_over` and queues a note to its broker task. Claiming an entry whose last attempt
  lapsed or was released links it in `takeover_of`.
- `touch` (`attempts`) renews; `set_lease` (`attempts`, `lease_minutes`) changes one attempt's
  lease; `release` (`attempts`, `reason` `blocked`, `deferred` or `gave_up`, `handoff`) ends
  it `released` and moves the entry to `open` (`deferred` for that reason) with the handoff
  as a comment. A stale attempt id is refused with what replaced it ("superseded by attempt N").
- `resolve` ends the attempt `finished`. It refuses (`refused`) entries a live attempt of
  someone else holds unless the caller passes that attempt in `attempts`, or `force` with a
  `reason`. Resolutions the app makes itself (a release fixed it, a detected cause works
  again) end attempts too. `merge` and `set_status` end them `released`.
- A lease runs out at `lease_expires_at`. Every tracker read (`search`, `get`, the page) and
  the build audit poll (every `sweep_seconds`) lapse such attempts: the entry goes to
  `open` when its task changed nothing, and to `needs_review` when it applied, queued or
  released work, or when the attempt had a broker task whose effects were never reported.
  It never silently goes back to `open`. A lapse and a claim each change the attempt and the entry in one transaction.
  Each lapse adds a comment. `merge` ends the attempt only when the merge happened.
- Live settings in `config/issue_reporting/work-attempts.json` (descriptors beside it; All
  Settings and the change tools save it as `work_attempts`, checked by the same parser):
  `lease_minutes` (30), `max_lease_minutes` (480), `sweep_seconds` (300),
  `renew_from_broker` (true), `lapse_without_effect` (`open` or `needs_review`).
- On first open each database moves entries left `in_progress` by older claims: with a
  claimed task to `needs_review`, otherwise to `open`, each with a comment (none were
  `in_progress` on dev when this shipped).
- Once a minute the build audit poll sends the broker action `issue_attempts` (`tasks`
  holding attempts, takeover `notes`, `acked` event ids) and applies its answer: a note
  stops once the broker lists it `noted`, an alive task (open, not suspended, its session
  still renewing, or its release queued or running) renews its attempts, a task that applied, queued or released sets `had_effect`, and
  task events `begin` (claims the issues a task names), `released` (entries `unverified`
  with the commit) and `ended` (abandoned: lapse now). A task names issues with `begin`
  `issues` (in-app `build_edit`/`build_work`, `buildctl.py begin --issues 12,34`,
  `tools/broker-cycle.py begin --issues`) or "issue #12" / "issues=12,13" in its summary or
  purpose; the broker side is in `build-service/README.md` "Issue work attempts". A failed
  release sends no event: the task stops renewing and its attempts lapse by the rules above,
  unless it is reopened. A reopened task sends `begin` again, so lapsed entries are claimed again.
- A `begin` that names an entry it cannot claim (no such entry, closed or parked, or held by someone
  else) still claims the others. The task gets a note naming each number left out and why
  (`unclaimed_notes`), because its release will not mark those fixed. An entry the task already
  holds is left as it is.
