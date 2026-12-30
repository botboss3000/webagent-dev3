---
title: "Actual reference Models renderer — 2026-10-03"
status: living (route registry)
summary: "Actual reference Models renderer — 2026-10-03, a part of UI journeys"
index: false
---

# Actual reference Models renderer — 2026-10-03

Part of [UI journeys](../ui-journeys.md).

`v3/ui/main-panel/agents/pages/model-table.js` now mounts the actual reference
`ui/shared/js/model-table.js` and standalone model analytics component from
`v3/v2_ref`, copied into `v3/ui/shared/models/`. It does not use the former
reconstructed v3 renderer. Reference app3 styles and required helper functions
are included locally. The v3-only adapter translates scoped catalog records and
role appointments; no v2 API fallback is allowed. Unknown/shared records stay
in catalog snapshots, writes retain revision fences, row removal only unlinks
from this agent, and existing per-role backup candidates are retained.

Pending UI remains present with `NEED BACKEND CONTRACT`: entitled catalog,
discovery/provider presets, custom transports/base URLs, usage/analytics/reset,
metadata/reference pricing, account defaults and named credential libraries.
Discovery is not simulated; supported providers
allow manually entered upstream model IDs. Each agent model's Aliases line
(dropdown, +, up/down, remove) edits that model's ordered backups. Named credential library
operations remain pending. Selecting ChatGPT Subscription issues the
verification code immediately; Reset cancels that connection's pending flow.
The picker previews the four public GPT-6 choices before authorization and
replaces them with the connected account's visible catalog after authorization.
The preview does not establish account entitlement. Credential writes and
authorization are connection-owner-only. Reference files remain in
v2_ref because these backend-dependent features have not completed migration.

Observed authenticated journey on https://dev.webagent.live:
`/app?tab=agents&agent=agent-523bff26b77d25c5c61b2bb2f47f2498&agentView=agent-models`
(the existing Models UI port verification fixture). After the final source edit,
reloaded, opened the original roles menu, assigned System, reloaded again and
asserted Standard and System were displayed on the first saved row. The original
inline rename editor had saved `Actual reference port verified`, also retained
after reload. Expanded details showed adjacent pending markers for pricing,
account defaults and aliases. Resource
entries showed zero /api/v1 or /admin/settings requests. A final screenshot was
captured at 18:14:46 UTC. Default-agent credentials and provider workloads were
not changed or executed.

Mock adapter checks (not live authorization tests): existing backup candidates
survived a roster save; a freshly loaded read-only adapter rejected the write
with zero PUT calls. Browser module loading and git diff --check passed. Node
was absent, so no Node CLI syntax/test command ran. Provider authorization/key
rotation, physical drag gestures, mobile layout and both-theme regression checks
are not established by this journey and remain follow-up verification. No Rust,
schema, service restart or image deployment was performed by this UI port.
