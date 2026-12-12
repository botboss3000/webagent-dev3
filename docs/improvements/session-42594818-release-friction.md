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

- **Status:** open
- **Category:** workflow friction
- **Symptom:** `finish` for `5497bd78` paused (`needs_decision`) and its background call ended; `decide` returned `queued` with no background call, so the job's later failure sent no notice. The user saw it failed on the Builds page first.
- **Fix:** `decide` returns a background call (or re-arms the job's notice) like `finish`.
- **Release lane:** Rust (build_work tool) or broker + test.

## 5. Stage list hides the failed step

- **Status:** open
- **Category:** diagnosability
- **Symptom:** `status` `detail: "phases"` for `5497bd78` listed 17 `completed` stages; the job had failed at `building_api` ("Image checkpoint source changed"), which never appears there.
- **Fix:** add the terminal phase with its outcome and reason as the last entry, and lead every `detail` page with the job's `status` and `reason`.
- **Release lane:** broker (Python) + test.

## 6. Job status too large to show its result; checkpoint lost while paused

- **Status:** open
- **Category:** token cost, workflow friction
- **Symptom:** full `status` for `5497bd78` was 131 KB, cut by the preview before `status`/`reason`; only the task-level status showed the failure. The job built images, then waited for a decision while other releases changed source, so the image checkpoint no longer matched.
- **Fix:** put `status`, `reason` and `failure_line` first and move bulky sections behind `detail`; ask the sync decision before building, or rebuild the checkpoint instead of failing.
- **Release lane:** broker (Python) + test.

---
Index: [docs/index.md](../index.md)
