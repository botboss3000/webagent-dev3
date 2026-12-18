---
status: done
summary: Archived, done. Release recovery friction in session 42594818.
---

# Session 42594818: release recovery friction (r18-r20)

**Archived 2026-12-13.** Every item is done: 1 (`6f5fe6a0`), 2 (`81f0659c`), 3 and 8 and 14 (no build needed), 4 (`c51df470`), 5 (`425d72ee`), 6 (`425d72ee`, stale-image rebuild), 7 (`a447de4a`), 9-12 (`2dadb2c4`), 13 (`65d3d4a6`), 15 (`7819eea6`), 16 (`7f7fac37`), 17 (`06bc187b`), 18-19 (`0c761530`), 20 (`7f1ffb64`).

Follows items 1-15 in [session-42594818-tool-friction](session-42594818-tool-friction.md).
Kept in its own file because new drafts start from the source checkout, which
lacked that spec's items 12-15 (deployed by `140025c6`, checkout promotion
conflicted); editing it here would have overwritten the deployed items.

## 1. Reconcile refused while the queue is busy names no job (report r18)

- **Status:** done (install 9ad73195, job 6f5fe6a0): `_queue_busy_error` in `build-service/host.py` names the running job and `build_work action=wait`; an unknown job says "Unknown broker job"
- **Category:** workflow friction
- **Symptom:** `reconcile` `adopt` for `140025c6` refused "release queue must be idle" without naming the running job; `build_work status` (28 KB, cut by the preview) and `maintenance status` (`busy: true`, `task_id: null`) did not name it either. A later retry worked.
- **Fix:** name the running job in the refusal and offer a `wait` that wakes when the queue is idle.
- **Release lane:** broker (Python) + test.

## 2. Repeat guard holds finish after a reopen (report r19)

- **Status:** done (job 81f0659c): a completed `reopen` clears that task's records in `crates/modules/engine/src/tools/retry_guard.rs` (`broker_task`)
- **Category:** workflow friction
- **Symptom:** `finish` on closed task `search-fits-preview-budget` returned only the old failure; after `reopen`, the identical `finish` was held as `possible_duplicate` and needed `_repeat_of`.
- **Fix:** key the repeat guard for `build_work finish` on the task's revision/epoch, so a reopen makes the next finish a new call.
- **Release lane:** Rust (repeat guard) + test.

## 3. New draft starts from source that lags the running release (report r20)

- **Status:** done, no new build: every task starts from the deployed release (`rebuild_checkout` docstring, `build-service/host.py`), from the Step 2 sync fix
- **Category:** workflow friction, data-loss risk
- **Symptom:** after adopted release `140025c6` (checkout promotion conflicted), a new draft held the old 63-line spec, so `file_edit` matched 0 times; releasing an edit to that file would have overwritten deployed items 12-15.
- **Fix:** start new drafts from the deployed release when the checkout promotion conflicted, or warn in `begin` and in the zero-match refusal which files differ from the running release.
- **Release lane:** broker (Python) + test.

## 4. Answering a paused release gives no end notice

- **Status:** done (job c51df470: `awaits_broker_job` in `crates/modules/engine/src/runtime/recovery.rs` follows `decide` replies)
- **Category:** workflow friction
- **Symptom:** `finish` for `5497bd78` paused (`needs_decision`) and its background call ended; `decide` returned `queued` with no background call, so the job's later failure sent no notice. The user saw it failed on the Builds page first.
- **Fix:** `decide` returns a background call (or re-arms the job's notice) like `finish`.
- **Release lane:** Rust (build_work tool) or broker + test.

## 5. Stage list hides the failed step

- **Status:** done (install 34c2d954, job 425d72ee: `detail_page` in `build-service/host.py`)
- **Category:** diagnosability
- **Symptom:** `status` `detail: "phases"` for `5497bd78` listed 17 `completed` stages; the job had failed at `building_api` ("Image checkpoint source changed"), which never appears there.
- **Fix:** add the terminal phase with its outcome and reason as the last entry, and lead every `detail` page with the job's `status` and `reason`.
- **Release lane:** broker (Python) + test.

## 6. Job status too large to show its result; checkpoint lost while paused

- **Status:** done. Detail pages lead with `status`, `reason`, `failure_line` (job 425d72ee); the default `status` reply is compact (counts plus `detail` pages, `_view` in `build-service/host.py`), and only `detail: "full"` returns everything. A release whose saved images were built from older source now rebuilds them from the merged source instead of failing with "Image checkpoint source changed" (`Runner.build`, counter `stale_images_rebuilt`; task `rebuild-stale-image-checkpoint`, broker install `02dba73f`). The user chose rebuild over asking the sync decision before building.
- **Category:** token cost, workflow friction
- **Symptom:** full `status` for `5497bd78` was 131 KB, cut by the preview before `status`/`reason`; only the task-level status showed the failure. The job built images, then waited for a decision while other releases changed source, so the image checkpoint no longer matched.
- **Fix:** put `status`, `reason` and `failure_line` first and move bulky sections behind `detail`; ask the sync decision before building, or rebuild the checkpoint instead of failing.
- **Release lane:** broker (Python) + test.

## 7. Synchronize can never restore checkout drift below a live-file pattern

- **Status:** done (job `a447de4a`, broker install `9c1ba572`): adopt and reconcile copy every non-conflicting file to the checkout and return `unpromoted_paths` for a manual merge; both `synchronize` replies say it copies nothing and name the next step. Follow-up (task `sync-question-only-when-affected`): a release now pauses only when drift touches files it changes (`affected`); `synchronize` copies deployed files missing from the checkout back (`_synchronize_checkout`) and returns the rest as `left_for_merge`, then proceeds when no affected drift remains.
- **Category:** workflow friction
- **Symptom:** `docs/improvements/archive/README.md` existed only in the deployed release (jobs `140025c6`, `3b471c10` ended uncertain at `promoting_checkout`). Every later release paused for a sync decision; `synchronize` always returned `needs_synchronization`, and the file is not a live file (`live-files.json` covers `docs/*.md`, `docs/*/*.md`, not `docs/*/*/*.md`), so it could not be written in place. A footer edit to it ended with a promotion conflict because the checkout lacked the file. Fixed only by deleting the file (job `27a0da0d`). Reconciling also dropped unpromoted spec items (tool-friction 7-15, release-friction 7-8), which had to be restored by hand.
- **Code:** `build-service/host.py` ~L8621-8625 (`synchronize` returns `needs_synchronization` without copying); `rebuild_checkout` (~L6045-6145) releases the checkout over the deployed release and would delete the file instead.
- **Fix:** make `synchronize` copy deployed-only files into the checkout (or into the draft) before release; when a promotion is `conflicted`, list the files left unpromoted so they are not silently lost.
- **Release lane:** broker (Python) + `tests/test_*.py`.

## 8. file_read pages huge files to reach one function (report r21)

- **Status:** done, no build: `file_search` already returns each match's enclosing block with its line range, which `file_read` then reads exactly
- **Category:** token cost
- **Symptom:** reading the `synchronize` branch of `build-service/host.py` (over 8000 lines) took three or more `file_read` pages.
- **Fix:** let `file_read` take a symbol or `outline` entry and return that block, or point `file_search` matches at the enclosing block's line range.
- **Release lane:** Rust (worker files) + test.

## 9. python_test failure notice quotes an old failure, not the new one (report r25)

- **Status:** done (install 1811273d, job 2dadb2c4): `python_failure_report` in `build-service/host.py`
- **Category:** diagnosability, token cost
- **Symptom:** check jobs `9066f189` and `b9ca2aaf` (task `phases-show-job-outcome`) each had one new failure (`test_status_is_compact_and_detail_pages_long_lists`). The notice and the job `reason` quoted the first traceback in the log instead: an unrelated `release mount input unavailable` error, then `test_queue_preflight_authority_and_started_build_reasons`, both listed under `failing_on_published_too`. `detail: "tests"` returned 0 entries, and `test_filter` is refused for `python_test` ("Test filters apply only to test checks"). Finding the real error took a full `status` read (job log), and one wrong guessed fix was released into the draft and later reverted.
- **Fix:** build the `reason`/`failure_line` for `python_test` from the traceback blocks of `python_test_result.new_failures` only (match the `ERROR:`/`FAIL: <name>` header), and put pre-existing failures after them; optionally let `python_tests` take a `module.Class.test` id to run one test.
- **Code:** `build-service/host.py` python test result and reason assembly (search `failing_on_published_too`).
- **Release lane:** broker (Python) + test with one new and one pre-existing failure in the log.

## 10. python_test hides errors of tests that also fail on published source

- **Status:** done (job 2dadb2c4, with item 9)
- **Category:** diagnosability
- **Symptom:** task `admin-build-stale-tests`: three tests failing on published source were listed under `failing_on_published_too` with no traceback. Seeing their errors took temporary renames (`_probe`) and a wrapper test (checks 11d52ca0, a9f4122e, c4fe9af7), each removed before release.
- **Fix:** include a short traceback tail (exception type, message, last frames) for every failing test, pre-existing ones after new ones.
- **Release lane:** broker (Python) + test.

## 11. Binary assertion output fills the 3 KB job log

- **Status:** done (job 2dadb2c4): `readable_log` collapses binary runs
- **Category:** diagnosability
- **Symptom:** check 11d52ca0's log (3245 bytes) was almost all `\x00` bytes from one assertion printing a tar blob, so neither failure's error was visible.
- **Fix:** collapse runs of repeated or non-printable bytes in test output before the log cap (e.g. `\x00 x 4096`), and cap each test's block so one test cannot use the whole log.
- **Release lane:** broker (Python) + test.

## 12. Preflight reply buries tree_hash under a 58-file base_behind list (report r27)

- **Status:** done (job 2dadb2c4): base_behind lists at most 10 files and 5 releases with `releases_total`; replies dropped from about 67 KB to 4 KB
- **Category:** token cost
- **Symptom:** preflight for `rebuild-stale-image-checkpoint` returned 66 KB; `tree_hash` (needed for `host_admin broker_install`) was at the very end and had to be paged back. `_base_behind_report` (`build-service/host.py` ~L4968) flagged 58 files as `referenced_by_task_edit` because `host.py` names nearly every path in the app.
- **Fix:** put `tree_hash` and `release_plan` first; cap `base_behind.files`/`releases` to a few entries with totals and a `detail` page; skip the name-stem match for build-service source.
- **Release lane:** broker (Python) + test.

## 13. Draft file_search refuses regex without saying why (report r26)

- **Status:** done (job 65d3d4a6): null options count as absent and the refusal names the bad option (`search()` in `crates/modules/worker/src/files/mod.rs`); null options as the cause is unconfirmed
- **Category:** workflow friction
- **Symptom:** `file_search` with `broker_id` and `regex: true` returned only "invalid search options".
- **Fix:** name the cause (regex is not supported for broker draft search) and the working next call (a literal query, or the same regex without `broker_id` on published source), or support regex in draft search.
- **Release lane:** Rust (worker files) + test.

## 14. task_list_write refusal hides a missing section id (report r28)

- **Status:** done, no build: `crates/modules/chat/src/task_list.rs` already says "A new section needs a title; to change an existing section, give its id"
- **Category:** workflow friction
- **Symptom:** a `task_list_write` with `steps` and `docs` but no `section.id` was refused with only "A new section needs a title"; the real cause was the missing `section: {"id": "s5"}`.
- **Fix:** when steps carry ids or docs are given without `section.id`, say "steps and docs need section.id (for example s5), or a title for a new section".
- **Release lane:** Rust (task_progress module) + test.

## 15. file_edit result over the preview hides the new inputs digest (report r29)

- **Status:** done (install d8bcee94, job 7819eea6): `unified_files` cuts the echoed diff at 4000 characters
- **Category:** token cost, workflow friction
- **Symptom:** a five-pair `edits` call on `build-service/host.py` (task `sync-question-only-when-affected`) returned 8629 bytes; the preview cut it inside the echoed diff, so `workspace_inputs_sha256`, needed for the next write, had to be paged back with `recall_compacted`.
- **Fix:** put `status`, `workspace_inputs_sha256` and `paths` first in the file_edit/file_write result, and cap the echoed diff (hunk headers plus counts past the cap).
- **Release lane:** Rust (worker files / broker result shaping) + test.

## 16. "Reconcile uncertain publication first" names no publication or next call (report r24, session 5f244dd1)

- **Status:** done (install b6a5fc8b, job 7f7fac37): `_unresolved_release_error` names the job and the reconcile choices that can work
- **Category:** workflow friction, diagnosability
- **Symptom:** release job `43d9d0c1` (task `clearer-ui-test-and-task-refusals`, inputs `ed4c2c93…`) failed in phase `preparing_plugins` with only "Reconcile uncertain publication first". Neither the notice nor `build_work status` said which release is uncertain, who owns it, or which call reconciles it; the notice's generic next step (fix failing tests, rerun) did not apply.
- **Where:** `build-service/ui_publication.py` `_admit` (near lines 156 and 221) raises it when `Broker._has_unresolved_release(job_id)` (`host.py` near line 5211) is true; `_unresolved_releases` already returns the list.
- **Fix:** include each unresolved release (release/job id, task, owner session) and the working next step (`build_work reconcile` with `reconcile: adopt|mark_not_installed` for the owner, or ask the operator) in the refusal, and classify it in the notice as "blocked by another release", not a test failure.
- **Release lane:** Python broker + `tests/test_*.py` case asserting the message names the release.

## 17. "Write a plan" saved only as task-list steps, and saving one switched the mode

- **Status:** done (task `save-plan-without-mode`): the tool accepts a plan alone without changing the execution mode, and its skill says so. A base-skill rule was dropped: any growth in the always-loaded text or the tool description tipped three runtime tests over the context budget (`summary_reserve_unavailable`).
- **Category:** guidance gap
- **Symptom:** the user asked "write a plan for all these now for this session to complete in phases"; the agent wrote task-list section s7 only, so no session plan existed until the user asked. `mode` was required, so the only way to save a plan also changed the session's execution mode.
- **Fix:** the tool change: `mode` is optional, and a call with `plan` and no `mode` saves the plan artifact and seeds the task-list section while leaving the mode as it is.
- **Release lane:** Rust (native tool) + tool skill + docs.

## 18. `build_work note` demands an explicit broker_id it says is "yours" (report r30)

- **Status:** done (install b6d2399c, job 0c761530): `note`, `notes` and `note_remove` default to the current work in `broker_arguments` (`build-service/host.py`); the posted note already carries the sender's session
- **Category:** workflow friction
- **Symptom:** a `note` call with `target_task_id` and `reason` was refused with "Bounded task ID required. note takes broker_id (yours), target_task_id (the blocking task) and reason"; a retry that still omitted `broker_id` waited for approval and failed the same way, so two calls were spent on one note.
- **Fix:** default `broker_id` to the current work item for `note` (as `file_edit` and others do), or make the refusal say "send broker_id: <current task id>".
- **Release lane:** Rust (build_work broker) + test.

## 19. A refused `reopen` spends its request_id, then the retry fails as stale (report r31)

- **Status:** done (install b6d2399c, job 0c761530): `release_refused_request` in `build-service/host.py` gives back the request_id of any broker call refused without changing tasks or jobs; a call that took effect keeps it spent
- **Category:** workflow friction
- **Symptom:** `reopen` with an unexpected `reason` argument was refused ("unexpected: reason; current expected_revision 5, expected_epoch 1"); the corrected retry with the same `request_id` returned "Broker request ID reused with changed operation; a refused or stale request ID is spent, so send the corrected call with a new request_id". The first refusal did not say the id was spent.
- **Fix:** do not spend a `request_id` when the call is refused for an unsupported argument, or say so in that first refusal.
- **Release lane:** Rust (build_work broker) + test.

## 20. `task_list_write` step statuses differ from the plan checklist's `pending` (report r32)

- **Status:** done (job 7f1ffb64): `task_list_write` accepts `pending` as a step status meaning open (`Status` alias in `crates/modules/chat/src/task_list.rs` and the tool enum)
- **Category:** workflow friction, guidance gap
- **Symptom:** a `task_list_write` with `"status":"pending"` (the value `set_execution_mode`'s plan checklist accepts) was refused: argument `steps[1].status` must be one of "open", "in_progress", "blocked", "done", "cancelled".
- **Fix:** use one step-status enum for both, or name both in the refusal and in the `task_list_write` skill.
- **Release lane:** Rust (task list tool schema and refusal) + test.

---
Index: [docs/index.md](../../index.md)
