---
status: wip
summary: Legacy backlog, partly done. The loop hangs on its process-wide gate until the watchdog restarts it.
---

# Loop process hangs on its process-wide gate

Found 2026-12-13 in session `42594818` ("improvements"): a queued tool call sat
undispatched until the watchdog restarted the loop. Diagnosis by the operator.

## 1. Loop hangs holding the process-wide gate; queued calls never dispatch

- **Status:** open (diagnosis stage; diagnostics released, cause path not yet proven)
- **Category:** bug, availability
- **Symptom:** `file_write` request `archive-rf-delete-1` (run `9e490b96`) was returned by the model step at 12:31:23 UTC and never dispatched. The user's "status?" (12:32:37) did not unstick it. The watchdog restarted the loop at 12:34:26; the pending user message then made the call `not_run`, and the agent re-sent it. Users see the agent go silent until they nudge it.
- **Evidence:**
  - An `admin.db` transaction opened at 12:31:21 and stayed at BEGIN.
  - Watchdog warned at 120 s in stage `dispatch_gate`, then restarted the loop.
  - A second stall the same day, 12:25-12:28, stage `claim`.
  - About 10 watchdog restarts 12-09 to 12-13 in rollback containers (~1.5-2 a day, clustered).
  - The run was a victim, not the holder.
- **Root cause (unknown):** the loop hung on `webagent_gate` (`app.handles.gate`). Which code held it is not proven. Suspects from code reading:
  1. the scheduler's per-account pass holds the gate across `followup_tick`, `drain_message_queues` and run reconciliation with no timeout (`scheduler.rs` ~592-770);
  2. the claim step takes `context_gate` while holding the gate (`scheduler.rs` ~819-852).
- **Released diagnostics:** broker task `gate-holder-diag`, job `7921d82f-6c68-4cba-b726-3cec1304689b`, commit `670114a`. Watchdog lines carry `gate=` naming each held and waiting gate call site with seconds (`webagent_gate::open_holds`); `diagnostics.held_transaction_backtraces` is on so a long-open transaction names its opener (`docs/logging.md`).
- **Proposed fix:** when the next stall logs its holder, fix that path (bound the hold, or release the gate before slow work) with a test that reproduces the hang on old code.
- **Acceptance:** the reproducing test fails before and passes after; no watchdog restart for about 2 days after release.
- **Release lane:** Rust (engine scheduler) + test.
- **Pitfalls:** a `not_run` right after a user message is the designed skip-on-new-message path (`execute_tool_step`, `run.rs` ~2181), not a stall; check the watchdog log before calling it one.

## 2. read_session on the current session showed only InternalError

- **Status:** done (job e47bf1f1): `own_session_refusal` in `abilities/Core/agent_management/tools/shared/orchestration.rs` returns a readable `own_session` refusal naming `search_this_session` for `read_session` and `stop_session`; test `targeting_the_current_session_returns_a_readable_refusal`
- **Category:** diagnosability
- **Symptom:** `read_session` on its own session failed with only `Execution/InternalError`, so the agent guessed at session size as the cause.
- **Root cause:** `in_scope()` returned `Err("Use the current conversation directly")`, and `boundary()` in `crates/modules/engine/src/tools/failure.rs` drops every native tool error's text.
- **Open follow-up (operator decision pending):** any other native tool `Err` still reaches the agent as only `InternalError`; options are a vetted refusal message that survives `boundary()`, or converting known refusals to normal results per tool.

---
Index: [docs/index.md](../index.md)
