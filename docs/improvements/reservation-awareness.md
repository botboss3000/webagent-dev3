# Sessions see each other's file reservations while drafting

Found 2026-12-12 in session `3a2ceb73-43b7-4926-a07c-f7be97f48513` while releasing the
improvement specs (tasks `session-review-specs-redo`, `session-review-specs-current`,
`bridge-prompts-follow-through-spec`, `restore-missing-spec-sources`). The user asked for
item 1: "this is a gap that you and other working sessions are unaware that you guys are
each reserving the same document even during drafting. I think there should be a
reservation system to notify each other that that file is being used elsewhere".

## 1. A session learns another holds its file only when its write is refused

- **Status:** open
- **Category:** feature, workflow friction
- **Symptom:** sessions `3a2ceb73` and "Improvements doc pick" (tasks `guidance-specs-close`,
  `guidance-specs-close2`) both drafted `docs/improvements/README.md` and
  `draft-is-not-completion.md` for hours. Each found out only when a `file_edit` was refused
  `ownership_conflict`; then each queued, posted board notes and waited. Reads
  (`file_read`, `file_search` with `broker_id`) and `begin` say nothing about other holders,
  so an agent plans a whole edit before learning the file is taken.
- **Evidence:** refusals of `srsc-dinc-1` (blocker `guidance-specs-close`) and `rmss-dinc-1`
  (blocker `session-review-specs-current`, this session's own closed task); board notes
  `bada3ecbdd64`, `9c4b99b55a24`, `c4b1d6106f82`, `0ebe6b487d31`, `804af042fed2`.
- **Root cause:** claims exist only in the broker and surface only on a refused write or an
  explicit `reservations` call, which agents rarely make before editing.
- **Code locations:** `build-service/host.py` (claim grant and `ownership_conflict` refusal,
  `reservations`); the `file_read`/`file_edit` result builders that add `broker_context`.
- **Proposed fix:**
  1. `file_read` and `file_search` results for a path add `held_by` (task label, session
     title, state, idle time) and `queued` (tasks waiting) when another task holds or waits
     for it, so the agent sees it before drafting.
  2. `begin` accepts optional intended `paths` and answers with the current holders.
  3. When a task first claims a path another open task holds in its draft, both tasks'
     boards get one note naming the other (the existing automatic note, sent at first
     contact rather than only on a queued write).
  Alternative: a soft "intent" reservation taken on read with `broker_id`, shown to others
  but never blocking.
- **Acceptance:** broker test: task A holds a path; task B's `file_read` of it with B's
  `broker_id` lists A in `held_by`; B's `begin` with that path names A.
- **Release lane:** broker (`build-service/`) plus `tests/test_*.py` (python_test, then
  `broker_install`); file tool result fields in the engine if they build `broker_context`.
- **Pitfalls:** never reveal another user's private task content, only label, session title
  and state to callers allowed to see that task; reads must stay non-blocking.

## 2. Closed and adopted tasks keep their claims

- **Status:** partly done: release `4a933ec5` lets `abandon` free the claims of a closed task
  whose adopted release kept a checkout conflict; a completed release whose closeout failed
  can be freed by an administrator `abandon` with a reason (operator broker `9b72489`, see
  [session-4eb24b9d-tool-friction](session-4eb24b9d-tool-friction.md) item 9). Open: the
  adopt reply naming `abandon`, and the refusal saying the blocker is the caller's own task.
- **Category:** workflow friction
- **Symptom:** after `reconcile adopt` of releases `b85fda06` and `f688d14d`, tasks
  `session-review-specs-current` and `bridge-prompts-follow-through-spec` stayed `owned`
  with claims on the files whose checkout promotion conflicted. The next task of the same
  session (`restore-missing-spec-sources`) was queued behind them until both were
  abandoned by hand.
- **Proposed fix:** an adopted release with `checkout_promotion: "conflicted"` releases the
  task's claims (its content is live) or the adopt reply names `abandon` as the next call;
  the refusal says when the blocker is the caller's own closed task.
- **Acceptance:** broker test: adopt a conflicted release; a new task can claim its paths.
- **Release lane:** broker.

## 3. Release friction seen in the same round

- **Status:** open
- **Category:** workflow friction, build reliability
- **a. A `proceed` release lost its lease in minutes.** Job `1e8306f9` was cancelled at
  `preparing_ui` with "host job authorization expired or revoked". The `proceed` path in
  `build-service/host.py` (~8616) sets `lease_until` from `_incoming_lease` (~5883-5892),
  which caps app callers at 200 s, while a normal finish gets `max(lease_until, now+4h)`
  (~8972). Fix: give the `proceed` path the same lease as a normal finish.
- **b. Fresh sync confirmation for an unchanged task.** `finish` with `proceed` and the
  digest from the previous reply was refused "Fresh synchronization decision required" with
  a new digest although the task had not changed (another release had moved the checkout).
  Fix: key the digest on the task's own conflicting paths only.
- **c. Uncertain releases block every other session's release** ("Reconcile uncertain
  publication first", ui_deploy `18225fb7` of task `recent-label`) without naming the owner
  to ask. Fix: the refusal names the uncertain job, its task and session.
- **d. `reconcile adopt` refused while another release was active** (`_session_reconcile`,
  host.py ~6332-6373, checks `self.active`/`self.active_ui`), so the adopt had to be
  repeated. Seen again 2026-12-12: the adopt of uncertain release `522fadff` (task
  `restore-missing-spec-sources`) was refused "release queue must be idle" four times while
  other sessions' releases kept the queue busy; it was finally adopted by another session
  running `buildctl adopt` on the host. An adopt can be starved indefinitely, and while
  it waits the uncertain release blocks everyone. Fix: queue the adopt so it runs next,
  rechecking state when it runs, with a lease that outlasts the wait; or say when to retry.
- **e. A queued patch reported "no longer fits" falsely again** (release `c6fc6dab`,
  `draft-is-not-completion.md`), then the claim grant refreshed the task base to the live
  file and refused the patch as stale; see
  [session-4eb24b9d-tool-friction](session-4eb24b9d-tool-friction.md) item 7c.
- **f. A task-draft read reported a claim wait that did not exist.** On 2026-12-12 a
  `file_read` of `docs/improvements/reservation-awareness.md` with `broker_id`
  `docs-improvements-checkout-sync` returned the file plus `next`: "Your task is now queued
  for these files behind the blockers named here. Call build_work wait…", naming no
  blockers. `build_work reservations` then showed no task holding the file and nothing
  requested by that task. Fix: a read never queues a claim; a queued hint appears only with
  the blockers it names.
- **g. A freed blocker cannot tell its waiter.** When `docs-improvements-checkout-sync`
  finally released its 16 claims (2026-12-12), the note promised to `widget-roadmap` was
  refused: "Task widget-roadmap has finished …; its board takes no new notes". That task
  had already ended, so its session never learned the files were free. Fix: a note to a
  finished task goes to its session as a notice (or the refusal names the session to
  message); the claim release itself notifies every task or session that queued on it.
- **h. Every release re-asks about the same unrelated drift.** On 2026-12-12 (session
  `5f244dd1`), each `finish` of task `animated-send-landing` stopped with `needs_decision`
  for one file, `docs/improvements/archive/README.md` (`kind: missing`,
  `affected_by_build: false`, `promotion_conflict: false`). After `proceed`, the release job
  `4d32fe7d` stopped again with a fresh digest, so the same `proceed` was sent twice
  (`789aadc6…`, then `fb384778…`). Fix: when every drifted file is unaffected by the build
  and has no promotion conflict, proceed without asking (report the drift in the result),
  and keep a `proceed` valid until the drift set changes.
- **i. An orphaned task's claims block docs edits.** The same session's edit `send-anim-imp-1`
  to `docs/improvements/archive/session-42594818-tool-friction.md` was queued behind task
  `friction-docs-redo`, an orphaned task (no live owner session), so it could not be applied
  and the spec was written to a new file instead. Fix: release an orphaned task's claims
  (or let a waiter take over) after a timeout, and name the orphan state in the refusal.
- Repeats already specced: refused calls held as duplicates (tool-friction 5b); a notice
  saying "task stays open" for a closed task (tool-friction 5a).
- **Acceptance:** broker tests for a, b and c.
- **Release lane:** broker (`build-service/host.py`) plus `tests/test_*.py`.

Back to the [improvement specs](README.md).
