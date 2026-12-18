---
status: done
summary: Archived, done. Reading another session for a review.
---

# Reading another session for a review

## Status
done 2026-12-12, verified live. Releases: `dbe578b0` (task `session-review-messages-view`:
messages view, `search_sessions` `session_id` and `role` filters), `80e5edd3` (task
`session-review-user-messages`: user chat messages merged before the run they started, in
every view), hotfix `5bf42a2f` (task `session-chat-page-size`: chat read in pages of 50, the
store's maximum, after `80e5edd3` broke both tools).

## Completion notes
- 2026-12-12: `read_session` `detail: "messages"` on session 4eb24b9d returned turn 1 as the
  user's request (`kind: "user"`).
- 2026-12-12: `search_sessions` with `session_id` 4eb24b9d and `role: "user"` searched one
  session (`sessions_searched: 1`) and returned only `role: "user"` turns. Broker background
  notices are stored as user turns, so they also match `role: "user"`; not a defect of the
  filter.
- Archived by task `docs-improvements-checkout-sync` (session
  `3a2ceb73-43b7-4926-a07c-f7be97f48513`).

## Category
workflow friction, token cost

## Symptom
Reviewing what a user asked in another session and how the agent answered needs the
conversation (user and agent messages), not the tool turns. `read_session` returns every
tool turn with arguments and results, so the messages are buried and the result is cut:

- `read_session` `all: true`, `detail: brief` on a 168-turn session returned only turns
  116-168 in a 24,812-byte result, cut at the preview; turns 1-30 were 13,457 bytes and
  turns 145-168 11,630 bytes, almost all tool turns.
- The brief view showed `kind: tool` and `kind: agent` turns; no user message appeared in
  any page read, so the user's own requests could only be found quoted inside the agent's
  replies or the specs it wrote.
- The cut results had to be paged back with `recall_compacted` `tool_call_id` (twice).
- `search_sessions` has no `session_id` filter, so a query aimed at one session also
  returned excerpts from four unrelated sessions (10,335 and 9,198 bytes).
- The review step took 15+ tool calls (Improvement Reports r1, r2, r3, r6 in session
  `3a2ceb73-43b7-4926-a07c-f7be97f48513`, 2026-12-11).

## Root cause
User messages were missing because both tools read only model interactions
(`StoreCore::session_interactions`); user messages live in the chat table
(`model_chat_page`).

## Code locations
- `read_session` tool (Agent Management ability) and its turn projection; find the handler
  with `file_search` for `untrusted_session_observation`.
- `search_sessions` handler (same ability), its `limits` block.

## Fix (as released)
1. `read_session` gained `detail: "messages"`: user and agent message turns only, tool turns
   collapsed to one count per gap.
2. User messages are included in every view.
3. `search_sessions` accepts an optional `session_id` and `role` (`user`/`agent`).

## Acceptance
- `detail: "messages"` returns every user and agent turn in order, no tool arguments or
  results, and a tool count per gap.
- `search_sessions` with `session_id` returns only that session's matches.
- Reviewing a 150+ turn session needs at most a few calls and no `recall_compacted` paging.

## Release lane
Code (Agent Management tools) plus the two tools' skills.

## Pitfalls
- Keep the access check per session unchanged; filters only narrow results.
- Message text stays marked untrusted session observation.

Back to the [improvement specs](../README.md).
