---
status: roadmap
summary: Installed plugin packages (parked 2026-11-11) - move them out of the checkout before production
---

# Installed plugin packages (2026-11-11)

Diagnostics, optimization and MCP packages live under the checkout (Git-ignored,
root-owned binaries). Before production, move installed packages and their data
to an installed-plugins location; until then leave them.
