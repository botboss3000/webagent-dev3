---
status: deferred
summary: Broker with two sidekick machines (deferred 2026-12-23) - one runs a release's tests while the other compiles the next release ahead
---

# Two broker sidekicks (parked 2026-12-20)

**Deferred 2026-12-23** (roadmap triage with the user). Postponed: one sidekick is enough until compile-ahead and tests are measured slowing each other on it. What would bring it back: the measurements under "Before building" showing more than about a minute lost per release, and the user choosing to set up a second machine.

What it is: the broker uses one sidekick machine today (`scheduler.sidekick`, one host). This
upgrade lets it use two, so that a release's tests and the compile-ahead of the next waiting
release (in progress 2026-12-20, control project `work/broker-monitoring/compile-ahead-notes.md`)
each get a machine of their own instead of sharing one.

User decision 12-20: keep the single current sidekick (i7-10710U, 6 cores / 12 threads, about
15 W, 15 GB) and build compile-ahead on it first. Revisit this file when compile-ahead has
measured how much the two jobs slow each other on one machine.

Candidate second machine: HP ProDesk 600 G4 Mini, i5-8500T (6 cores / 6 threads, 35 W), 16 GB,
512 GB. Estimated 10-30 % faster than the current sidekick on a compile lasting minutes (it does
not slow itself under long load); not measured. Worth doing first on that machine: memory to
32 GB; optionally an i7-8700T (same socket and power).

## Design outline

- Settings: `scheduler.sidekicks`, a list of the entries `scheduler.sidekick` holds today (host,
  user, key, known_hosts, max_failures, pause_seconds) plus `roles` per machine: any of `tests`,
  `compile_ahead`, `precheck`, `checks`. The single `sidekick` entry keeps working as a list of one.
- One hold per machine, as today (`sidekick.py` lock, status file, pre-emption by rank). The
  broker picks, for each job, the free machine whose roles allow it; a release's tests take any
  machine and pre-empt a lower rank there. Rank order stays: release tests, compile-ahead,
  ahead-of-time merged check, ordinary checks.
- Each machine keeps its own warm compile target, cargo store and image store. A job stays on
  one machine from start to end; nothing is copied between sidekicks.
- Failure handling per machine: `max_failures` and `pause_seconds` count per host; a paused or
  unreachable machine is skipped and the work runs on the other or on the server, as today.
- Same image by ID and same source by digest on every machine; compiled programs are accepted
  only with the existing digest binding, so which machine compiled them never changes the app.
- Builds page: the "where" of each step names the machine (for example "sidekick 2").
- Operator commands: `buildctl sidekick status|pause|resume|checks-on|checks-off` take an
  optional host; without one they apply to all.

## Before building

1. Measure on one sidekick: how long compile-ahead waits for, or is slowed by, a release's tests.
   If that loss is under about a minute per release, this upgrade is not worth its cost.
2. Run the same optimised compile on the candidate machine for a direct comparison.
3. Decide whether more memory in one sidekick gives the same gain for less work.

## Cost

Broker: settings, machine choice, per-host failure counts, status and commands; about the size
of the checks-on-the-sidekick change. Host: install the sidekick account, keys, container
runtime and image on the second machine (the existing sidekick install steps, once more).
