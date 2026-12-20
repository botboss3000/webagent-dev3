---
status: done
summary: Browser sessions (parked 2026-11-08) - configurable caps per app and per user with a queue, folders deleted with their chat
---

# Browser sessions (2026-11-08)

**Review 2026-12-20 (session "Roadmapper").** Built on 2026-11-08 (commit `6d63e7bd`): `MAX_PRIVATE_SESSIONS` is gone, and `config/browser/browser-limits.json` holds the per-app (5) and per-user (4) limits, the queue and the idle times; folders are deleted with their chat. Still open: the real memory per browser was never measured (plan: `work/roadmap-prs/browser-memory-measurement/PLAN.md` in the control project).

Browser folders are temporarily capped at 100 (`MAX_PRIVATE_SESSIONS`). Target:
configurable running browsers per app (5) and per user (4) in a described JSON
setting, a queue at either limit, and folders deleted with their chat session.
Measure real memory before production.
