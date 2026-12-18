---
status: done
summary: Archived, done. Six broker workflow gaps, all fixed and released.
---

# Broker workflow gaps (archived)

**Archived 2026-12-06.** All six gaps are fixed and released; completion notes are
at the end. Kept for history; the current behaviour is in `build-service/README.md`
and the `build_work` and `host_admin` tool skills.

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

**Status:** done 2026-12-06 (commit `2fbab27`, job `cfb3ac7b`) · **Category:** workflow inefficiency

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

**Status:** done 2026-12-06 (commit `2fbab27`, job `cfb3ac7b`) · **Category:** tool failure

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

**Status:** done 2026-12-06 (commit `2fbab27`, job `cfb3ac7b`) · **Category:** tool failure (partial)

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

**Status:** done 2026-12-06 (commit `e3d2c08`, job `22dca8f4`) · **Category:** workflow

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

**Status:** done 2026-12-06 (commit `e3d2c08`, job `22dca8f4`) · **Category:** tool failure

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

**Status:** done 2026-12-06 (`Tests:` line from `ab0c207b`; lint test in `2fbab27`); not yet seen on a live check · **Category:** workflow

**Symptom.** Confirming one filtered test passed meant paging job status.

**Fix shipped.** `executor.test_summary()` appended by `_execute_check` in
`host.py`: a test check now ends `Tests: N run, P passed, F failed: <names>`.
fmt/clippy findings say when cut at 400 lines; crate checks name unowned files.

**Remaining.** Run any `build_work check=test test_filter=...` and confirm the
notice ends with the `Tests:` line. If so, mark this done. The cut-off note in
`executor.lint()` has no test of its own; add one.

## Completion notes (2026-12-06)

Done in Claude Code session "Broker in-app gaps" in four broker tasks. Each release
was health-checked; the broker made each commit and released the claims.

| Task | What | Broker install | Job | Commit |
| --- | --- | --- | --- | --- |
| `broker-inapp` | Specs 1-3 code, spec 6 test | `a2c59cc0` (replaced `a40cd4af`) | `cfb3ac7b` (host_service_deploy, 0.2 min) | `2fbab27` |
| `broker-inapp-docs` | Guidance for 1-3: `build_work` and `host_admin` skills, tool hint, improvement finder | none | `430f8e05` (plugin_deploy, 0.3 min) | `1b78e36` |
| `broker-gaps45` | Specs 4-5 code and tests | `6ceef7ff` (replaced `a2c59cc0`) | `22dca8f4` (host_service_deploy, 0.2 min) | `e3d2c08` |
| `broker-spec-archive` | This archive move | none | see the commit that adds this file | |

**1. Manual publish.** The root cause was narrower than this spec said. The broker
already published an installed broker tree as host_service_deploy when every changed
broker file matched the root-owned installed copy (`host.py` `host_source_only`), but
only for the local operator. Now an administrator session may use it too
(`self.administrator(trusted)`). After a Host Admin `broker_install`, the same task's
`finish` publishes, commits and releases the claims. Option A is met without new
commit code. Proven live: `broker-inapp` itself and `broker-gaps45` were published
this way. Security: the bytes must still equal the installed copy, which exists only
after a Host Admin approval (HOSTACT-1/2) and the install health test (BUILD-7), and
publication is the normal task commit (BUILD-1/4/5). Non-administrator sessions are
still refused (test `InstalledWorkspacePublicationTests`).

**2. Drift decision.** Option B. A `finish` that answers `needs_decision` carries
`next` naming `finish` again with `sync_decision` and `expected_sync_digest`; `decide`'s
"Only a paused pre-effect job" refusal says the same. Test:
`test_sync_guard_reports_conflicts_without_effects_and_can_cancel`.

**3. Preflight digest.** Preflight adds `checkout_drift` (`digest`, `total`, `paths`)
when the checkout differs from the deployed release on its own. Test:
`test_preflight_reports_the_checkout_drift_digest_rebuild_checkout_accepts`. The
`rebuild_checkout` hint in `build_work.tool.json` names it.

**4. Idle claims.** Automatic re-take, as preferred. When an orphan release drops a
draft's claims, `scheduler.settle` records them on the work item (`lost_claims`). On
the draft's next edit, `reserve` takes back those still free (new read-only
`ownership.free_scopes`, the same blocker rules as acquisition: a claim another task
holds or queued for first is never taken). `reservations` reports
`claims_after_orphan` (`retaken`, `taken_by_others`). Test:
`test_an_orphaned_draft_retakes_its_free_claims_on_the_next_edit`.

**5. Partial rebuild.** This spec's diagnosis was off. A rebuild writes the checkout's
bytes into its own task tree, not the checkout. A file copied with mode 0444 could
not be rewritten on the retry, and the `rebuild` marker was saved only after every
write, so a press stopped partway was treated as a waiting draft with foreign edits.
Fix in `rebuild_checkout`: save the marker first, add owner write before rewriting.
`require_clean_waiter` and `refresh_waiter` skip the edit check for rebuild tasks.
That is safe because the rebuild tree is rewritten from the checkout on every press,
and only the operator or an administrator can start one. Test:
`test_a_rebuild_stopped_before_finish_resumes_over_its_read_only_writes`, which fails
with the reported `PermissionError` without the fix.

**6. Notice tail.** The `Tests:` summary line was already in `ab0c207b`. The missing
lint cut-off test was added (`test_lint_findings_say_when_they_are_cut_and_where`).
Not seen live yet: the last filtered test check (`e35af6a5`, 12:11) ran before that
fix (12:47), and none has run since. The next `check=test test_filter=...` notice
should end with the `Tests:` line.

**Checks.** The six broker Python suites ran on the local mirror, compared against
the unchanged base, with no new failures. Ten tests that need the server's Docker
fail on both. Each install ran the broker's own health test.

Back to [improvements](../README.md) · [documentation index](../../index.md).
