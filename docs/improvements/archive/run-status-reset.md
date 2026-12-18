---
status: done
summary: Archived, done. A run status flag and note were shown after their run ended.
---

# Run status flag and note shown after their run ended

Requested 2026-12-07 by the user (administrator) in session "Mobile Swipe Navigation and
URLs". Status: done (`b74fb407`), 2026-12-07.

## Symptom

The chat showed a run status flag "waiting" with the note "tracing test_login sign-in
storage" after the run that set it had ended, while the agent was no longer waiting on
anything. In the same run the turn-end task reminder did not fire although task steps
were open.

## Cause (found 2026-12-07)

The flag was not stale state. Each run keeps its own closing status (`run["closing"]`), and
`src/api/progress.rs` (`project`) shows it only for a completed run, so the chat showed the
last run's own status. That status was false: for a bridge model the turn-end check in
`task_turn_end` (`crates/modules/engine/src/runtime/run.rs`) asks a status call that reads
the reply text, and the reply claimed two searches were pending when no tool call had been
made. A `waiting`, `failed` or `needs_input` flag ended the turn without the reminder, with
nothing checking it against the run.

The proposed "clear the flag when a new run starts" fix was therefore not needed.

## Fix (released, job `b74fb407`, task `turn-end-status-verified`)

- `closing_holds(flag, running, failures)` in `run.rs`: `waiting` ends the turn only while a
  background call or build in the session is still running (`store.background_scan` plus
  `background::finished`); `failed` only after a tool call failed this run; `needs_input`
  stays the model's judgement. A claim that does not hold gets the normal reminder.
- `append_tool` counts failed tool results on the run as `task_failures`.
- Unit tests `closing_holds_tests` (3).

## Not done

- No runtime test reproduces the missed reminder end to end; only the decision is tested.
- The reminder does not yet say "you said you are waiting, but nothing is running".
- A false `waiting` set by the late status call after a run ends (`closing_late`) is still
  shown as stated; only the turn-end decision checks it.

Back to the [improvements list](../README.md).
