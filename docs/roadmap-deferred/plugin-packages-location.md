---
status: deferred
summary: Installed plugin packages (deferred 2026-12-23) - move them out of the checkout before production
---

# Installed plugin packages (2026-11-11)

**Deferred 2026-12-23** (roadmap triage with the user). Postponed: it matters only for production, which is not being built. What would bring it back: work on a production release.

Diagnostics, optimization and MCP packages live under the checkout (Git-ignored,
root-owned binaries). Before production, move installed packages and their data
to an installed-plugins location; until then leave them.
