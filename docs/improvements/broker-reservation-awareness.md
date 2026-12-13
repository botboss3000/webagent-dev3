# Sessions see each other's file reservations while drafting

Found 2026-12-12 in session `3a2ceb73-43b7-4926-a07c-f7be97f48513` while releasing the
improvement specs (tasks `session-review-specs-redo`, `session-review-specs-current`,
`bridge-prompts-follow-through-spec`, `restore-missing-spec-sources`). The user asked for
item 1: "this is a gap that you and other working sessions are unaware that you guys are
each reserving the same document even during drafting. I think there should be a
reservation system to notify each other that that file is being used elsewhere".
Items 4-7 were added 2026-12-13 from session `19b28462-57b9-41d9-9b75-ee26f6fa2697`
(renamed from `reservation-awareness.md` at the user's request).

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
  `file_read` of `docs/improvements/reservation-awareness.md` (now this file) with `broker_id`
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
  and the spec was written to a new file instead. Superseded by item 4, which replaces the
  timeout with a release driven by whether the owner can be reached.
- Repeats already specced: refused calls held as duplicates (tool-friction 5b); a notice
  saying "task stays open" for a closed task (tool-friction 5a).
- **Acceptance:** broker tests for a, b and c.
- **Release lane:** broker (`build-service/host.py`) plus `tests/test_*.py`.

## 4. An orphaned task holds its files forever; release them when its owner cannot be reached

- **Status:** open
- **Category:** workflow friction, feature
- **Symptom:** 2026-12-13, task `spec-focus-session-follow-through`: `file_edit` of
  `docs/index.md` (request `spec-index-row-1`) was refused `ownership_conflict` behind
  `doc-chat-scrolling` (session "Chat scroll position", `state: orphaned`). The same hold
  blocked task `shared-session-avatar` earlier that day
  ([broker-queue-visibility](broker-queue-visibility.md) item 3). Every doc change updates its
  `docs/index.md` row, so one stale hold blocks all doc work.
- **Evidence (verified in code):**
  - `ownership.py` `orphan()` (~545) marks a task `orphaned` once its heartbeat is older than
    `orphan_after_seconds` (default 300). `keep_alive()` (~512) renews heartbeats only while
    the session's app lease is live *and* the task had an audit event recently, and "never
    revives an orphaned task". So a live but idle session's task goes orphaned in ~5 minutes:
    `orphaned` means "quiet", not "owner gone".
  - `scheduler.py` `settle()` (~140): "Any other orphan keeps its claims until its owner or an
    administrator takes it over or abandons it". `config.py` (~130): `orphan_release_seconds`
    is retired.
  - Board notes already reach the owner: `crates/modules/engine/src/runtime/board_delivery.rs`
    shows each undelivered note on an app-owned task in its owning chat as a background
    notice ("which wakes an idle agent"), at most `WAKES_PER_HOUR` = 5 per chat; "for a
    stopped, inactive or deleted chat the board answers the sender automatically"
    (`tests/test_scheduler_broker.py` `test_board_delivers_notes_into_app_chats_once`,
    outcomes `stopped` / `gone`). That reply changes nothing about the claims.
- **Unknowns:** whether the board's `tasks live` list includes orphaned tasks (if not, a note
  to an orphan is never delivered); whether `doc-chat-scrolling` got the automatic note and
  why it did not answer (its session said it closed after adopting release `cf439533`, so
  item 2 may be the real cause there).
- **Proposed fix:** drive claim release by the note's delivery outcome, never by quiet alone.
  The draft is always kept, so the owner can `recover` and rebase later.
  1. Note delivered and the agent woke: it has **5 minutes** to finish, release the paths
     (`abandon` or a narrower claim) or answer on the board. No answer in time: the contested
     claims are freed and the owner's chat gets a notice saying which paths went to whom.
  2. Delivery outcome `gone` (chat deleted or archived) or `stopped`/inactive: free the
     contested claims at once and record why. Archiving or deleting a chat also frees the
     claims of its open tasks directly.
  3. The woken run fails (no model, every backup down): free the claims after the same
     5-minute window. Model backups are the agent owner's responsibility.
  4. Never free claims while the task has a running check or release job; the window starts
     when that job ends.
  Alternative: free only the contested paths, never the whole task's claims.
- **Acceptance:** broker tests: a waiter's note to an owned-but-quiet task with no answer frees
  the contested claims after 5 minutes and keeps the draft; a `gone` outcome frees them at
  once; a running job defers release; the old owner's `recover` reports the lost paths.
- **Release lane:** broker (`build-service/`, `tests/test_*.py`) plus the engine's board
  delivery (Rust) for the outcome callback.
- **Pitfalls:** the 5-minute window must count from the delivered notice, not from the post,
  or rate-limited wakes (5 per hour) would release claims the owner never heard about.

## 5. `finish` silently drops a task's queued edit

- **Status:** open
- **Category:** data loss risk, workflow friction
- **Symptom:** 2026-12-13, task `spec-focus-session-follow-through`: the `docs/index.md` row
  edit `spec-index-row-1` was queued (`queued_patch`, `fits: true`). The agent then ran
  `finish`; release `09ed1f7a` completed and closed the task, and the queued edit vanished
  without a word (`settle()`: "Closed tasks never keep queued requests"). The user found it
  by asking.
- **Proposed fix:** `finish` on a task with a queued patch refuses (or warns in the result)
  and names the patch and its paths; the agent either waits, drops it explicitly, or moves
  it to a new task.
- **Acceptance:** broker test: queue a patch, `finish` names it; with an explicit drop it
  proceeds.
- **Release lane:** broker.
- **Pitfalls:** do not block `finish` forever behind an orphan; naming the patch is enough.

## 6. `reservations` ignores the path asked about

- **Status:** open
- **Category:** diagnosability, token cost
- **Symptom:** 2026-12-13: `build_work reservations` with `paths: ["docs/index.md"]` returned
  the first 20 of 41 open tasks (mostly October `waiting` tasks with no claims or session)
  and not `doc-chat-scrolling`, the task actually holding the file.
- **Proposed fix:** filter by `paths`; per holder show label, session title, state (active,
  draft only, orphaned), idle time and queued waiters. Hide claimless `waiting` tasks by
  default.
- **Acceptance:** broker test: two tasks, one holding the path; the filtered call returns
  only the holder.
- **Release lane:** broker.

## 7. `status` without a task returns every owned task (28 KB)

- **Status:** open
- **Category:** token cost
- **Symptom:** 2026-12-13: `build_work status` with no `task_id`, asked to find this session's
  claims, returned 28,419 bytes covering the whole account's tasks and was cut (report r9).
  Each task then had to be queried alone.
- **Proposed fix:** default to the calling session's open tasks and any task holding claims,
  compactly (label, state, claims, last job); the full list behind `limit`/`offset`.
- **Acceptance:** default result under 4 KB on this host.
- **Release lane:** broker.

## 8. A completed release's closed task keeps its claims with no way to free them

- **Status:** open
- **Category:** availability, workflow friction
- **Symptom:** 2026-12-13, task `remove-tier-model-lists` released successfully (job
  `6c749763`, `promoted: true`, `synchronization: synchronized`) and closed. All 28 of its
  claims still report `releasable: false`, including `module:general`, so every later write
  under `src/` in any session queues behind it forever. This session's
  `guest-upgrade-server` could not edit `src/api/accounts/acceptance_tests.rs`, and its own
  `module:general` request has no holder that will ever let go; `builds-hold-page` waits
  behind the same task.
- **Evidence:** `build_work status task_id=remove-tier-model-lists` (state `owned`, status
  `closed`, `promoted: true`, 28 claims, all `releasable: false`); `reservations` lists it in
  `blocked_by` with `clear_with: build_work take_over or abandon`; refusals: `abandon` "only
  an open task, a closed task whose release failed without effects, ... may be abandoned";
  `reopen` "Cannot reopen: task is closed, latest job 6c749763 is completed"; `take_over`
  "only an open isolated task may be taken over"; `reconcile` accepts only an uncertain
  release; `recover` revives ownership (`orphaned -> owned`) and frees nothing.
- **Root cause:** `build-service/scheduler.py` `settle()` frees a closed task's claims only
  when its closeout failed (`closeout_failed`), when it is abandoned, or when it has no work
  record. A task closed by a completed release with a complete closeout has no branch that
  retires its claims, and the `host.py` `abandon`/`take_over` guards both reject that state.
- **Code locations:** `build-service/scheduler.py` `settle()` (closed, failed and adopted
  branches); `build-service/host.py` `abandon` and `take_over` guards.
- **Proposed fix:** let `abandon` retire the claims of a closed task whose latest release
  completed and promoted (nothing to reconcile), recording who freed them; alternatively
  `settle()` retires the claims of any closed task with no queued or running job whose release
  promoted. Keep the existing fences: never free while a job is queued or running, and keep
  the claims when the release is uncertain or its closeout failed.
  Alternative: a dedicated `release_claims` action for the task's owner or an administrator.
- **Acceptance:** broker test: complete a release (promoted), close the task, then `abandon`
  succeeds and frees every claim; a queued job on that task still blocks it; an uncertain
  release is still refused.
- **Release lane:** broker (`build-service/`, `tests/test_*.py`).
- **Pitfalls:** do not free the claims of an uncertain release or of one whose closeout
  failed, those still need `reconcile`/`adopt`; and retire only the closed task's own claims,
  never another session's draft.

Back to the [improvement specs](README.md).
