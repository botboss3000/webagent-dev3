---
status: planned
summary: User consent for issue reports - Panel 1 (asking a non-administrator before their agent's issue report is filed) is built (docs/issue-reporting.md); Panel 2 (sharing the conversation data an investigation needs) is planned
---

# User consent for issue reports (2026-12-19)

**Scheduled 2026-12-23** (roadmap build agreed with the user). In two stages: the report panel, then the panel to share conversation data.

**Review 2026-12-20 (session "Roadmapper").** Package, in two stages: `work/roadmap-prs/issue-report-consent/` in the control project.

Today friction is detected and filed only for administrators' runs
(`improvement_flush` in `crates/modules/engine/src/runtime/run.rs` checks
`task_admin`), and an occurrence's `note` holds the tool's own message text. Before
detection covers ordinary users, in production, two consent steps are needed.

## Panel 1: send an issue report

**Built** (broker task `consent-send-card`): the "Send this issue report?" card for reports an agent writes outside an administrator's own turn; see "Consent before filing" in `docs/issue-reporting.md`. Detected friction for ordinary users stays off; the text below is the original plan.

- When a run hits detected friction or the agent wants to file one, the user sees a
  panel in the chat: what went wrong in one line, what the report contains (the tool,
  action, error code, time and pointers to the chat, run and call, never message text
  or tool arguments) and Send / Don't send.
- Don't send records nothing. A per-user setting can remember "always send" or
  "never ask"; the default asks.
- Agents file through the same panel, so a filing never leaves without the user's
  yes.

## Panel 2: share data for the investigation

- A separate, later question, asked only when an administrator needs the context
  behind a report: "Allow the team to read this chat's messages around the error
  (from X to Y) to investigate?" with Allow / Decline and an expiry.
- Allow grants read access to that window of that chat only, for a limited time,
  recorded with who read it and when. Decline or expiry leaves the pointers
  unreadable; the report itself stays.
- Without this grant, the occurrence pointers (session, run, call) open only for
  someone the chat's normal permissions already allow, so a production
  administrator cannot read a user's conversation through the tracker.

## Data rules this depends on

- Occurrences store content-free facts and pointers (see docs/issue-reporting.md,
  "Occurrence pointers"); the cause grouping must work from the error code and the
  app's own message templates, not user text.
- In production, an occurrence's free-text `note` is reduced to the app's own
  message template or the error code, since some tool messages quote paths or
  user input.
