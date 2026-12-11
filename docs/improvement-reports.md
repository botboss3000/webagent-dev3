# Improvement reports

The Improvement Reports ability turns friction an agent's tool calls run into into
per-session reports, and makes the agent follow each one through: a one-line draft soon after
it happens, then a settlement (usually a spec in `docs/improvements/`) before its task list section
closes, or before the turn ends when it has none.
It replaces the friction review that Task Progress's "Close out" step used to carry. This
document is the feature's scope and requirements; mechanics live where they are used:

| Topic | Where |
| --- | --- |
| Rules: detection, thresholds, entries, drafts, settlement, steps text, reminders | `crates/modules/improvement_reports/src/lib.rs` (pure, with its tests) |
| Engine hooks: noting events and naming new reports, the flush, the turn-end reminder | `crates/modules/engine/src/runtime/run.rs` (`friction_observe`, `improvement_flush`, `improvement_sections`, `task_turn_end`, `improvement_settings`) |
| Section close refusal | `abilities/Core/task_progress/tools/shared/task_list.rs` (`save`) |
| Report steps in the call's guidance | `crates/modules/engine/src/context/assets.rs` (`project_context`) |
| Compaction retention of evidence | `crates/modules/engine/src/runtime/block_compaction.rs` (`retained`) |
| Failed or stale builds as friction | `crates/modules/engine/src/runtime/background.rs` (`build_friction_key`) |
| The `improvement_write` tool | `abilities/Core/improvement_reports/tools/improvement_write/` |
| Agent guidance | `abilities/Core/improvement_reports/skills/` (`improvement_reports`, `improvement_finder`) |
| Per-agent settings | `abilities/Core/improvement_reports/improvement_reports.json` |
| Storage keys (user plane, deleted with the session) | `session_improvements:<sid>`, `improvement_pending:<sid>` |

## Scope

- Available to every tier, **off by default**: the ability's toggle on the Abilities page is
  its only on/off switch. Turning it on turns on recording, report steps, section-end and
  turn-end enforcement, the `improvement_write` tool and skills, and the Improvements panel;
  off turns all of them off. An agent that never saved the toggle has it off
  (`DEFAULT_OFF` in `crates/modules/abilities/src/controls.rs`); the engine derives the
  rules' `enabled` from it (`improvement_settings` in the engine's `run.rs`), so there is no
  separate setting.
- Reports are recorded only while an **administrator** is the user (`task_admin`, set at the
  task gate). Other users' sessions record nothing (see the roadmap).
- The agent writes specs itself, as files under `docs/improvements/`, through ordinary
  broker docs work. The app keeps only the report records.

## Requirements

### Detection

After each tool result the engine notes its friction events (`events`):

- keys at once: refused, failed, not run, held or denied calls (`tool: error_kind`); results
  cut short (not bounded pages or ranked finds); a cut result paged back with
  `recall_compacted`; a `file_write` replacing a file of 40+ lines while changing under a
  quarter of it; the same `file_read` range read again;
- metrics compared with thresholds at the next flush (`hits`): empty searches in a row
  (`empty_searches` 3), one result paged (`pages` 3), tool calls since the last
  `task_list_write` (`calls_per_step` 15), one call's seconds (`wait_seconds` 60) and result
  bytes (`result_bytes` 8192). A streak counts once at its threshold; every slow call and
  big result counts;
- builds that end failed or stale, which their background notice queues in
  `improvement_pending:<sid>`.

Each event keeps the call's history `call_id` and a 300-character snippet of what the result
said (error, message, reason or output).

### Reports

The flush (`improvement_flush`) runs at the start of every model step and before every tool
call. It counts tool calls for the draft window, turns events into hits and records them:
a new `tool: kind` opens report `rN` (at most 32 per session), linked to the task list
section current at that moment (the newest open section with a step in progress, else the
newest open section; none without a list); a known one counts again and
keeps up to 8 evidence snippets (within `evidence_bytes`, 2048) and 8 call ids. A settled
report seen again counts but stays settled.

A report is `detected`, then `drafted`, then `settled` with an outcome:

- `proposed`: the agent wrote or extended a spec; the note is its path, which must be a `.md`
  file under `docs/improvements/`;
- `duplicate`: an existing spec covers it; the note is that spec's path;
- `expected`: nothing to improve; the note says why (10+ characters).

`improvement_write` drafts (one line, 10–300 characters) and/or settles one report by id; an
unknown id is refused with the session's report list. The app checks the path's form, not
that the spec exists.

### Steps in the agent's context

While the ability is on and the session has reports, each model call's guidance gets one
contribution (`native_improvement_reports`, call lifetime, never in history):

1. **At detection:** the tool result that opens a report is followed by its own history
   message, `Friction recorded: <tool>: <kind>; report rN opened`, asking for a draft within
   `draft_calls` (3) tool calls and a settlement before its section ends. It is journaled
   the way publish hints are (one user message right after the result, joined with a
   publish hint when both apply; in a parallel batch after the batch's last result), so the
   tool's output stays byte for byte what provenance verifies. The engine names the id as
   the result arrives, from the kinds and next id the last flush left on the run
   (`improvement_known`), and the flush's record gives the same id. Reports a result cannot
   name (failed builds, or a result before the run's first flush) get the line in the next
   call's guidance instead.
2. **Report steps:** one line per unsettled report with its count, its section, state and
   latest evidence.
   Once `draft_calls` tool calls pass without a draft, it shows `draft overdue` and asks for
   the drafts now.
3. **Compaction:** when a background summary starts beside a call, the next call's steps ask
   for every open report to be drafted now.

Because the steps and evidence come from the stored reports, they survive compaction. The
counted results themselves are also kept whole: block compaction treats unsettled reports'
call ids like critical calls (never trimmed).

### Section end

A `task_list_write` that marks a section `done` or `cancelled` is refused while reports
linked to it are unsettled; the refusal names the reports and the `improvement_write` call
that settles them. The refusal itself is not friction: it opens no report. The user's own list edits and the app's turn-end settle are not refused.

### Turn end

After the flush and the task list's own check (`docs/task-progress.md`), a reply that would
end the turn continues with a reminder naming the reports that are due, up to
`turn_end_nudges` (2) per run, unless its status flag is `needs_input`. A report is due when
it has no section, or its section is closed or has no step left but its closeout step;
reports of a section still at work wait for its end. Each reminder costs one model call and
joins history like the task list's reminder. With the ability off, an administrator's turn
end drops the session's reports, so no section waits on them.

### Improvements panel

The chat's Chat options popover lists an **Improvements** row, after Tasks, once the session
has a report; it shows settled of all reports and opens a read-only list
(`web/chat/controls/improvements-chip.js`). Each report shows its id, `tool: kind`, how often
it was counted and its section, its status (detected, drafted, settled with the outcome),
the draft, the outcome's note (spec path, reason or covering spec) and its newest evidence.
The list loads when the chat opens and after each agent reply. Its data is
`GET /api/v3/sessions/{sid}/improvements` (anyone who can view the chat; signed-in app only,
not embeds or the agent browser): `{reports, settled, total}`, newest first, shaped by
`panel` in the module crate. Reports exist only for administrators' runs, so other chats
show no row.

### Settings (Improvement Reports ability, per agent)

| Setting | Default | Meaning |
| --- | --- | --- |
| `draft_calls` | 3 | Tool calls before a report's draft is overdue |
| `turn_end_nudges` | 2 | Turn-end reminders while reports are unsettled; `0` none |
| `evidence_bytes` | 2048 | Evidence text one report keeps |
| `instructions` | write specs in `docs/improvements` | What the agent does with friction it proposes to fix |
| `empty_searches`, `pages`, `calls_per_step`, `wait_seconds`, `result_bytes` | 3, 3, 15, 60, 8192 | Thresholds |

## Roadmap

Server-side intake instead of agent-written files, GitHub issues, merging across sessions,
and non-administrator users are planned in
[the roadmap spec](improvements/roadmap/improvement-reports.md).

Back to the [documentation index](index.md).
