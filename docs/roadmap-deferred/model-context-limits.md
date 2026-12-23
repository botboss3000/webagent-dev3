---
status: deferred
summary: Muse Bridge context limits - muse-spark-1.3 and 1.2 keep the 256000 placeholder; deferred 2026-12-23 because nothing reports their limit and a probe would spend real Muse usage
---

# Model context limits: Muse Bridge (2026-11-15)

**Deferred 2026-12-23** (roadmap triage with the user). The other placeholder rows are done: Claude
Bridge was corrected on 2026-12-05 (commit `c0e674a4`), models whose bridge or catalog reports a limit
get it automatically since commit `7a3907a3` (a reported limit, then the models.dev catalog, then the
provider file; bridges keep a 10 % margin), and the ChatGPT subscription row `gpt-6-sol` was set to
272000 on 2026-12-23, the value the Codex bridge reported for the same model on the same account.

Three other rows still resolve to 256000 on purpose: `opencode/grok-build-0.1` and `opencode-go/hy3`
(256000 is the limit their sources report) and the test stub `loadtest-echo`.

What is left: `config/models/providers/muse_bridge.json` keeps `"context": 256000` for `muse-spark-1.3`
and `muse-spark-1.2` (230400 in use after the bridge margin).

- **Why deferred:** nothing reports a limit for these rows. Muse Bridge has no command-line client, so
  the bridge reports no model facts, and the models.dev `meta` entries are not among the catalogs the
  app reads. The only way to check a higher value is a probe with prompts near the limit, which spends
  real Muse usage.
- **What brings it back:** Muse reports a context limit (through the bridge or a catalog the app reads),
  or someone needs long Muse chats that compact too early at the placeholder.
- **When it comes back:** probe before raising: send prompts of about 50 % and 90 % of the proposed
  limit in fresh chats and raise the row only to the highest size that passed. Until then do not raise
  compaction triggers or ceilings above the placeholder.
