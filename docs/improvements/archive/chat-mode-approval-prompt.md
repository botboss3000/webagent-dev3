---
status: done
summary: Archived, done. Ask mode should attempt edits and rely on approval prompts.
---

# Ask mode should attempt edits and rely on approval prompts

## Status
done (d322772a)

## Category
workflow friction, guidance gap

## Symptom
When the user asks to make edits (e.g. “proceed with edits”, “write the specs”), the agent treats Ask mode as a reason to stop without attempting the write/edit calls. The user receives no approval prompt for the requested change, even though Ask mode is intended to gate execution via tool approvals rather than block the attempt entirely. The agent may also report being blocked by Ask mode instead of making the concrete tool call that would surface the approval card.

## Evidence
Session `4eb24b9d-0349-458f-8b7f-50cddbbe0b84` (2026-12-11).
- User asked multiple times to “proceed with edits” / “write the specs”.
- Agent attempted `set_execution_mode` to Auto; the result returned Ask (`"The user chose Ask mode instead of Auto..."`, revision 4). Agent then did not call `file_write`/`file_edit`/`build_work` actions to create spec files.
- Agent replied: “I couldn’t write the specs because execution mode is Ask…” and “I did not call the file-writing tools... so there was no approval prompt for writing the specs.”
- User follow-up: “why didn't you ask for the necessary permission? I authorized the build tool, but there was no request to write the specs. did you request permission to write the spec?”

## Root cause
Guidance/behavior gap. The agent interpreted Ask mode as “do not execute changes” and stopped before making a tool call that would trigger approval. The intended behavior (per user) is: attempt the requested execution; the system/user approval prompt is the gate. The agent also did not distinguish “mode blocks execution silently” from “mode allows execution after approval prompt”.

## Code locations
- `config/webapp/` and agent execution-mode guidance (Ask/Auto semantics surfaced to model)
- `abilities/Administrator/base/` or system/tooling guidance that describes Ask mode behavior (model-facing instructions)
- Tool approval/permission path for write tools (`file_write`, `file_edit`, `build_work` actions that mutate) in runtime/tool dispatch (verify actual gating)

## Proposed fix
1. Update model-facing Ask-mode guidance to clarify: in Ask mode, do not make unapproved changes silently, but **do attempt the concrete tool call** for an explicitly requested change so the normal approval prompt can be shown; only stop if the user denies or does not approve.
2. Add guidance: when user explicitly asks to “write/proceed/edit”, do not preemptively refuse because mode is Ask; make the write attempt and let approval UI handle authorization.
3. Add a short reminder in tool-refusal/not-run handling: if blocked by mode/approval, the next step is to issue the specific tool call that requests approval (unless user withdrew the request).
4. Consider runtime/UI affordance: when agent says “blocked by Ask mode”, include a direct “request approval by retrying the action” path.

## Acceptance
- In Ask mode, when user explicitly asks to write a spec/file, the agent issues the relevant write/edit tool call and the user sees an approval prompt (or the call runs if already approved).
- Agent does not claim “no approval prompt because Ask mode” without having attempted the tool call.
- If user denies approval, agent reports denial and does not retry the same write without new instruction.
- Existing Auto-mode behavior unchanged.

## Release lane
Guidance/prompt change: live/plugin-doc or config guidance lane as applicable. If runtime approval behavior needs adjustment, normal code release lane.

## Pitfalls
- Do not encourage repeated retries after an explicit denial.
- Keep destructive/build actions gated; “attempt so prompt appears” applies only to user-requested actions.
- Avoid duplicate prompts by using stable request IDs and not reissuing identical denied calls.

## Completion notes
Released 2026-12-11 in commit d322772a (broker job cb3cec53): the base skill says Ask mode never stops requested work: make the call and let its approval card ask. No runtime change needed. Archived 2026-12-11.
