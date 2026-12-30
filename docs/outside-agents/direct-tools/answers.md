---
title: "7. Answers"
status: planned
summary: "7. Answers, a part of Design: direct tool use ('act as the agent'), the run part"
index: false
covers: crates/modules/outside_agents/run/src/*
---

# 7. Answers

Part of [Design: direct tool use ("act as the agent"), the run part](../direct-tools.md).

`wait_call(app, from, run_id, seconds, offset, answer)` reads the plain `run_index` status every 200 ms, then every 500 ms after 5 s (no decryption, one indexed row). It stops early on an end state or on a waiting card.

| Run state | `state` in the answer | Text / fields |
|---|---|---|
| index `queued`, `running`; `waiting_external` | `running` | "Still running. Call check_request with this id." |
| view `waiting_approval` | `waiting_for_person` | what is asked (tool name), the handover link from the chat part, "The app runs it itself once approved" |
| `completed` with row `tool:{call_id}` in `interactions` | `finished` | the tool's own result; `is_error` true when its status is denied, rejected, error, failed or held |
| `completed` without that row | `not_run` | "The app was changed before this ran. Send it again." (only after a rollback) |
| `cancelled` (or `stopped` / `failed` left by an older release), nothing dispatched | `not_run` | the saved reason (connection ended, switched off, stopped by the person) |
| `completed`, and `cancel_request` took back what it had asked the person | `not_run` | "It was cancelled before the person answered." |
| the run's saved status is `recovery` with `uncertain: true` (a write was going when it was cancelled or cut off; `command` in `src/api/chat.rs` ~:626 saves that, and the index shows it as `parked`) | `outcome_unknown` | "It may have taken effect. Check before sending it again." |

For index `parked` the saved run is read once to tell a waiting card from `recovery`. **A question that was taken back counts first**: the tool's own result only says that it asked, so the answer is `not_run`. Otherwise the row `tool:{call_id}` decides in every end state: a cancel that lands after the result was saved still gives `finished` with that result, and the text "It had already finished when the cancel arrived."

Common shape: `{state, request_id, tool, result?, result_part?, messages_from_person?, repeated?}`. A declined card is `finished` with the app's normal declined result.

- **`check_request {request_id, offset?}`**: looks up the run in the person's own store and requires `run.outside.line_id == caller.line_id`, so it still works after a reconnect. Anything else, including another client of the same person, is
  "No such request". It waits like a call. It costs no message and no slot, and counts only as a request.
- **Large results**: no overall size limit exists in the engine; the worker keeps at most 1 MiB. The stored result is always complete. The answer carries at most `result_max_chars` (45,000, because Claude Code puts a result over 50,000 characters into a file), its first line says "Part N of M. Call check_request with request_id "…" and offset X for the next part.", cut at a character boundary, with
  `result_part: {offset, next_offset, total}`; `check_request` with `offset` gives the next part.
- **Handed over** is recorded (`handed_over_at`) when a `finished`, `not_run` or `outcome_unknown` answer is built.
- **Built (R5):** `answer` names the request that is answered, so asking again under the same name within 2 minutes brings the same messages, and new ones after them (`handover.md` 3.4). `messages` holds only what the person wrote; the app's own notices are in `notices`. A waiting call asks every 3 seconds whether its connection is still open, and once more at the end; when it is not, nothing is handed out. `follow_call` goes on waiting while only a request the caller knows of stands in the way.
- **Messages from the person** and answers to forms, credentials and site requests are taken from the chat part's list for this connection and added to the next answer of any kind, also to a `nothing_new` answer of `read_session`, which has no call behind it ([section 11](the-tools-this-caller-may-use.md)).
- The outside agent cancels with the protocol's cancel: the existing `command(run, "cancel")` (`src/api/chat.rs:626`) after the same ownership check. A write that was already going ends as `outcome_unknown`.
