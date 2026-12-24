---
status: living
covers: crates/modules/auto_plus/**, crates/modules/engine/src/runtime/auto_plus.rs, crates/modules/engine/src/auto_plus_stats.rs
summary: Auto-plus - Release A counts repeated failures per chat and measures when a chat would have moved up to a stronger model and back (nothing moves yet); moves, tools and Plus plan access are planned
---

# Auto-plus

Auto-plus is a planned execution mode with Auto's permissions and a stronger model. The app will
move a chat up to it after repeated failures and back to Auto when the step succeeds. Decisions:
`docs/roadmap/auto-plus.md`.

**Shipped: Release A.** It counts failures and records when a chat
*would* have moved up, stopped or come back. Nothing moves, no model changes and nothing new shows
in the chat. Moving for real, the move tools, the Model page field and the plan key on the Plus
plan are planned (below).

## Who counts

A step counts only when all of these hold (`counting` in `runtime/auto_plus.rs`, read again at
every model call):

- The chat is on Auto and follows its mode's model: no model picked for the chat itself.
- It is not an auditor chat (`audit_id`, `audit_builder_session_id`) and not a compaction-only run.
- The requester may use Auto-plus with this agent (`LiveAccess::auto_plus_eligible`). The agent's
  owner is an administrator, or the owner's plan has `owner_limits.auto_plus: true` (no shipped
  plan has it yet). The requester is the owner or a member added by the owner or by an assignment
  (membership origin `owner` or `explicit`). Guests, callers, app-login and visitor memberships
  never count.
- `config/chat/auto-plus.json` has `shadow` on and `moves_per_task` above 0.

## What counts as a failure

The rules are in the `webagent_auto_plus` crate (`classify.rs`, `keys.rs`):

- A result whose status is `failed`, `error`, `rejected` or `timeout`, a `denied` call with
  arguments that are not a JSON object (`error_kind: arguments_unparseable`), and an MCP result
  marked `isError`.
- Never counted: kinds no stronger model changes. These are user and approval decisions, plan and
  permission refusals, missing or invalid credentials, capacity and rate limits, an unknown outcome,
  browser startup, sign-in, blocked sites (`browser_site_not_allowed`) and pages that did not load
  (`browser_page_unreachable`), page previews that are not set up (`preview_unavailable`), and
  broker refusals. A no-effect refusal counts only when the
  model's own arguments were wrong.
- Never counted: the tools that move or report rather than work (`set_execution_mode`,
  `task_list_*`, `load_skill`, `build_work` calls, and others). A build counts when its **job ends**:
  a failed test or compile (`failure_kind` `test` or `compile`, now passed through to the app) is a
  failure, a completed job a success, and each job id counts once.
- A shell command with a pipe or `;` (`cargo test | tail`) counts only when its output shows a
  failure summary (`test result: FAILED`, a traceback, `error[E…`).
- A `file_edit` that only locates counts as the `file_read` it is.
- An identical repeat held as a possible duplicate counts as another failure of a step already
  counted.

Each failure has a **step key** (tool, action and the normalized command, path or URL) and, where
the output names one, an **error line**: the compiler diagnostic with its file, the failing test,
the exception line or the first error mark. Line numbers, durations, long numbers, ids, hashes and
temporary paths in the line are normalized, so the same error on another line of the same file has
the same key. Its exact line is also kept, to tell an exact repeat from a near one. One model turn counts a step and an
error at most once, so a parallel batch that repeats a call counts once.

## Triggers, tasks and windows

- **Step trigger**: the same step fails `step_failures` (3) times. **Error trigger**: the same
  error is seen `error_repeats` (2) times, the first included, within `repeat_calls` (20) model
  calls of its first failure; from a different step it counts only within `cross_step_calls` (1), so the same error
  on another target a few calls later starts the count again (in the replay of 12-23 those were
  never the right moment). The error trigger wins when both are reached at once.
- **Tasks.** A message the person typed in the chat starts a task (`run.auto_plus.typed_request`,
  set only by the chat's message endpoint and by the follow-up queue for a message typed during a
  run). A notice's wake, an automation, an extension, another agent or a direct message carries on
  the chat's current task, so a firing never starts a fresh budget; a chat's first such run starts
  its task. Counts are per chat, and they last `max_idle_minutes` (60) after their latest failure.
- **At the next model call** a trigger acts only for its own task and while it is younger than
  `max_idle_minutes`; otherwise it is dropped (`other_task`, `stale`), and the next failure of the
  same step triggers again. Within the task's `moves_per_task` (2) and the chat's
  `moves_per_hour` (4) the chat would move up. Release A opens a **shadow window** instead. Past
  those limits the agent would stop and report (`would_stop`), once per task until its next move
  up. A stop past the task's moves is measured apart for a step that already moved up
  (`task_budget`) and a new one (`task_budget_other_step`), the case the open product question
  below is about.
- **A window ends** when the step succeeds, or when a call of the same tool succeeds with more than
  half of the failing code lines or command words. It also ends after `max_calls` (10) model calls,
  recorded apart when the agent never tried the step again in the window (`call_limit_untried`:
  the calls went to other work). An end within one model call is an **early** end: a move that
  would not have helped.
- Calls that went on in the background (the user sent a message meanwhile) carry their step's
  counting and task (`auto_plus` on the background task), and their result counts once when it
  arrives. A build job followed in the background counts at its end. Neither counts after the
  person stopped the chat, moved it to another mode or picked a model for it meanwhile. Calls the
  agent itself sends to the background are not counted.

## Record and writes

One record per chat, `auto_plus:{session}` in the user's database (`Record` in `record.rs`). It
holds the counts (at most 16 steps and 16 errors), the waiting trigger, the shadow window, the task
moves (at most 20 tasks), the moves of the last hour and the counted job ids (at most 20). A step
stages its changes on the run (`_auto_plus_write`). The run's next save applies them in the same
transaction after its fences pass, so they commit with the run or not at all and never reach the
stored run. Background results update the record in a transaction of their own under the database
write lock. Deleting a chat, or undoing a message, removes the record.

## Measurement

Each would-move-up, would-stop, window end and dropped trigger is a row in `auto_plus_events` in
the shared `app.db` (`auto_plus_stats.rs`, kept 366 days). A row holds the kind, the trigger, the
outcome, the model calls, the tool name and the error class. It never holds text or ids, and an
exception name outside a short list of standard ones is stored as `exception:other`. The
administrator Performance page shows them under **Auto-plus**: moves, near repeats among error
triggers, early ends, ends by success and call limit, windows whose step was not tried again,
stops, and the tools and error classes that triggered most (`GET /admin/performance`,
`auto_plus`).

The rules exist twice: in the crate, and in a Python copy that replayed the development login's
past runs before release (control project `work/roadmap-build/auto-plus/replay/`).
`crates/modules/auto_plus/vectors.json` holds cases both must answer the same way, and the crate's
tests read it.

## Settings

`config/chat/auto-plus.json` (live, app layer; descriptors `chat.auto_plus.*`). An invalid file is
refused at release and on edit, and the app uses the defaults while one cannot be read.

| Setting | Default | Range | Meaning |
| --- | --- | --- | --- |
| `step_failures` | 3 | 2–10 | Failures of one step that make a trigger |
| `error_repeats` | 2 | 2–10 | Times one error is seen, the first included, that make a trigger |
| `repeat_calls` | 20 | 2–200 | Model calls after an error's first failure within which a repeat counts |
| `cross_step_calls` | 1 | 1–200 | The same, for a repeat that comes from a different step |
| `max_calls` | 10 | 1–50 | Model calls on Auto-plus before going back to Auto |
| `max_idle_minutes` | 60 | 5–1440 | Back to Auto after this long without a model call; how long counts and a trigger last |
| `moves_per_task` | 2 | 0–5 | Moves up per task; 0 turns Auto-plus off app-wide |
| `moves_per_hour` | 4 | 1–20 | Moves up per chat in any 60 minutes |
| `shadow` | true | | Count and measure without moving |

## Other changes in Release A

- A build check that failed on its dependencies now shows `failure_kind` in the result the agent
  receives, so its next step says that no test ran (rerun after the reason's step) instead of
  asking it to fix failing tests (`recovery.rs` `ended_output`).
- New error kinds with unchanged status and text: `browser_site_not_allowed`,
  `browser_page_unreachable`, `execution_disabled`, `workspace_missing` and
  `arguments_unparseable` (the friction tracker files the last under its own key).
- Cost: a step that counts reads and writes one small record; other chats pay nothing.

## Usage

Release A changes nothing here: a chat stays on Auto, so usage and billing are as before.
Planned for B1: each main model call booked under the model that served it (`main_usage`).

## Planned

- **B1**: chats of administrators' agents move for real. The app runs the move-up and move-down
  tools itself, as tool calls in the chat that pass the normal tool checks. Auto-plus never allows
  more than Auto. Each agent gets an Auto-plus model and effort on its Model page. B1 starts when
  the replay of past runs shows at most 10 % near repeats among error triggers and at most 30 %
  early triggers over at least 30 cases, and Release A then counts live for 2 days without
  contradicting it. With fewer than 30 replayed cases, it needs at least 7 days and 10 live
  would-move-ups, and after 14 days with fewer the event list decides. The numbers go to the user
  first.
- Open product question: after a task's moves, should a different failing step stop the agent
  (built this way) or go on in Auto? The rule is one branch in `webagent_auto_plus::at_step`.
- Then a switch that pauses catalog models for Auto-plus, then **B2**: Plus owners
  (`owner_limits.auto_plus` on the Plus plan, at most 20 moves up a day per owner; administrators
  have no cap).
