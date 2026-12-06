# Broker workflow gaps

Six related gaps in the build broker (`build-service/`), found 2026-12-06 while
shipping a series of broker and app releases. None breaks the app; each costs
manual operator round trips, retries or workarounds. They share code, so read
this whole file before starting any one.

## Shared context

- Broker code: `build-service/host.py` (service, job view `_view`, checks
  `_execute_check`, sync/drift, finish), `build-service/scheduler.py` (claims,
  `ensure()`, orphan release), `build-service/lifecycle.py`,
  `build-service/executor.py` (check/test/lint execution). Python tests:
  `tests/test_build_service.py`, `tests/test_scheduler_executor.py`.
- **Release lane for every spec here:** broker-only changes cannot go through
  `build_work finish` (it refuses them). Ship with
  `host_admin request broker_install {task_id, tree_hash}` (tree_hash = the
  64-hex task id) **only when none of your jobs run or queue** (a job whose
  receipt changes during restart fails the health test and rolls back). The
  install's health test runs the Python tests. Afterwards ask the local
  operator to publish the installed tree; abandon your draft when they ask
  (they need its `module:broker` claim), then wait for their "done". Never use
  `--allow-stale-tree`. Spec 1 below exists to remove that last manual step.
- Operator handoff format that worked: what to publish (task id, inputs
  digest, "byte-identical to running release X"), files changed against the
  last published commit, "tell me and I'll abandon the draft".
- Guidance to update with any behaviour change: `build_work` and `host_admin`
  tool skills under `abilities/Administrator/host_admin/tools/`, and
  `build-service/README.md` (indexed in `docs/index.md`).

## Priority

1 (biggest cost) > 2 > 3 > 5 > 4 > 6 (probably already fixed; verify only).

---

## 1. Every broker install needs a manual operator publish (s15.5)

**Status:** done (2fbab27): after a Host Admin `broker_install`, an administrator session's `finish` on the same task publishes it as host_service_deploy; no operator step · **Category:** workflow inefficiency

**Symptom.** After a successful `broker_install`, the next install is refused
as `stale_tree` until a local operator copies the installed tree into the
checkout and runs a host-service release. This happened five times in one
session (installs `bdb5b602`, `36ab6998`, `5e335b4f`, `08be9367`, `a40cd4af`;
published as `9cfa23f5`, `0ac2a668`, `5e6e7e36`, `8e4b4ea0`, `ab0c207b`). Each
cycle: agent writes a handoff, operator checks bytes, agent abandons draft,
operator publishes, operator confirms.

**Root cause.** The install path writes the tree to the broker release dir but
does not commit it to the checkout; the stale check compares the next task's
base against checkout HEAD, which still lacks the installed files.

**Code locations.** `broker_install` handling and stale-tree check in the host
helper (`build-service/host_helper.py`, search `stale`); release commit logic
in `host.py` (search `host_service_deploy`, `closeout`).

**Proposed fix (choose one; A preferred).**
- A. After a healthy install, the broker commits exactly the installed paths to
  the checkout itself (same path as a normal release closeout), then releases
  the task's claims and closes it. Removes the operator step entirely.
- B. `stale_tree` accepts a base whose differing files are byte-identical to
  the currently installed release. Smaller, but the checkout still drifts until
  someone publishes.

**Acceptance.** Two consecutive broker installs from two drafts succeed with no
operator action between them; `preflight` shows no `build-service/` drift after
the first; Python test covering the commit/acceptance path.

**Pitfalls.** The host helper is root-equivalent: changing it also needs a
`supervisor_update` after install. Do not weaken the stale check for trees that
differ from the installed release (that guard prevents rolling back other
writers' work).

---

## 2. `finish` with drift returns needs_decision but `decide` cannot answer it (s15.7)

**Status:** done (2fbab27): the `needs_decision` reply has `next` naming `finish` with `sync_decision`; `decide`'s refusal says the same · **Category:** tool failure

**Symptom.** `build_work finish` on a task whose checkout has drifted returns
`needs_decision` with an `expected_sync_digest`, but creates no paused job.
Calling `decide` then fails because it only answers a paused job. Workaround
(now in the `build_work` skill): resend `finish` with `sync_decision` and
`expected_sync_digest`.

**Proposed fix.** Either (A) make `decide` accept a task-level pending decision
when no job is paused, or (B) change the `needs_decision` text to name the
working call (`finish` again with `sync_decision`). B is a one-line message
change and should ship regardless; A only if decide is meant to be the single
answer path.

**Code locations.** `host.py`: search `needs_decision` and the `decide` action.

**Acceptance.** Python test: finish with drift → the returned text names the
call that works, and that call succeeds.

---

## 3. Preflight hides the checkout-only digest `rebuild_checkout` needs (s15.6)

**Status:** done (2fbab27): preflight reports `checkout_drift` (digest, total, paths) · **Category:** tool failure (partial)

**Symptom.** `rebuild_checkout` requires `expected_sync_digest` of the
checkout's own drift, but `preflight` inside a task reports only the task's
sync digest. An agent cannot clear checkout drift without the operator.

**Proposed fix.** Add a `checkout_drift_digest` (and drifted path list) field to
the preflight output; name it in the `rebuild_checkout` refusal hint in the
`build_work` tool.json `hints`.

**Acceptance.** Python test: a drifted checkout's preflight returns the digest
that `rebuild_checkout` then accepts.

---

## 4. Idle drafts are orphan-released after ~2 h and lose their claims (s15.9)

**Status:** open (edits fixed, claims still lapse) · **Category:** workflow

**Symptom.** A draft idle about two hours is orphan-released. The cached
`ownership_epoch` refresh in `scheduler.ensure()` (shipped this session) lets
edits and checks continue, but the file claims are gone, so another task can
take them and the draft must `reservations` + `recover` first.

**Proposed fix (decide first).** Options: re-acquire the draft's previous
claims automatically on its next write when still free; or extend the grace for
drafts with recent check/install activity; or a `heartbeat` the session sends.
Prefer automatic re-acquire: no new timers.

**Acceptance.** Python test with a simulated orphan release: the next edit
re-takes free claims and reports which were lost to another task.

**Pitfalls.** Never steal a claim another task took in the meantime.

---

## 5. A rebuild stopped partway cannot resume (s15.4)

**Status:** open · **Category:** tool failure

**Symptom.** If `rebuild_checkout` (or a release writing the checkout) stops
midway, checkout files left mode 0444 block the rewrite on retry, and the task
then refuses with "Waiting task contains edits". The operator must abandon and
restart.

**Proposed fix.** Make the checkout write idempotent: chmod u+w before
rewriting files the broker itself made read-only, and let a resumed rebuild
recognise its own partial writes (compare against the frozen inputs) instead of
treating them as foreign edits.

**Acceptance.** Python test: interrupt a rebuild after N files, rerun, it
completes and the tree matches the inputs.

---

## 6. Notices show only the log tail (s15.8)

**Status:** done: lint cut-off test added in 2fbab27; confirm the `Tests:` line on the next filtered test check · **Category:** workflow

**Symptom.** Confirming one filtered test passed meant paging job status.

**Fix shipped.** `executor.test_summary()` appended by `_execute_check` in
`host.py`: a test check now ends `Tests: N run, P passed, F failed: <names>`.
fmt/clippy findings say when cut at 400 lines; crate checks name unowned files.

**Remaining.** Run any `build_work check=test test_filter=...` and confirm the
notice ends with the `Tests:` line. If so, mark this done. The cut-off note in
`executor.lint()` has no test of its own; add one.

Back to [improvements](../README.md) · [documentation index](../../index.md).
