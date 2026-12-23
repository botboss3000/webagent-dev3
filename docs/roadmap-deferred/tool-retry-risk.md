---
status: deferred
summary: Tool retry-risk ideas postponed 2026-12-23 - per-task repeat boundary, agent-written approval wording, policy change requests, intent check, Abilities page retry rows
---

# Tool retry-risk framework: postponed ideas (2026-11-03)

**Deferred 2026-12-23** (roadmap triage with the user). Most of the original list is covered by what shipped since
(the critical tool guard, the action ledger, Issue Reporting, `_repeat_of`). The per-tool repeat counts are scheduled
in `docs/roadmap/tool-retry-risk.md`. The rest, including the Abilities page retry-risk rows (whose review found that
the Advanced policies panel does not render), is postponed. What would bring it back: repeat counts showing tools
whose risk level is wrong, or a user request for one of these.

- Repeat boundary: a repeat matches only within one run. After the v2 task
  progress ability is ported, consider grouping by task instead.
- Agent-written approval wording at the approval gate, beside the fixed
  `<tool>.tool.json` warning.
- Tool audit UI: track repeat approvals/declines per tool to review risk levels.
- Policy change requests: a "Request policy change" button; requests appear in
  the tool audit with requester, note and an admin-set status. The change itself
  is an ordinary coding request editing `<tool>.tool.json`.
- Reset by citing a fix: let an agent clear the repeat guard by naming the fix.
- Intent check: a small model judges whether an unasked write matches what the
  user asked (user messages only count as authority) and returns allow, ask or
  deny; failure or timeout asks; per-tool opt-in. Settle model, latency budget
  and audit counting first.
- Tool audit: demote audited tools, typed rejections naming the cause, per-tool
  match keys and automatic outcome checks.
