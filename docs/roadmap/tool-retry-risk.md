---
status: roadmap
summary: Tool retry-risk framework (parked 2026-11-03) - per-run repeat boundary, agent-written approval wording, retry risk on the Abilities page, tool audit, policy change requests, small-model intent check
---

# Tool retry-risk framework (2026-11-03)

**Review 2026-12-20 (session "Roadmapper").** Review findings (`work/roadmap-prs/tool-retry-other/STATUS.md` in the control project): most bullets are covered by what shipped since (the critical tool guard, the action ledger, Issue Reporting, `_repeat_of`). Still buildable, with packages: the Abilities page rows (`abilities-page-retry-risk/`, which also reports that the existing Advanced policies panel does not render) and per-tool repeat counts (`tool-audit-repeat-counts/`).

- Repeat boundary: a repeat matches only within one run. After the v2 task
  progress ability is ported, consider grouping by task instead.
- Agent-written approval wording at the approval gate, beside the fixed
  `<tool>.tool.json` warning.
- Abilities page: show each tool's retry-risk level, agent hint and user warning.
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
