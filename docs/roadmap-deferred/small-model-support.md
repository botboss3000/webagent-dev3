---
status: deferred
summary: Small-model support ideas postponed 2026-12-23 - find-callers helper, self-enforcing verdict tools, handing a step to a stronger sub-agent
---

# Small-model support: postponed ideas

**Deferred 2026-12-23** (roadmap triage with the user). The scheduled parts are in `docs/roadmap/small-model-support.md`;
escalation is now Auto-plus (`docs/roadmap/auto-plus.md`). What would bring these back: small-model runs still failing on
the same causes after Part 2 and Auto-plus ship.

Later, from the same list: pattern search in task drafts and a find-callers helper; verdict
tools whose schema enforces their own rules; every error names the next step.

Next after that: let an agent hand one bounded step to a stronger sub-agent. This needs
sub-agents to use the parent's broker task, limited to named files; today a sub-agent cannot
see its parent's broker task.
