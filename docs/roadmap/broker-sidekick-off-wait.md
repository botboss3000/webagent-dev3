---
status: planned
summary: "buildctl sidekick off --wait": switch the sidekick off and return only when no broker job still runs on it (parked 2026-12-21)
---

# Sidekick off, then wait until it is empty (parked 2026-12-21)

**Scheduled 2026-12-23** (roadmap build agreed with the user). Grouped with the other small broker fixes.

Idea: `buildctl sidekick off --wait` (and the same for `checks-off`) switches the live sidekick switch off
and returns only when the sidekick holds no running broker job (a release's test half, a check, a merge
precheck, a compile ahead). It takes a timeout and, when the timeout passes, names the job still running.

Why: the live switch only blocks NEW sidekick starts. `executor.sidekick` returns nothing while the state is
switched off, and compile ahead, checks, the merge precheck and a release's test half all ask it first. A job
already on the sidekick keeps running. So every tester measurement script waits for an empty sidekick itself
before each level (12-21, session Lane measurement).

Benefit: one supported command for anyone who needs the sidekick for testing; no hand-written wait loops; fewer
invalid measurements.

Risk that stopped it: not needed today since the scripts do the wait; a wait that holds while releases keep
pre-empting could hang without the timeout; a small broker change that needs a broker install.

Design outline:

- Same command path as `sidekick off` (`buildctl.py` `sidekick` action), plus `--wait` and `--timeout SECONDS`.
- After the switch is written, poll the sidekick's own status (the same call the broker uses to claim it) until
  no job holds it. Exit 0 when empty; exit 1 on timeout, printing the job id and its kind.
- A job that finishes while the switch is off starts nothing new behind it, so the wait ends by itself.

Also note: `scheduler.sidekick.compile_ahead` itself changes only with a broker restart (the host's own
description says so). That matters only for switching compile ahead off alone; the live switch stops it as
part of stopping everything on the sidekick.
