# Task progress

The Task Progress ability keeps one task list per chat session. It shows the user, in the
chat's Tasks panel, what the agent is working on. It also keeps the agent on its plan until
every main objective is done, or written down with why it could not be done. This document
is the feature's scope and requirements. Mechanics live where they are used:

| Topic | Where |
| --- | --- |
| Rules for the list (sections, steps, docs, friction, the closeout step, filing, settling, the turn-end check) | `crates/modules/chat/src/task_list.rs` |
| Storage, the gate's filing, friction writes and the turn-end settle | `crates/modules/chat/host/storage/task_list.rs` |
| The turn-end nudge, friction collection and the run status override | `crates/modules/engine/src/runtime/run.rs` (`task_turn_end`, `friction_observe`, `friction_flush`, `task_left_flag`) |
| Recording `docs/` files an agent opens or changes | `src/engine/tools/administrator.rs` (`record_doc`) |
| Admin-only settings (hidden and kept on save) | `src/api/ability_admin.rs` (`catalog`, `settings_set`) |
| What reaches the model, for API and bridge models | `docs/context-assembly.md`, **Session task list in context** |
| The task gate in a tool call's decision path | `docs/tool-policy.md`, section 4 |
| Run status flags | `config/engine/gates/closing_status.json` |
| Texts the agent sees | `config/configuration/prompts/task_list.json` (live, no compile) |
| Agent guidance | `abilities/Core/task_progress/skills/task_progress.skill.md` and the `task_list_write` tool skill |
| Per-agent settings | `abilities/Core/task_progress/task_progress.json` |

## Goals

1. **Every request is accounted for.** Each user message (`u1`, `u2`, ...) is cited by a
   section or step, or set aside with a reason.
2. **Every main objective is written down.** Work of more than a quick lookup has steps, each
   with a status and a one-line outcome. An approved plan's checklist becomes a section.
3. **Every objective is finished or explained.** A step ends `done`, or `blocked` or
   `cancelled` with an outcome saying why. A turn does not quietly end with work left.
4. **Work ends by settling what it touched.** Docs the agent may edit get a decision, and,
   for administrators, the friction the work ran into gets settled.
5. **Keeping the list never stops a session.** The list is bookkeeping: a failure in it is
   logged and skipped, never a failed or paused run. It costs no model call of its own,
   except the turn-end reminders below.

## Requirements

### Filing (the task gate)

- Before a tool call the gate covers, the app files unfiled requests itself: it cites them on
  the newest open section, or opens a section titled from the request. It never refuses the
  call (`docs/tool-policy.md` section 4).
- The agent's own `task_list_write` calls in the same model step that have not run yet count
  as made, whichever order the calls run in. When such a write opens a new section, a filing
  into that section waits until it exists: the next covered call files the request there,
  never on an older section. A filing that does not fit the stored list is judged again on
  the stored list alone. A filing the rules still refuse is skipped and logged; the call runs.
- Requests a turn answered without tool work are set aside when the reply publishes.

### Writing the list (agent writes)

- One write adds or updates one section and its steps. Ids are server-assigned (`s3`,
  `s3.2`); a guessed id with a title or label makes a new section or step.
- A wrong id is refused with a hint naming the current ones (the open sections, or the
  section's steps), so one retry gets it right.
- An agent marking a step `blocked` or `cancelled` must give an `outcome` saying why. The
  user's own panel edits are not checked.
- A refused write is an ordinary failed tool call: the agent reads the hint and carries on.

### The closeout step

One app-added last step, "Close out: …", settles what the work touched. Its label lists only
what is still outstanding (for example `Close out: docs docs/a.md; friction file_search:
invalid_arguments (2x)`); it finishes itself when nothing is left and reopens when something
new appears. It cannot be cancelled and is refused `done` while anything is outstanding, and a
section with anything outstanding cannot be cancelled.

- **Docs (setting `doc_closeout`, on by default).** Each section keeps its docs (scope `app`,
  `user`, `workspace` or `external`, and a path or URL). After a successful `file_read`,
  `file_edit` or `file_write` on a `docs/` path, the app records the file on the newest open
  section with a step in progress (else the newest open section), but only when Codebase Admin
  lets the agent edit the checkout. Agents add other docs they may edit with `docs` in
  `task_list_write`. Each doc needs a decision: `updated`, `archived`, `deleted`, or
  `unchanged` with a reason; a change after a decision needs a new one. A doc the agent can
  only read is never recorded.
- **Friction (setting `friction_review`, on by default, administrators only).** While an
  administrator is the user, the app notes the friction each tool result shows: refused,
  failed, not run or held calls and cut-short results; the same file range read again; empty
  searches in a row, one result paged many times, many calls since the last task list write,
  slow calls and oversized results, each at its threshold (`friction_empty_searches` 3,
  `friction_pages` 3, `friction_calls_per_step` 15, `friction_wait_seconds` 60,
  `friction_result_bytes` 8192); token waste: a cut result paged back with
  `recall_compacted`, and a `file_write` replacing a file of 40+ lines while changing under a
  quarter of it; and builds that end failed or stale, noted by their background notice
  (`task_friction_pending:<sid>`) and added at the next friction write. Before the next tool call and at
  the turn end it counts them, grouped as `tool: kind`, on the newest open section with a step
  in progress. Each kind is settled in `friction` with a note: `proposed` (where it was
  recorded, following `improvement_instructions`), `expected` (why) or `recorded` (where).
- The app records decisions, not their truth: it cannot verify that a doc changed or that a
  proposal was written.

### Turn end

When a final reply publishes, the app settles the list: unfiled requests are set aside, and
open sections whose steps are all `done` or `cancelled` (or that have none) close as done
with the reply as their summary. A `blocked` step keeps its section open: its work is not
done. Settling is skipped, never fatal, when it fails.

### The turn-end check (nudges)

Weaker models tend to stop before a plan is finished. Before a final reply ends the turn, the
app checks what it would leave undone:

- **Unfinished:** an open section has a step that is `open` (not started) or `in_progress`,
  including the closeout step.
- **Undocumented:** the run made at least `steps_after_calls` tool calls of work (core basics
  such as the task list, skills, time and mode do not count) and an open section has no steps.

If something is left, the reply names no blocker, and reminders remain, the reply stays
shown in the chat and the run continues with a reminder. The reminder names the work left
and the choices: keep working; mark a step `blocked` or `cancelled` with the reason; write
down the steps done; or ask the user. It joins the history as a `task_list_read` row
attributed to the turn-end check, last in the history of the one model call that answers
it, so it shows in the activity group (`docs/context-assembly.md`).

A reply **names a blocker**, and ends the turn without a reminder, when its run status flag
is `needs_input` (it asks the user for an answer or decision), `waiting` (it waits on
background work) or `failed`. A run that ends waiting on its own background work is never
reminded either. Models the app calls directly state the flag in the reply itself, at no
cost. A bridge model states none, so its status call (a fork of its harness session, or the
Message admission model) runs before the decision whenever a reminder is possible.

After the last reminder the turn ends. The run status request then names the work left, and
a `complete` or `unverified` flag becomes **`incomplete`**: stopped with task steps still
open and no reason given.

### Settings (Task Progress ability, per agent)

| Setting | Default | Who | Meaning |
| --- | --- | --- | --- |
| `task_gate` | `all_tools` | all | Which tool calls file requests first (`all_tools`, `changes`, `off`) |
| `turn_end_nudges` | `2` | all | Reminders per turn before it may end with work left; `0` turns the check off |
| `steps_after_calls` | `3` | all | Tool calls of work after which an open section with no steps counts as undocumented; `0` never |
| `doc_closeout` | on | all | Docs opened or changed join the closeout step |
| `friction_review` | on | admin | Friction joins the closeout step while an administrator is the user |
| `improvement_instructions` | record specs in `docs/improvements` | admin | What the agent does with friction it proposes to fix |
| `friction_empty_searches`, `friction_pages`, `friction_calls_per_step`, `friction_wait_seconds`, `friction_result_bytes` | 3, 3, 15, 60, 8192 | admin | Friction thresholds |
| `critical_guard` | `enforce` | all | The critical tool guard (`docs/tool-policy.md`) |

Settings marked `admin_only` in the manifest are left out of the Abilities page for anyone
without administrator access, and a save by anyone else keeps their stored values.

### Cost

A turn with nothing left, or one whose reply names a blocker, costs nothing extra (a bridge
pays one status call it would have made anyway, made earlier). Each reminder costs one model
call, at most `turn_end_nudges` per turn, and adds one history row.

## Out of scope

- Statuses are the agent's claims, not verified evidence: the check enforces that work is
  written down and finished or explained, not that a `done` is true.
- Nothing refuses a tool call for a missing step; steps are enforced at turn end only.
- Friction from sessions of non-administrators (`docs/improvements/friction-review-follow-ups.md`).

Back to the [documentation index](index.md).
