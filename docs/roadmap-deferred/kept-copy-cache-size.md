---
status: not pursued
summary: Kept-copy cache size (measured 2026-12-03, no change)
---

# Kept-copy cache size (measured 12-03, no change)

**Not pursued 2026-12-23** (roadmap triage with the user). Rejected: measured, no change needed. What would bring it back: a measurement showing the cache size as a limit.

The cache of decoded records has one budget per process (`kept_copies.budget_bytes`, 4 MiB).
Measured on the tester (release `474efeab`, 20,000 long-chat runs built, levels of 200 users):
at 4 MiB it thrashes (97-98 % of API inserts and 74-76 % of loop inserts evict another record).
At 16 MiB and at the 64 MiB maximum, runs per minute, start time and processor time per run
stayed within the spread of two identical 4 MiB levels. At 64 MiB the loop container's peak
memory was about 2.1 GB higher (4,502 MB against about 2,430 MB) and the API's about
280-400 MB higher. Decided: keep 4 MiB. Evidence: `work/unified-plan/kept-copy-size/report.md`
in the control project; counters released in `90e0ff57`.

- **A larger budget.**
  - Benefit: far fewer evictions at 64 MiB (API 10 %, loops 16 %) and more loop hits (93 %
    against 83 %).
  - Risk that stopped it: about 2.1 GB more loop memory and a larger API while its memory was
    the open problem, for no measurable gain.
  - Revisit: after a long-run storage change (see "Long runs: read only the new part of a run").
