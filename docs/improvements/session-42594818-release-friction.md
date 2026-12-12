# Session 42594818: release recovery friction (r18-r20)

Follows items 1-15 in [session-42594818-tool-friction](session-42594818-tool-friction.md).
Kept in its own file because new drafts start from the source checkout, which
lacked that spec's items 12-15 (deployed by `140025c6`, checkout promotion
conflicted); editing it here would have overwritten the deployed items.

## 1. Reconcile refused while the queue is busy names no job (report r18)

- **Status:** open
- **Category:** workflow friction
- **Symptom:** `reconcile` `adopt` for `140025c6` refused "release queue must be idle" without naming the running job; `build_work status` (28 KB, cut by the preview) and `maintenance status` (`busy: true`, `task_id: null`) did not name it either. A later retry worked.
- **Fix:** name the running job in the refusal and offer a `wait` that wakes when the queue is idle.
- **Release lane:** broker (Python) + test.

## 2. Repeat guard holds finish after a reopen (report r19)

- **Status:** open
- **Category:** workflow friction
- **Symptom:** `finish` on closed task `search-fits-preview-budget` returned only the old failure; after `reopen`, the identical `finish` was held as `possible_duplicate` and needed `_repeat_of`.
- **Fix:** key the repeat guard for `build_work finish` on the task's revision/epoch, so a reopen makes the next finish a new call.
- **Release lane:** Rust (repeat guard) + test.

## 3. New draft starts from source that lags the running release (report r20)

- **Status:** open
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

- **Status:** partly done: detail pages lead with `status`, `reason`, `failure_line` (job 425d72ee). Open: the full `status` reply size and the image checkpoint lost while paused.
- **Category:** token cost, workflow friction
- **Symptom:** full `status` for `5497bd78` was 131 KB, cut by the preview before `status`/`reason`; only the task-level status showed the failure. The job built images, then waited for a decision while other releases changed source, so the image checkpoint no longer matched.
- **Fix:** put `status`, `reason` and `failure_line` first and move bulky sections behind `detail`; ask the sync decision before building, or rebuild the checkpoint instead of failing.
- **Release lane:** broker (Python) + test.

## 7. Synchronize can never restore checkout drift below a live-file pattern

- **Status:** done (job `a447de4a`, broker install `9c1ba572`): adopt and reconcile copy every non-conflicting file to the checkout and return `unpromoted_paths` for a manual merge; both `synchronize` replies say it copies nothing and name the next step. `synchronize` itself still copies nothing, by design.
- **Category:** workflow friction
- **Symptom:** `docs/improvements/archive/README.md` existed only in the deployed release (jobs `140025c6`, `3b471c10` ended uncertain at `promoting_checkout`). Every later release paused for a sync decision; `synchronize` always returned `needs_synchronization`, and the file is not a live file (`live-files.json` covers `docs/*.md`, `docs/*/*.md`, not `docs/*/*/*.md`), so it could not be written in place. A footer edit to it ended with a promotion conflict because the checkout lacked the file. Fixed only by deleting the file (job `27a0da0d`). Reconciling also dropped unpromoted spec items (tool-friction 7-15, release-friction 7-8), which had to be restored by hand.
- **Code:** `build-service/host.py` ~L8621-8625 (`synchronize` returns `needs_synchronization` without copying); `rebuild_checkout` (~L6045-6145) releases the checkout over the deployed release and would delete the file instead.
- **Fix:** make `synchronize` copy deployed-only files into the checkout (or into the draft) before release; when a promotion is `conflicted`, list the files left unpromoted so they are not silently lost.
- **Release lane:** broker (Python) + `tests/test_*.py`.

## 8. file_read pages huge files to reach one function (report r21)

- **Status:** open
- **Category:** token cost
- **Symptom:** reading the `synchronize` branch of `build-service/host.py` (over 8000 lines) took three or more `file_read` pages.
- **Fix:** let `file_read` take a symbol or `outline` entry and return that block, or point `file_search` matches at the enclosing block's line range.
- **Release lane:** Rust (worker files) + test.

## 9. python_test failure notice quotes an old failure, not the new one (report r25)

- **Status:** open
- **Category:** diagnosability, token cost
- **Symptom:** check jobs `9066f189` and `b9ca2aaf` (task `phases-show-job-outcome`) each had one new failure (`test_status_is_compact_and_detail_pages_long_lists`). The notice and the job `reason` quoted the first traceback in the log instead: an unrelated `release mount input unavailable` error, then `test_queue_preflight_authority_and_started_build_reasons`, both listed under `failing_on_published_too`. `detail: "tests"` returned 0 entries, and `test_filter` is refused for `python_test` ("Test filters apply only to test checks"). Finding the real error took a full `status` read (job log), and one wrong guessed fix was released into the draft and later reverted.
- **Fix:** build the `reason`/`failure_line` for `python_test` from the traceback blocks of `python_test_result.new_failures` only (match the `ERROR:`/`FAIL: <name>` header), and put pre-existing failures after them; optionally let `python_tests` take a `module.Class.test` id to run one test.
- **Code:** `build-service/host.py` python test result and reason assembly (search `failing_on_published_too`).
- **Release lane:** broker (Python) + test with one new and one pre-existing failure in the log.

---
Index: [docs/index.md](../index.md)
