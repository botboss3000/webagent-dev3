---
status: not pursued
summary: Hiding /proc with a hidepid mount, not pursued 2026-12-23
---

# Tool reach: `/proc` visibility (not pursued)

**Not pursued 2026-12-23** (roadmap triage with the user). The plan was to fix `/proc` visibility with a `hidepid`
mount, not a sandbox block. Review 2026-12-20: commands already cannot read `/proc`, and the mount would need a
capability the worker container does not have. What would bring it back: a command found able to read another
process's details through `/proc`.
