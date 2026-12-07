# Task progress

The Task Progress ability keeps one task list per chat session. It shows the user, in the
chat's Tasks panel, what the agent is working on. It also keeps the agent on its plan until
every main objective is done, or written down with why it could not be done. This document
is the feature's scope and requirements. Mechanics live where they are used:

| Topic | Where |
| --- | --- |
| Rules for the list (sections, steps, filing, settling, the turn-end check) | `crates/modules/chat/src/task_list.rs` |
| Storage, the gate's filing and the turn-end settle | `crates/modules/chat/host/storage/task_list.rs` |
| The turn-end nudge and the run status override | `crates/modules/engine/src/runtime/run.rs` (`task_turn_end`, `task_left_flag`) |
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
4. **Keeping the list never stops a session.** The list is bookkeeping: a failure in it is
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

### Doc closeout

Work that opens or changes a doc the agent may edit ends by settling that doc.

- **Recorded docs.** Each section keeps its docs (scope `app`, `user`, `workspace` or
  `external`, and a path or URL). After a successful `file_read`, `file_edit` or
  `file_write` on a `docs/` path, the app records the file on the open section with a step
  in progress (else the newest open section), but only when Codebase Admin lets the agent
  edit the checkout (`record_doc` in `src/engine/tools/administrator.rs`). Agents add other
  docs they may edit with `docs` in `task_list_write`. A doc the agent can only read is never
  recorded, so read-only agents work as before.
- **The closeout step.** While a section has docs, the app keeps one last step, "Close out
  docs: …". It cannot be cancelled and is refused `done` until every doc has a decision:
  `updated`, `archived`, `deleted`, or `unchanged` with a reason. It finishes itself when
  the last doc is decided and reopens when a decided doc changes again. A section with an
  undecided doc cannot be cancelled.
- **No new gate.** The step is an ordinary open step: the turn-end settle keeps its section
  open and the turn-end check below names it, so the existing reminders enforce it.
- The app records decisions, not their truth: it cannot verify that a doc changed.

### Turn end

When a final reply publishes, the app settles the list: unfiled requests are set aside, and
open sections whose steps are all `done` or `cancelled` (or that have none) close as done
with the reply as their summary. A `blocked` step keeps its section open: its work is not
done. Settling is skipped, never fatal, when it fails.

### The turn-end check (nudges)

Weaker models tend to stop before a plan is finished. Before a final reply ends the turn, the
app checks what it would leave undone:

- **Unfinished:** an open section has a step that is `open` (not started) or `in_progress`.
- **Undocumented:** the run made at least `steps_after_calls` tool calls of work (core basics
  such as the task list, skills, time and mode do not count) and an open section has no steps.

If something is left, the reply names no blocker, and reminders remain, the reply stays
shown in the chat and the run continues with a reminder. The reminder names the work left
and the choices: keep working; mark a step `blocked` or `cancelled` with the reason; write
down the steps done; or ask the user. It travels as one extra line after the step line in
that call's per-step guidance message, so it is never saved and never breaks the cache
(`docs/context-assembly.md`).

A reply **names a blocker**, and ends the turn without a reminder, when its run status flag
is `needs_input` (it asks the user for an answer or decision), `waiting` (it waits on
background work) or `failed`. A run that ends waiting on its own background work is never
reminded either. Models the app calls directly state the flag in the reply itself, at no
cost. A bridge model states none, so its status call (a fork of its harness session, or the
System model) runs before the decision whenever a reminder is possible.

After the last reminder the turn ends. The run status request then names the work left, and
a `complete` or `unverified` flag becomes **`incomplete`**: stopped with task steps still
open and no reason given.

### Settings (Task Progress ability, per agent)

| Setting | Default | Meaning |
| --- | --- | --- |
| `task_gate` | `all_tools` | Which tool calls file requests first (`all_tools`, `changes`, `off`) |
| `turn_end_nudges` | `2` | Reminders per turn before it may end with work left; `0` turns the check off |
| `steps_after_calls` | `3` | Tool calls of work after which an open section with no steps counts as undocumented; `0` never |
| `critical_guard` | `enforce` | The critical tool guard (`docs/tool-policy.md`) |

### Cost

A turn with nothing left, or one whose reply names a blocker, costs nothing extra (a bridge
pays one status call it would have made anyway, made earlier). Each reminder costs one model
call, at most `turn_end_nudges` per turn.

## Out of scope

- Statuses are the agent's claims, not verified evidence: the check enforces that work is
  written down and finished or explained, not that a `done` is true.
- Nothing refuses a tool call for a missing step; steps are enforced at turn end only.
