---
title: "Detected friction"
status: living
summary: "Detected friction, a part of Issue Reporting"
index: false
---

# Detected friction

Part of [Issue Reporting](../issue-reporting.md).

The app files friction on its own, replacing the retired Improvement Reports ability. It
works only while Issue Reporting is on for the agent (its Abilities page toggle, off until
saved on: `DEFAULT_OFF` in `crates/modules/abilities/src/controls.rs`) and the turn is an
administrator's own (`task_admin`: an administrator in a chat they own). The agent is never told: no message joins a tool result, no
report steps enter its context, and nothing holds a turn or a task section open.

- After each tool result the engine notes friction events (`events` in
  `crates/modules/improvement_reports`, the detection rules): refused, failed, held or denied
  calls; the same cut result paged back 3 times in one run; a large `file_write` that changes little; 3 empty searches
  in a row; a call over 60 s; and a result over 32 KB. A user's own choice (a denial, a
  skipped call) is not friction. Neither are plain measurements: corrected calls (a clamped
  limit), paging, rereads, results cut short, long steps, or a `shell` command's own non-zero
  exit. Builds that end stale
  (not failed: a failing check is the agent's own code, already told in the notice) are queued by their background notice in `improvement_pending:<sid>`.
- The flush (`improvement_flush` in the engine's `run.rs`, at each model step, before each
  tool call and at turn end) turns them into hits and files each with `Issues::file_detected`,
  the one intake function for problems the app finds itself. It takes the source, feature,
  kind, priority, place, cause text, evidence and pointers (`Detected`); friction uses the
  feature `Agent tools` and the kind `friction`.
- **Key.** An entry's `error_signature` is the place (`file_read: not_found`) plus the cause,
  the result's error text through the Causes rule above, so one entry is one cause. Tool output
  is never read. A result with no error text adds no cause. Neither does error text from a `failed`
  result without an error kind or from an MCP server's tool: it can hold user content and is kept
  only as the occurrence's evidence. Values the call sent
  are masked in the cause for the same reason.
- **When an entry opens** (`Open`, the intake rules). Below its line a hit is only a
  content-free sighting (key, chat, day) in `sightings`, kept at most 7 days; the entry's first
  occurrence carries the total.

  | Rule | Opens | Used for |
  |---|---|---|
  | `AtOnce` | the first hit | `outcome_unknown` (`high`), `read_failed`, `too_large`, a result over 32 KB (`low`), and every System failures source except log errors and browser script errors |
  | `FRICTION` | 5 hits from 3 chats within 7 days | other failed tool results, empty-search streaks, slow calls, a build's background notice |
  | `ACROSS_CHATS` | the same refusal in 5 different chats within one UTC day | a tool result with status `rejected`: the refusal already tells the agent what to do, so only many chats making the same mistake point at the tool's description or hints, which the entry names as the likely cause |
  | `ON_REPEAT` | the second sighting within 7 days, from any chat; the System failures queue files a key once per 5-minute pass, so repeats inside one pass are one sighting | an error log line (and browser script errors, Issue fix 5) |
- **Seen again.** An open, in-progress or deferred entry with the key counts it. A fixed one
  (`resolved` or `unverified`) opens again with a comment naming the old status, commit and
  note. One closed as `wontfix`, or whose cause has an `expected` verdict, only counts. A
  duplicate passes it to the entry it was merged into. An `expected` verdict on an entry from
  before causes joined the key also still holds: the hit is counted there.
- **Rate limit.** An entry stores its first 5 occurrences one by one. After that, hits of the
  same chat and cause within an hour add to that chat's newest row (`hits`).
- Intentionally, every flush takes the pending build keys before checking the ability, so
  builds that fail while Issue Reporting is off (or for a non-administrator) are dropped, not
  filed later when it is switched on. A single filing finds-or-creates its entry and records
  the occurrence in one `BEGIN IMMEDIATE` transaction, so concurrent filings share one entry.
