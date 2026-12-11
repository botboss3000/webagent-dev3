# Improvement reports: final design (roadmap)

**Status:** deferred. The MVP (`docs/improvement-reports.md`) records friction per session
and has the agent write spec files in `docs/improvements/` itself. That suits development
with one administrator; it does not suit real users, where agents must never share files.

## Goals

1. Agents report; administrators read. No agent writes or reads another agent's report
   files.
2. The same issue found by many sessions becomes one item with many occurrences.
3. Reports work for every user, with administrators deciding what non-admin sessions may
   report.

## Proposed design

### 1. Structured report submission (server-written intake)

`improvement_write` gains `submit`: symptom, evidence (taken from the stored report, not
retyped), proposed fix, alternatives, category and severity. The server writes the record;
the agent writes no file.

- Destination interface (`Sink`): `file` (today's `docs/improvements/inbox/<id>.md`, written
  by the server), `admin_inbox` (records in the application plane with an Administrator page),
  `github` (an issue per item through the Git Hosts module, with labels), later others.
- One sink per deployment in config (`config/improvement_reports/sinks.json`), switchable live.
- Curating the inbox into topic specs becomes an administrator or administrator-agent task.

### 2. Cross-session merging

Each report gets an event key: `tool: kind` plus a normalized error signature (error kind,
message with paths, ids and numbers stripped). The sink merges by key: new occurrences add a
count, session ids, timestamps and evidence to the existing item, never a second item. An
agent sees only whether its report merged ("merged into item #123"), not other sessions'
content.

### 3. Non-administrator users

- An owner-level setting picks what non-admin sessions do: `off`, `record` (silent records
  only: no steps, no reminders, no model cost) or `report` (as admins).
- Evidence from users' sessions is redacted before it leaves the session (credentials,
  personal data, file contents beyond the error line), and admins see it only through the
  sink.

### 4. Compaction

Ask for drafts in a dedicated step before a blocking compaction, when the cost of one model
call is worth it (today the ask rides in the next call's guidance).

### 5. UI

The per-session panel is built (Chat options, Improvements; see
[the feature doc](../../improvement-reports.md)). Still to come: links from a report to its
spec and evidence calls, and an administrator list across sessions (merged items, counts,
sink status).

## Open questions

1. GitHub repository and label scheme per deployment, and who owns the token.
2. Retention of merged items and their evidence.
3. Whether `record` mode for non-admins is on by default.

## Code locations (MVP)

`crates/modules/improvement_reports/src/lib.rs` (rules), engine hooks in
`crates/modules/engine/src/runtime/run.rs` (`friction_observe`, `improvement_flush`), the
section close refusal in `abilities/Core/task_progress/tools/shared/task_list.rs`, the tool in
`abilities/Core/improvement_reports/tools/improvement_write/`.
