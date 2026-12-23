---
status: planned
summary: Long runs read and save only the new part of a run (open 2026-12-03) - run record about 410 kB on 100-message chats; needs a design, changes the storage format
---

# Long runs: read only the new part of a run (open, 2026-12-03)

**Scheduled 2026-12-23** (roadmap build agreed with the user). Stage 0 first: counters, then measure. Later stages only through their gates.

**In progress (broker task long-chats-stage0).** Stage 0 counters (`run_input`, `run_*` kept-copy counters, the loop `steps.run_save` timings; `docs/capacity.md`, `docs/logging.md`). Final design with Review desk's comments: `work/night-designs/long-chats.md` in the control project (wins over the PR package). Next: a tester measurement, then the stage 1 gate (stop if manifest work is under about 10 % of step time).

**Review 2026-12-20 (session "Roadmapper").** A staged design now exists: `work/roadmap-prs/long-runs-incremental/PR.md` in the control project (per-item hashes and a chained total; stage 0 adds only counters, later stages are gated on tester levels).

No design yet; the user asked for one on 12-03. A run on a long chat keeps its whole input
history in one run record (about 410 kB in the tester's 100-message chats), and a step that
decodes or saves it handles all of it, even though only the tail is new. At 200 long-chat users
on the tester a run's start p90 was 22-36 s and a full chat read p90 about 7 s (12-03; reports
in `work/unified-plan/kept-copy-size/` and `allocator-measurement/`). The run-save releases of
12-02 and the run cursor removed some copies and reads but not the record's size.

- Benefit: step, save and read work on long chats would follow what is new, not the length of
  the history; the earlier study estimated long-run loop processor time towards 1.0-1.2
  processor-seconds from 2.94 (estimate, not measured).
- Risk that stopped it: it changes the storage format, and every reader of a run
  (deduplication, compaction, retained recall, dispatch, recovery, finishing) must be checked;
  recovery must still rebuild the exact input or fail closed.
