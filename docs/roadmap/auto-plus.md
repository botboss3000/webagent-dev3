---
status: wip
summary: Auto-plus (scheduled 2026-12-23) - an execution mode with Auto's permissions and a stronger model, moved into by the app after repeated failures, gated per owner plan
---

# Auto-plus

Decided with the user on 2026-12-23. Replaces Part 3 (escalation) of
`docs/roadmap/small-model-support.md`. In progress: Release A (counting and measurement only,
nothing moves) is described in `docs/auto-plus.md`; the rest below is planned.

- **The mode.** A new execution mode with Auto's permissions, its own stronger model and a higher reasoning effort,
  set like the other modes (`docs/model-assignment.md`).
- **Moving up and down** are tools of their own, in a separate ability, so an agent owner's plan can gate them as a
  premium feature.
- **When the app moves up.** The app runs the move-up tool itself after repeated failures: the same step fails 3
  times, or the same error repeats twice. It shows in the chat as a tool call.
- **Back to Auto** when the step succeeds, or after 10 model calls (a setting).
- **Limit.** At most 2 moves up per task; after that the agent stops and reports instead.
- **Who gets it.** An `owner_limits` key per plan in `config/access/policy.json`, checked by the server on every use
  against the plan of the agent's **owner**. Included for Plus and administrators. Free owners see it marked as a Plus
  feature. Guests never trigger it. If the owner's plan ends during a chat, the run goes back to Auto at the next
  model call.
