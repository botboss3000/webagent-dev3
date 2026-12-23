---
status: planned
summary: Model context limits (parked 2026-11-15) - placeholder 256k limits to check against each provider
---

# Model context limits (2026-11-15)

**Scheduled 2026-12-23** (roadmap build agreed with the user). Leftovers only: the two Muse rows and gpt-6-sol. Probe each provider before raising a limit.

**Review 2026-12-20 (session "Roadmapper").** Claude Bridge was corrected on 2026-12-05 (commit `c0e674a4`, 950000). About 30 placeholder rows remain, mostly in `opencode_bridge.json`, also in `muse_bridge.json`, `grok_bridge.json`, `openai_subscription.json` and `loadtest.json`. Package with a per-model table and the probe procedure: `work/roadmap-prs/model-context-limits/` in the control project.

Every model without a published context limit got a placeholder `context` of
256000 in its provider file (`config/models/providers/*.json`):
Claude Bridge, Muse Bridge, OpenCode Bridge and GPT-6 Sol. Compaction treats
this as the hard limit. Validate each value against the provider's real limit
(bridge harnesses may differ from the API) and correct the file; until then do
not raise compaction triggers or ceilings above it.
