---
status: deferred
summary: Open questions on agents' own skills (who may read them, other modes, sharing, the stored placeholder); the feature itself is described in docs/agent-own-skills.md
---

# Agents' own skills: open questions

**Deferred 2026-12-23** (roadmap triage with the user). The feature is live and described in
[agent-own-skills.md](../agent-own-skills.md). What would bring these questions back: several
people using one agent's own skills, or a request to share own skills between agents.

## Not decided

- Who may read an agent's own skills when several people use the same agent. Left open: it needs more development, probably an Agent own skill ability with configuration an agent designer can choose. Main Notes already cover most of this need, since they are notes kept across sessions.
- Whether own skills may be saved in any mode other than `selectable`.
- Whether an own skill can ever be shared with another agent. Recommended: no.
- Whether the internal `ability_id: "base"` placeholder for own skills is dropped from the stored selector.
