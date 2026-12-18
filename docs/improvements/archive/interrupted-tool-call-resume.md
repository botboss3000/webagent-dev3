---
status: done
summary: Archived, done. Continue after tool calls interrupted by a user message.
---

# Continue after user-message-interrupted tool calls

## Status
done (d322772a)

## Category
workflow friction, guidance gap

## Symptom
When the user sends a message while the agent is working, in-flight tool calls can end as `not_run` (“the user sent a message before this call started…”). The agent may stop, switch context, or fail to re-issue the interrupted calls even though the user did not ask to stop the work. This drops requested actions (e.g. writing specs) unless the agent manually notices and retries every interrupted call.

## Evidence
Session `4eb24b9d-0349-458f-8b7f-50cddbbe0b84` (2026-12-11).
- After the user said “proceed with edits / and write the specs”, the agent issued `set_execution_mode`, `task_list_write`, and `build_work begin`; all returned `not_run` because the user sent a message before the calls started.
- The system recorded friction reports r10–r12 (`set_execution_mode: not_run`, `task_list_write: not_run`, `build_work: not_run`).
- The agent had to manually re-issue the calls. The user later asked: “why didn’t you ask for the necessary permission…” and clarified they wanted the specs written.
- User request for this spec: “We also need to note the issue that your calls were interrupted by a message. that also needs to be resolved and avoided, or for you to have instructions during the interruption that you need to repeat/continue your tools unless the user explicitly asks you to stop”.

## Root cause
Interruption handling/guidance gap. User messages can preempt queued tool calls; the model receives `not_run` results but there is no strong instruction/contract to automatically resume the interrupted plan unless the user explicitly cancels/redirects. The agent can also misread interruption as “user no longer wants this”.

## Code locations
- Runtime/tool dispatch path that marks calls `not_run` when a user message arrives (verify exact component)
- Model-facing guidance for handling `not_run` / interrupted tool calls (base/tooling instructions)
- Task/turn handling where a mid-run user message is injected

## Proposed fix
1. Add explicit model-facing instruction: if a tool call returns `not_run` because a user message arrived, read the new message; if it does not cancel/redirect the work, **re-issue the same intended tool calls** (with updated request IDs/digests as required) and continue.
2. Add guidance: do not interpret an interruption as withdrawal of consent. Only stop when the user explicitly asks to stop/cancel or changes the task.
3. Consider runtime support: queue or auto-replay safe/idempotent interrupted calls after the user message is handled, or provide a structured “interrupted_calls” resume hint.
4. Ensure resumed write calls still go through normal approval gates in Ask mode.

## Acceptance
- When a user message interrupts queued tool calls, agent continues the requested task after addressing the message unless user explicitly cancels/redirects.
- Interrupted `not_run` calls needed for the task are retried with correct arguments/IDs.
- No duplicate unsafe side effects: retries respect request IDs/digests and approval/denial state.
- User can explicitly stop work and agent honors that.

## Release lane
Guidance/prompt change first (live guidance/config); runtime queue/replay behavior would require normal code release lane.

## Pitfalls
- Avoid retrying calls the user explicitly canceled or superseded.
- Do not replay stale writes without refreshing digests/request IDs.
- Preserve approval/denial decisions; a denied call must not be retried as if approved.

## Completion notes
Released 2026-12-11 in commit d322772a (broker job cb3cec53): the base skill tells the agent a `not_run` interruption is not a stop and to re-issue the call (fresh request ID/digest; read state first for uncertain writes); the runtime's `not_run` text says the same. Item 3 (runtime replay of interrupted calls) not built: resumed calls go through the normal approval gates, which item 4 needs, only when the agent re-issues them. Archived 2026-12-11.
