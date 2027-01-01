---
status: living
covers: crates/modules/chat/src/task_list.rs
summary: Session task list: filing, steps, the Plan line of a code change, the closeout step (docs), turn-end nudges (including unreleased broker work the run edited, the tool-error issue reminder and the ask_user_form hints), on and off (the Abilities page toggle), settings
---

# Task progress

The Task Progress ability keeps one task list per chat session. It shows the user, in the
chat's Tasks panel, what the agent is working on. It also keeps the agent on its plan until
every main objective is done, or written down with why it could not be done. This document
is the feature's scope and requirements. Mechanics live where they are used:

| Topic | Where |
| --- | --- |
| Rules for the list (sections, steps, docs, the closeout step, filing, settling, the turn-end check) | `crates/modules/chat/src/task_list.rs` |
| Storage, the gate's filing and the turn-end settle | `crates/modules/chat/host-storage/src/task_list.rs` |
| The turn-end nudge and the run status override | `crates/modules/engine/src/runtime/run.rs` (`task_turn_end`, `task_turn_end_tasks`, `task_left_flag`) |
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
4. **Work ends by settling what it touched.** Docs the agent may edit get a decision.
   Friction the work ran into is filed in the issue tracker (`docs/issue-reporting.md`).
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
  the stored list alone. A filing the rules still refuse, or that cannot be saved, is skipped
  and logged; the call runs. When there is nothing to file, only an ordinary read is made.
- Requests a turn answered without tool work are set aside when the reply publishes.

### Writing the list (agent writes)

- One write adds or updates one section and its steps. Ids are server-assigned (`s3`,
  `s3.2`); a guessed id with a title or label makes a new section or step.
- A list keeps at most 64 sections and 64 KiB (compressed). Beyond either limit the oldest
  closed sections leave it, and requests only they cited become set aside, so they never count
  as unanswered again. Open sections never leave; a 65th section is refused only when none is
  closed. The stored earlier revisions still hold the sections that left.
- A wrong id is refused with a hint naming the current ones (the open sections, or the
  section's steps), so one retry gets it right.
- An agent marking a step `blocked` or `cancelled` must give an `outcome` saying why. The
  user's own panel edits are not checked. In an agent that reviews incoming messages, new words a
  reviewed person writes there are reviewed first ([manager.md](manager.md#texts-that-are-not-messages)).
- A refused write is an ordinary failed tool call: the agent reads the hint and carries on.

### The closeout step

One app-added last step, "Close out: …", settles what the work touched. Its label lists only
what is still outstanding (for example `Close out: docs docs/a.md`); it finishes itself when nothing is left and reopens when something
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
- The app records decisions, not their truth: it cannot verify that a doc changed.

### Turn end

When a final reply publishes, the app settles the list: unfiled requests are set aside, and
open sections whose steps are all `done` or `cancelled` (or that have none) close as done
with the reply as their summary. A `blocked` step keeps its section open: its work is not
done. Settling is skipped, never fatal, when it fails.

The tool-error reminder runs after these checks and gives a run one nudge of its own: `issue_nudge` in `crates/modules/engine/src/runtime/build_tasks.rs`, called from `task_turn_end` in `crates/modules/engine/src/runtime/run.rs`, asks the agent to file the cause of a tool error or retry (see `docs/issue-reporting.md`). While an `ask_user_form` panel is unanswered it still fires, and adds that the agent files the issue, writes one short line and ends the turn without restating the form. It is not counted in the nudges above. Auditor chats are not excluded from it (not scheduled).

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
down the steps done; or ask the user. For a code change it also asks the agent to compare its
work with the `Plan:` line of the section's notes, which the Task Progress skill asks for
before the first edit (text: `turn_end_nudge` in `config/configuration/prompts/task_list.json`). It joins the history as a `task_list_read` row
attributed to the turn-end check, last in the history of the one model call that answers
it, so it shows in the activity group (`docs/context-assembly.md`).

A reply **names a blocker**, and ends the turn without a reminder, in these cases, checked in
this order:

1. A choice or form panel the user has not answered, or the app closed while the agent needed the
   browser inside it ([browser-page-away.md](browser-page-away.md)).
2. Background work of the session still running.
3. The flag check says the reply asks the user something (`needs_input`), or says the work could
   not be done (`failed`) and a tool call did fail in this run. A question in plain text is
   therefore enough; a form is not required.

The agent's Decision default model is asked first: one
fixed question on the start of the request and the end of the reply, 10 seconds, sure enough at
Scout's confidence bar (`runtime/turn_flag.rs`). With no Decision default, or no sure answer, the
Run status model (which falls back to the System default) is asked for the flag alone, 30 seconds.
When neither answers, the reply gets the reminder. Agents with both the status flag and the note
off have no flag check. Cases 1 and 3 (`needs_input`) raise the steward's `turn_needs_input` event.

The flag check is made before the loop's lock is taken for the reply (`early_flag` in `run.rs`), so
other chats go on meanwhile. It ends with Stop and after 60 seconds in all, and its answer counts
only if the run is still the same running turn, not stopped, and still allowed its model.

The full run status call (flag, note, suggestions) is made once, after publication, for the reply
that really ends the run (`docs/context-assembly.md`).

After the last reminder the turn ends. The run status request then names the work left, and
a `complete` or `unverified` flag becomes **`incomplete`** (`task_left_flag`): stopped with
task steps still open and no reason given.

**Unreleased broker work.** The run keeps the broker tasks it wrote to with a successful
`file_edit` or `file_write` (`broker_drafts` on the run); a `finish` or `abandon` the broker
accepts removes its task (one naming no task clears the list). When the turn would end with
any left, the run continues once with a reminder that an unreleased draft is not a finished
change: release a requested change with `finish` instead of asking, leave it unreleased only
when the user said draft only or asked to review it first, and say so when it waits on claims
or a running build. This one reminder
comes even when the reply asks the user (`needs_input`), since asking to release a requested
change is what it targets, and whether Task Progress is on or off (`build_tasks.rs`
`note_draft` and `draft_nudge`, called from the engine's `run.rs`). The exception is an
unanswered `ask_user_form` choice or form panel (`open_panel`): the draft then waits on the
user's answer and no draft reminder is sent.

**Asking without a form.** Last, when no form is open and the run has not had this hint yet
(`form_hint` on the run), `form_hint` in `run.rs` reads the final reply and sends one reminder,
never a block, when it claims a form was shown ("form below", "sent you a form", "form should now show", ...; not a bare "presented the"), lists
two or more numbered options with a pick word or question mark, or, in Plan mode
(`session_mode`), ends on a question. The reminder suggests calling `ask_user_form` or ending
the turn as it is. These are phrase matches, so a false hint costs at most one extra step.

### On and off

The ability's toggle on the Abilities page is its only on/off switch: its manifest declares
`default_policy` loaded for all roles, so it is on unless the viewed level or an upper
level saves it off. Off hides its tools and skills and turns its back end off with them: the task gate files
nothing, the task list leaves the model's context, the turn-end check sends no
reminders and the turn's end settles nothing (`task_off` on the run, set with the gate's settings in the engine's `run.rs`).
The critical tool guard is a safety check, not part of the list: its `critical_guard`
setting keeps applying whatever the toggle says.

### Settings (Task Progress ability, per agent)

| Setting | Default | Who | Meaning |
| --- | --- | --- | --- |
| `task_gate` | `all_tools` | all | Which tool calls file requests first (`all_tools`, `changes`, `off`) |
| `turn_end_nudges` | `2` | all | Reminders per turn before it may end with work left; `0` turns the check off |
| `steps_after_calls` | `3` | all | Tool calls of work after which an open section with no steps counts as undocumented; `0` never |
| `doc_closeout` | on | all | Docs opened or changed join the closeout step |
| `critical_guard` | `enforce` | all | The critical tool guard (`docs/critical-tool-guard.md`) |

Settings marked `admin_only` in the manifest are left out of the Abilities page for anyone
without administrator access, and a save by anyone else keeps their stored values.

### Cost

A turn with nothing left, or one held by an open panel or running background work, costs nothing
extra. Otherwise each reminder decision costs one short flag check, and each reminder one model
call (at most `turn_end_nudges` per turn) and one history row. The full Run status call is made
once, for the reply that ends the run.

## Out of scope

- Statuses are the agent's claims, not verified evidence: the check enforces that work is
  written down and finished or explained, not that a `done` is true.
- Nothing refuses a tool call for a missing step; steps are enforced at turn end only.
- Friction review: the app files detected friction in the issue tracker
  (`docs/issue-reporting.md`); it adds no turn-end reminder.

Back to the [documentation index](index.md).
