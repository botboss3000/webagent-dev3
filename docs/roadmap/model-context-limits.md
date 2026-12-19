---
status: roadmap
summary: Model context limits (parked 2026-11-15) - placeholder 256k limits to check against each provider
---

# Model context limits (2026-11-15)

Every model without a published context limit got a placeholder `context` of
256000 in its provider file (`config/models/providers/*.json`):
Claude Bridge, Muse Bridge, OpenCode Bridge and GPT-6 Sol. Compaction treats
this as the hard limit. Validate each value against the provider's real limit
(bridge harnesses may differ from the API) and correct the file; until then do
not raise compaction triggers or ceilings above it.
