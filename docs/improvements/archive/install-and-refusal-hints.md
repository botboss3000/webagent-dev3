---
status: done
summary: Archived, resolved. Broker install, stale-tree and refusal hints.
---

# Broker install, stale-tree and refusal hints

**Archived 2026-12-10.** All items resolved: most on 2026-12-09 (broker tasks `refusal-hints`, `path-hint`); item 7 by `check=python_test` (`5728d00`) and the zero-match test filter failure, item 1 by install lineage (both broker task `test-advice-lineage`).

Found while publishing item 1 of
[stale-base-and-closed-gallery](stale-base-and-closed-gallery.md) (the stale-base
preflight warning) plus the admin-attestation fix needed to publish it. Every item
below cost at least one retry in that session; item 1 cost three full install
cycles.

## 1. An installed-but-uncommitted release makes every later install look like a rollback

- **Status:** resolved 2026-12-10 (broker task `test-advice-lineage`): installs record lineage (`install-lineage.json`); a tree passes the revert guard for a never-committed installed release only when it carries every line that install added
- **Category:** broker lifecycle, workflow friction
- **Symptom:** A task tree installs with `host_admin broker_install` (health test
  passes), then its `finish` is cancelled before any effect. The live broker now
  runs bytes that exist in no release commit. Every later `broker_install` of any
  tree is refused as `Tree would revert the installed …`, including a fresh task
  cut from current `HEAD` that only adds a few lines, because the tree does not
  contain the live-but-uncommitted bytes.
- **Evidence:** install `e45cada12aff30f60f5409c7fdb92db` installed tree
  `32d8b4ca…` as release `a7211038fdd5`; the follow-up `finish` was cancelled with
  `Installed host source changed after admission` (job `fc826bc0`, and again
  `65d6ab65`; both `phase: admitted`, `promoted: false`). Checkout
  `build-service/host.py` then had 9703 lines and no `_base_behind_report`, while
  the running release had it. Installs `78f9b77b…` and `9210d071…` of two later
  fresh trees both failed the same way.
- **Root cause:** `stale_tree()` accepts a tree as a base only when the installed
  bytes appear in `committed_blobs()` (a `git log` over the checkout), so an
  installed tree whose finish never committed is indistinguishable from a
  rollback. The guard's assumption "installed bytes are in history" holds for
  every normal release and breaks exactly when the publish step fails.
- **Code locations:** `build-service/lifecycle.py` `stale_tree` ~32–58 and the
  install path ~160–165; `build-service/host.py` `_release_plan` ~6722–6782
  (broker-install refusal); `host_helper.py` `broker_install` ~183–243.
- **Proposed fix:** record install lineage: when `broker_install` succeeds, persist
  `{request_id, task_id, tree_hash, installed_release}` on the broker, and let
  `stale_tree()` treat that exact tree as an allowed base when the release's bytes
  still match the installed copy. Alternative: commit the installed `build-service/`
  bytes during install (or mark them committed) so history matches what runs.
- **Acceptance:** install tree A, cancel the finish before effects, then install a
  fresh tree B cut from current `HEAD` that does not contain A's changes — B is
  refused only if it really reverts A's files (and names them); with A's changes
  re-applied, B installs with no `allow_stale_tree`.
- **Release lane:** broker (`build-service/`) → broker task + `broker_install` + `finish`.
- **Pitfalls:** do not weaken the revert guard for trees that lost files; lineage is
  keyed by tree hash and installed release, not by task label.

## 2. A broker install failure keeps only ~200 characters, cutting the file list

- **Status:** resolved 2026-12-09 (broker task `refusal-hints`): failed requests keep the last 4000 characters
- **Category:** misleading results
- **Symptom:** the `host_admin check` result for a failed install ends mid-sentence:
  `… pass --allow-stale-tree for a deliberate rollback") RuntimeError: Tree would revert the inst`.
  The names of the reverting files — the only actionable part — are lost, so the
  agent must reproduce the refusal locally to learn them.
- **Evidence:** request `9210d0719f72bc062bd1abc8ae280cbb`, `state: "failed"`; the
  same cut appears in requests `78f9b77b…` and `ed1be6cd…`.
- **Root cause (likely):** the request record stores a fixed-length prefix of the
  lifecycle stderr; the interesting output is the last lines, which are cut.
- **Code locations:** `host_helper.py` `broker_install` ~183–243 and the save of the
  request result ~500–514.
- **Proposed fix:** keep the full stderr (cap at ~4 KB by keeping the tail, not the
  head) and add structured fields to the request output: `installed_release`,
  `tree_hash`, `stale_files`, `remedy`. Keep `error` as display text only.
- **Acceptance:** a stale install failure names every reverting path and both
  remedies in the request record itself.
- **Release lane:** broker (`host_helper.py`).
- **Pitfalls:** the record is persisted with the request; cap the size but keep the
  tail where the exception prints.

## 3. `tree_hash` is named by the refusal but returned by no action

- **Status:** resolved 2026-12-09 (`refusal-hints`): `status` and `preflight` return `tree_hash`; the refusal names them
- **Category:** guidance gap, workflow friction
- **Symptom:** `finish` refuses with "Request host_admin broker_install with this
  task_id and its tree_hash", but `begin`, `status`, `preflight` and the refusal
  itself carry no `tree_hash`. The agent had to infer it from the last segment of
  `workspace_path` (and confirm it against `buildctl.install_broker`'s
  `tree.parent.name`).
- **Evidence:** `build_work preflight` for `admin-host-publish-attestation-r2`
  returned `broker_install_required: true` and a refusal naming `tree_hash`, with
  no such field; `status` returns `workspace_path` but no hash.
- **Code locations:** `build-service/host.py` `_release_plan` ~6776 (refusal text),
  the `preflight` branch; `build-service/buildctl.py` `install_broker` ~265–295.
- **Proposed fix:** return `tree_hash` in `begin`, `status`, `preflight` and the
  `finish` refusal; name it in the refusal as `"tree_hash": "<hash>"`.
- **Acceptance:** an agent can copy `tree_hash` from the tool result into
  `host_admin` `broker_install` without reading the workspace path.
- **Release lane:** broker (`build-service/host.py`).
- **Pitfalls:** it is the tree directory name, not the task id; label and id are
  not interchangeable.

## 4. `take_over` demands an argument shape it then refuses

- **Status:** resolved 2026-12-09 (`refusal-hints`): `request_id` (added by the in-app tool) no longer breaks the administrator argument check
- **Category:** tool refusal / guidance
- **Symptom:** both documented forms fail. `{"action":"take_over","broker_id":…,"reason":…}`
  returns "administrator take_over takes task_id and reason"; switching to
  `{"task_id":…,"reason":…}` returns "unsupported build_work argument for action
  take_over: reason". Dropping `reason` is the only accepted call, i.e. the reason
  is unreachable in an admin session.
- **Evidence:** three consecutive refusals in this session
  (`call_f29772cb…`, `call_4f346a34…`, `call_4652fe7e…`).
- **Root cause:** the refusal text and the argument whitelist disagree about
  whether `reason` is accepted for an administrator taking over their own task.
- **Code locations:** `build-service/host.py` `take_over` handler; the `build_work`
  skill's action table (row `take_over`).
- **Proposed fix:** accept `reason` always (optional), and make the two refusals
  quote the accepted keys in one consistent list.
- **Acceptance:** one call with `task_id` + `reason` succeeds and records the reason.
- **Release lane:** broker (handler) and the `build_work` skill (live file).
- **Pitfalls:** keep refusing to guess revision/epoch.

## 5. `reserve` on an orphaned task names neither the state nor `recover`

- **Status:** resolved 2026-12-09 (`refusal-hints`): `reserve` on an orphaned task names `recover` and the kept draft
- **Category:** misleading results
- **Symptom:** reserving paths on a task whose heartbeat lapsed returns
  "Ownership cannot expand in this state". The working next call is `recover` with
  the revision and epoch from `status`, which the message does not name; an earlier
  `file_edit` on the same task said "begin a new task", which is wrong for an
  orphaned task with a preserved draft.
- **Evidence:** `reserve` → `{"error_kind":"broker_rejected","output":"Ownership
  cannot expand in this state"}`; `recover` with `expected_revision: 2,
  expected_epoch: 1` then succeeded and moved the task to `waiting`/`owned`.
- **Code locations:** `build-service/host.py` `reserve` and `recover` handlers; the
  orphaned-task error text.
- **Proposed fix:** have both refusals name the state (`orphaned`), the exact call
  (`recover` with `expected_revision`/`expected_epoch` from `status`) and the fact
  that the draft and claims are preserved.
- **Acceptance:** an agent that reserves or edits an orphaned task reaches `recover`
  without a wrong "begin a new task" detour.
- **Release lane:** broker (`build-service/host.py`).
- **Pitfalls:** `begin` is still correct for an abandoned task; keep the two apart.

## 6. The `build_work` skill does not describe install → finish → commit

- **Status:** resolved 2026-12-09 (`refusal-hints`): `build_work` skill names `tree_hash` and finishing right after install
- **Category:** guidance gap
- **Symptom:** the skill documents the broker-only refusal and `broker_install`, but
  never states the order (install the tree, then `finish` the same task to publish
  it as `host_service_deploy`) nor that a cancelled post-install `finish` leaves the
  live release uncommitted and blocks later installs (item 1). This session learned
  it from three failed cycles and `build-service/README.md`.
- **Evidence:** `build-service/README.md` ~378–384 states the admin lane and the
  order; the `build_work` skill's "Dependency bases and retries" and finish
  sections do not.
- **Code locations:** `abilities/…/build_work` skill text; `build-service/README.md`
  ~378–384.
- **Proposed fix:** one short paragraph in the skill: the two-step host publish, the
  `administrator` attestation requirement, and the consequence of an interrupted
  post-install finish.
- **Acceptance:** a fresh agent names both steps and the commit requirement before
  its first broker-only finish.
- **Release lane:** skill text (live file).
- **Pitfalls:** do not restate the whole README; link it.

## 7. `check=test` has no Python unit-test stage

- **Status:** resolved 2026-12-10: `build_work check=python_test` (commit `5728d00`) runs broker Python tests; a `check=test` whose filter matches no Rust test now fails instead of reporting success (`test-advice-lineage`)
- **Category:** test coverage, verification gap
- **Symptom:** `tests/test_admin_build.py` changes cannot be validated in-app.
  `build_work check=test` with a Python test name runs the Rust executor, matches
  no test and reports success with 0 tests, which reads like a pass.
- **Evidence:** job `491412fc-4818-4c82-bbaa-be0f8ed2a498` ran with filter
  `test_preflight_names_a_promoted_release_that_changes_a_file_the_task_reads` and
  matched 0 tests; `_execute_check` (`host.py` ~7292–7356) dispatches only to the
  Rust/`cargo_task` path; `build-service/README.md` says Python suites are run
  manually with `python3 -B -m unittest` from `tests/`.
- **Code locations:** `build-service/host.py` `_execute_check` ~7292–7356;
  `build-service/README.md` test section.
- **Proposed fix:** add a bounded `python_unittest` check: for changed
  `tests/test_*.py`, run `python3 -B -m unittest` on the named test with a 600 s
  cap, return matched/failed names, and report "0 tests matched" as a failure for a
  named filter. Alternative (smaller): make a named-filter match of 0 tests a
  visible warning in the result and in the release stages.
- **Acceptance:** a change to `tests/test_admin_build.py` gets a real pass/fail for
  its named tests inside `check=test`, and a filter that matches nothing cannot be
  reported as passing.
- **Release lane:** broker (`build-service/`) → broker install + finish.
- **Pitfalls:** the suite must not run unbounded; keep the timeout and the existing
  Rust behaviour unchanged.

## 8. The duplicate guard holds a read-only `host_admin check`

- **Status:** resolved before 2026-12-09: `host_admin` `check` and `status` are on the retry guard's read-only list (`retry_guard.rs` `READ_ACTIONS`)
- **Category:** workflow friction
- **Symptom:** re-issuing the identical `{"action":"check","request_id":…}` after it
  was cut short was held as `possible_duplicate` and needed `_repeat_of`, even
  though a read changes nothing.
- **Evidence:** `call_c727059f…` held with `repeat_of: call_797e3405…`; the retry
  with `_repeat_of` returned the same request record.
- **Code locations:** the repeat guard's classification (`host_admin` request check);
  `host_admin` skill.
- **Proposed fix:** treat `check` and `status` reads as repeatable; keep the guard
  for request/write actions.
- **Acceptance:** two identical `check` calls both run.
- **Release lane:** app tool policy (root/host code) — not a broker file.
- **Pitfalls:** never exempt a call that can start an effect.

## 9. "Approved and running" reads like success in the `host_admin` skill

- **Status:** resolved 2026-12-09 (`refusal-hints`): `host_admin` tool skill says approval is not success
- **Category:** guidance gap
- **Symptom:** the result note "Approved and running. A background notice wakes this
  chat when it finishes." was taken as the install succeeding; the actual outcome
  arrived later as a failure notice. Nothing in the skill said a root request can
  fail after approval, or that `check` is the authoritative record.
- **Evidence:** requests `78f9b77b…` and `9210d071…` both returned that note, then
  failed with the stale-tree error.
- **Code locations:** `host_admin` skill, "Results" paragraph.
- **Proposed fix:** state that approval starts the work, that success is only
  `state: done`, and that `check` (or the background notice) is the authoritative
  outcome; suggest `check` before reporting success to the user.
- **Acceptance:** an agent reports "running", not "succeeded", after the request call.
- **Release lane:** skill text (live file).
- **Pitfalls:** short; one sentence is enough.

## 10. `file_read` refuses the absolute `/code/...` paths an agent already knows

- **Status:** resolved 2026-12-09 (broker task `path-hint`): the refusal names the checkout-relative form; readable roots unchanged
- **Category:** workflow friction
- **Symptom:** `file_read` and `file_search` on `/code/build-service/...` returned
  `denied_path` in a non-interactive run, while the checkout-relative path
  (`build-service/...`) worked. The refusal does not name the accepted root.
- **Evidence:** repeated `denied_path` refusals followed by the same read by
  relative path.
- **Code locations:** file tool policy (`denied_path` message); `codebase_admin`
  skill "Where source lives".
- **Proposed fix:** name the accepted roots in the refusal (`/workspaces/<session>`,
  `/code`, checkout-relative) and mention that `/code/<path>` and `<path>` are the
  same file when the task tree is the checkout copy.
- **Acceptance:** the first refused absolute read tells the agent the working form.
- **Release lane:** app tool policy (root code) plus skill text.
- **Pitfalls:** do not widen the readable roots.

## 11. One message covers two different host-source refusals

- **Status:** resolved 2026-12-09 (`refusal-hints`): authority and installed-bytes refusals have distinct messages
- **Category:** misleading results
- **Symptom:** a caller-authority failure and an installed-bytes mismatch both raise
  `PermissionError("Installed host source changed after admission")`, so a missing
  administrator attestation looks like a source mismatch and sent this session
  looking for a stale tree.
- **Evidence:** jobs `fc826bc0` and `65d6ab65` cancelled with that string while
  preflight planned `host_service_deploy` from the same installed bytes; `_run`
  rebuilt authority as `local_caller` only, dropping `administrator`.
- **Root cause:** `_run`'s `host_source_only` guard received
  `{"local_caller": …}` only; release jobs stored `user_id` but not the
  administrator attestation.
- **Code locations:** `build-service/host.py` `_run` ~9042–9044, finish-handler job
  dict ~8594, `Broker.administrator` ~5649, `host_source_only` ~6806–6829; test
  string in `tests/test_build_service.py:2453`.
- **Proposed fix:** the draft stores `administrator` on the job and passes it back
  into the guard (byte check unchanged). The follow-up improvement: raise distinct
  messages for "caller lacks host-publish authority" and "installed bytes differ".
- **Acceptance:** an admin `finish` after `broker_install` publishes as
  `host_service_deploy`; a mismatch under an authorized caller names the differing
  paths.
- **Release lane:** broker (`build-service/host.py` + `tests/test_admin_build.py`).
- **Pitfalls:** keep the installed-bytes comparison; attestation must come from
  admission, not from the request body.
