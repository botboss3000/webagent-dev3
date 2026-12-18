---
status: done
summary: Archived, resolved. Checks blocked by shared build claim scopes.
---

# Broker claim contention: checks blocked by shared build scopes

Found 2026-12-07 in session "Adapt Chat Panel Width Config" (broker task
`chat-width-config-port`, id `e5f260c2…`). The task changed only
`web/shell/shell.js`, `web/shell/shell.browser.test.mjs`, three `config/` JSON files,
one doc and `crates/modules/webapp/src/configuration.rs`, yet no check could run for
the whole session. Code locations under `build-service/` are not yet read: verify them
before fixing. Suggested order: 1, 2, 3, 5, 4, 6.

## 1. A check takes exclusive claims on shared build scopes

- **Status:** resolved 2026-12-09 (broker task `check-claims`): a check claims only the task's own edited files; an unedited task still falls back to the shared build files
- **Category:** workflow friction (highest cost)
- **Symptom:** `build_work check` (`check=test`, and later `check=crate`) is refused with
  `error_kind: broker_rejected`, `kind: ownership_conflict`, although the task edits no
  file in `src/`, `Cargo.toml` or `Cargo.lock`.
- **Evidence:** the refused task's `requested` list adds `module:workspace`,
  `path:Cargo.lock`, `path:Cargo.toml`, `path:src` to its own `scopes`. Blockers were, in
  turn, `closeout-improvement-instructions` (session "Task nudges", task `18ccc7cc…`) and
  `test-login-test-agent` (session "Mobile Swipe Navigation and URLs", task `2d7b4691…`).
- **Root cause (assumed):** the scheduler grants a check the same exclusive claims a
  release needs on the shared workspace, so any open Rust task anywhere blocks every
  check.
- **Code locations:** broker claim acquisition for `check` in `build-service/` (unverified).
- **Proposed fix:** checks take shared (read) claims on `module:workspace`, `src`,
  `Cargo.*`; only tasks that edit those paths, and `finish`, take them exclusively.
  Alternative: run checks against the task's own isolated tree with no workspace claim.
- **Acceptance:** with another task owning `path:src`, a check on a task that does not
  edit `src` starts and runs.
- **Release lane:** broker (`host_admin broker_install`, then `finish`).
- **Pitfalls:** a check must still see a consistent `Cargo.lock`; a shared claim must
  block an exclusive writer while the check runs.

## 2. A refused check names no next step, and the task is then orphaned

- **Status:** resolved 2026-12-09 (`ed8be4c`, `7637028`): refusals name `wait`; skill covers refused checks and finishes
- **Category:** misleading result, workflow friction
- **Symptom:** the `ownership_conflict` refusal lists blockers but not `wait`. The skill
  describes `wait` only for refused file edits. The agent marked the step blocked and
  ended its turn; the heartbeat lapsed and the task became `state: orphaned`, costing
  three more calls (status, reservations, recover).
- **Evidence:** first refusal (heartbeat `1796662065`), later `status` shows
  `state: orphaned`, revision 16.
- **Proposed fix:** on a refused check or finish, queue the task automatically as for a
  refused edit and keep it alive while queued. Minimum: the refusal text says "call
  `wait` with your broker_id; otherwise your claims lapse". Skill: state that `wait`
  applies to refused checks and finishes too.
- **Acceptance:** after a refused check, the task stays `owned`/queued for 2 hours with
  no further calls, and a notice wakes the agent when claims are held.
- **Release lane:** broker; skill text is a live file.

## 3. Orphaned-task error points to data loss

- **Status:** resolved 2026-12-09 (`ed8be4c`): `error_kind: orphaned`, text names `take_over`
- **Category:** misleading result
- **Symptom:** `check` on the orphaned task returned `error_kind: missing_argument` with
  "task is orphaned, its heartbeat lapsed and the broker dropped its claims; begin a new
  task". Beginning a new task would drop the draft; `recover` kept it (digest
  `aa4ab93f…` unchanged).
- **Proposed fix:** `error_kind: orphaned`; text: "Your draft is kept: call
  `reservations`, then `recover` with `expected_revision` and `expected_epoch`."
- **Acceptance:** the refusal names `recover` and the error kind is not `missing_argument`.
- **Release lane:** broker.

## 4. `recover` refusal does not name its arguments

- **Status:** resolved 2026-12-09 (`ed8be4c`, `7637028`): `recover` refusal and skill row name its arguments
- **Category:** guidance gap
- **Symptom:** `recover` with `expected_inputs_sha256` returned "Unsupported scheduler
  arguments" with no argument list; the skill says every refusal explains its action's
  arguments. `recover` is missing from the skill's Arguments table (mentioned once
  under "Checks before finish").
- **Proposed fix:** add `recover | expected_revision, expected_epoch (from reservations)`
  to the table; give `recover` the standard argument refusal.
- **Acceptance:** a bad `recover` call names `expected_revision` and `expected_epoch`.
- **Release lane:** broker for the refusal; live file for the skill.

## 5. Blocker board is unused

- **Status:** resolved 2026-12-09 (broker task `wait-notes`): one automatic note per waiting task on each blocker, `note_with` in refusals, `waiting_behind` in `reservations`
- **Category:** workflow friction
- **Symptom:** no note was posted during the session; neither refusal mentions `note`,
  and the skill presents the board as optional. The holders of `module:workspace` had
  no signal that other tasks waited.
- **Proposed fix:** when a task queues behind another, post a board note on the blocker
  automatically (waiting task, scopes, since when). Refusals include the `note` call
  with `target_task_id` filled in. `status` shows a "waiting behind you" count.
- **Acceptance:** a queued check produces a note on the blocking task readable by
  `notes`, and the blocker's `status` shows the waiting count.
- **Release lane:** broker.

## 6. Smaller items

- **Status:** resolved 2026-12-09 (`7637028`)
- **Category:** misleading result, agent error
- The "Milestone: build_work check failed" prompt fires for a refusal that started no
  job. It should read "check not started: claims held".
- Agent errors seen: `background_calls_read` with an invented `call_id` ("pending");
  `_repeat_of` used on a refused check that needed `recover` first. Item 3's hint would
  have prevented the second.
- **Release lane:** host prompt text (milestone); no change for agent errors.

## 7. Claim wait notifies late, with advice for a refused edit

- **Status:** resolved 2026-12-09 (`7637028`, wording part) (wake-up part tracked in
  [broker-and-ui-test-friction](broker-and-ui-test-friction.md), "`wait` never woke
  queued tasks"; this item adds the wrong advice)
- **Category:** misleading result, workflow friction
- **Symptom:** `wait` (background call `bg_3272c3ae…`) stayed `running` after the
  blocking task released its claims. A manual `check=crate` then started at once (job
  `b46f4a5b…`); only after that did the wait end with `claims_granted`, saying "Reread
  the files, then apply your edits again." No edit had been refused (only a check), and
  the input digest `aa4ab93f…` was unchanged, so following that advice would redo
  edits already in the draft.
- **Proposed fix:** wake the waiter as soon as claims are free; word the notice by what
  was queued: for a check or finish, "claims held: run the check again"; only for a
  refused edit, say whether it was applied.
- **Acceptance:** a task queued after a refused check is woken within a minute of the
  blocker releasing, and the notice does not mention edits.
- **Release lane:** broker.

## 8. Waiting task cannot see queued claim/blocker relation in reservations

- **Status:** done 2026-12-10 (`a84740a`, broker task `claim-wait-view`, job `e45c742f`; skill
  text in broker task `claim-wait-wake`). Cause confirmed: `reservations` computed
  `blocked_by`/`waiting_behind` only for tasks in state `waiting`, but a task that already
  holds claims stays `owned` while it queues for more. Now any open request counts, and the
  caller's own row shows `queued_patch` (request, paths, fits). The board archives notes whose
  author task ended (`removal: author-ended`, no notice to the ended author); `notes` with
  `archived` already showed who removed a note and why. The skill says `blocked_by` is the
  broker's state, board notes are free text, and no user action is needed while `wait` runs.
- **Category:** misleading result, workflow friction, guidance gap
- **Symptom:** after a `file_edit` was refused with `ownership_conflict` and queued
  (`wait` started), the agent could not confirm from broker state who still blocked the
  queued edit. The refusal named the blocker, but later inspection did not expose the
  queued-claim relation. Separately, coordination notes about the same block can go
  stale: a "waiting on user decision" or "releasing now" note may remain after the
  decision or release completes, with no prompt telling the author to update it.
- **Evidence:** 2026-12-10, session "Rename Detail-Stats To Config-Text" (task
  `rename-detail-stats-to-config-text`, id `bdfa801a…`). `file_edit` on
  `web/components/components.js` (expected digest `23627ae6…`) was refused
  (`ownership_conflict`) and queued (`queued_patch.request_id` `broker-9467ed9e…`,
  `fit.fits: true`) behind `shelf-swipe-actions-components` (task `15162fef9…`,
  session "New: Look at the chat panels session shelf and I want to add a fe",
  state reported as orphaned) holding `web/components/components.js` and
  `web/admin/gallery/gallery.js`. `build_work wait` was called (correct) and the agent
  received background reports `still_queued` after 2 hours and later `claims_granted`.
  During the wait, `reservations` scoped to `rename-detail-stats-to-config-text`
  showed the task as `owned` with only its `config-text` scopes and no
  `blocked_by`/queued-patch/waiting-behind info; a global `reservations` page also did
  not surface the blocking relation. A board note on the task said the blocker was
  "waiting on the user's release decision", which misled the agent into telling the
  user action was needed even though `wait` would wake it.
  2026-12-09, session `0498b013…` (task `shelf-swipe-actions-components`, release job
  `4f81eccf`): the agent posted note `bdaf55390dba` to
  `rename-detail-stats-to-config-text` ("waiting on the user's release decision") and
  note `01d386b14663` to `live-ring-session-avatars` ("releasing now"). After the user
  chose Release and the release completed, the agent never updated or removed either
  note. Later `build_work notes` returned no notes for either target task; it is
  unknown whether the notes were auto-cleared or only not shown, so "cleared" could
  not be distinguished from "never posted". The blocker board notice said "Answer with
  `build_work note` ... or clear it with `build_work note_remove` ...", which implies
  explicit handling, but no prompt reminded the agent to resolve/replace notes when
  the decision was made, release started, or release completed.
- **Root cause (assumed):** queued ownership conflicts are represented by the queued
  patch/wait state, but `reservations`/status do not render that waiting relation for
  the queued task (or the skill's `blocked_by`/`waiting_behind` fields are not present
  in this case). Coordination notes are free text with no lifecycle tied to the state
  they describe, and the author is not prompted on decision/release transitions.
- **Code locations:** broker reservation/wait/status rendering and the queued-patch
  state in `build-service/` (unverified); conflict/wait guidance in
  `abilities/codebase_admin/skills/build_work/SKILL.md`; board note delivery text;
  note storage/rendering for `build_work note`/`notes`/`note_remove`.
- **Proposed fix:** when a task has a queued patch/wait, `reservations` and `status`
  show `blocked_by` (task id/label, session, held scopes, state, idle/heartbeat) and
  the queued request/path/fit; show `waiting_behind` on the blocker. The wait/conflict
  result and wake notice should say explicitly that no user action is required while
  waiting (only end the turn / wait). Board notes that report "waiting on user
  decision" should be distinguished from broker claim state, or the notice should
  point to `reservations` for the authoritative blocker. On decision, release start,
  release completion, or task close, prompt the author to resolve or replace notes it
  authored that describe waiting/starting state (or post an automatic status note).
  `notes`/`note_remove` should expose note state (active/resolved), author, timestamp,
  and resolution reason so "cleared" is distinguishable from "never posted".
- **Acceptance:** for a task queued behind another, `build_work reservations` (scoped
  to the waiting task) shows the blocker and queued patch; after `claims_granted` the
  relation is gone. The agent can answer "who blocks me?" from tool output without
  relying on the original refusal. After a release/decision changes the state described
  by a coordination note, the author is prompted to resolve or replace it, and
  `notes` shows resolved notes with author/timestamp/reason instead of making them
  silently disappear.
- **Release lane:** broker for status/reservations fields and note lifecycle; live-file
  guidance if skill text changes.
- **Pitfalls:** do not expose other sessions' private data beyond existing
  reservation/note visibility; keep the queued-patch fit/reapply semantics unchanged.
  Do not auto-delete human coordination notes without an audit trail.

## 9. Queued edit superseded by later task writes; wait ends at 2-hour timeout, not on grant

- **Status:** done 2026-12-10 (broker task `claim-wait-wake`). Cause found: the claim wait
  (`claim_result` in `crates/modules/engine/src/runtime/recovery.rs`) retried only when the
  task's heartbeat was a minute old. A task busy with other writes keeps its heartbeat fresh,
  so the wait never retried and fell through to the 2-hour `still_queued` notice. It now
  retries at once when `reservations` lists an empty `blocked_by` (item 8), else once a
  minute. An edit refused at the grant for `stale source inputs` now says the task's later
  edits superseded it. The broker's stored-patch rules are unchanged.
- **Category:** missing/late wake, workflow friction, misleading coordination
- **Symptom:** a task queued behind a claim conflict kept its `wait` running to the
  2-hour `still_queued` notice even though the blocking claim was later free. The
  queued edit was not applied by the broker. A board note on the task said the blocker
  was "releasing now" while the wait still ran to timeout.
- **Evidence:** 2026-12-10, this session (task `live-ring-session-avatars`,
  `4bd52655…`). Queue 1: `file_edit` for `web/chat/session/shelf.js` refused
  (`ownership_conflict`) behind `shelf-swipe-actions-components`; `wait`
  (`bg_b8bb2aea…`) returned. Wake received: board note "releasing now" and later a
  2-hour `still_queued` notice; no `claims_granted`. After the block cleared the edit
  was re-sent and applied. Queue 2: `file_edit` for
  `web/pages/sessions/js/sessions-page.js` refused behind orphaned
  `agent-avatar-colour`; waits (`bg_4561bb…`, `bg_599da8…`, `bg_c3fbca…`) ended with
  2-hour `still_queued`. Later, after reserve succeeded (`acquired: true`, rev 27),
  a `claims_granted` notice reported the broker applied the queued edit (digest became
  `13e509b8…`). During both waits the task made other writes (docs/CSS/test/retries),
  so `workspace_inputs_sha256` advanced and earlier stale edit attempts were refused.
- **Root cause (unverified):** the held queued patch is tied to the refused request's
  digest/context; later task writes can supersede it, leaving the wait with nothing to
  apply. The `claims_granted` wake may be suppressed or missed when the queued patch is
  no longer the active one, so only the 2-hour timeout fires. Board-note "releasing
  now" is not tied to actual claim release.
- **Code locations:** queued patch storage/application and wait wake logic in
  `build-service/` (unverified); wait/conflict result text in
  `abilities/codebase_admin/skills/build_work/SKILL.md`.
- **Proposed fix:** when a claim becomes grantable, wake the waiter immediately with
  one of: `claims_granted` + patch applied, `claims_granted` + patch superseded (name
  the file and current digest), or `claims_granted` + patch no longer fits (name
  conflicting lines). Never let a superseded queued edit fall through to only the
  2-hour timeout. When task writes supersede the held patch, emit a notice at write
  time. Distinguish board-note state from broker claim state in notices.
- **Acceptance:** a queued edit whose blocker releases wakes within a minute; if the
  queued patch was superseded by later task writes, the notice says "superseded, resend
  with digest X" rather than timing out after 2 hours. A "releasing now" note does not
  substitute for a claims-granted notice.
- **Release lane:** broker (`host_admin broker_install`, then `finish`); skill text if
  guidance changes.
- **Pitfalls:** do not auto-apply a superseded patch against a newer digest; preserve
  the rule that only the newest refused edit is kept.

## Completion

All nine items done. Items 1–7 on 2026-12-09 (broker tasks `check-claims`, `wait-notes`;
commits `ed8be4c`, `7637028`). Items 8–9 on 2026-12-10: broker task `claim-wait-view`
(job `e45c742f`, commit `a84740a`) and app task `claim-wait-wake`. Checks: broker Python
suites on the local mirror against the unchanged base, no new failures (12 tests that need
the server's release mounts fail on both); the engine crate's tests for the wait.

Back to [improvements](../README.md) · [documentation index](../../index.md).
