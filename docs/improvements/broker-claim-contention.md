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

Back to the [improvements README](README.md).
