---
status: planned
summary: Long runs read and save only the new part of a run (open 2026-12-03) - stage 0 counters shipped; the 12-23 tester level built no further stage (the gate waits are burst queueing, saves are a third of the hold); next candidate fewer saves per step
---

# Long runs: read only the new part of a run (open, 2026-12-03)

**Scheduled 2026-12-23** (roadmap build agreed with the user). Stage 0 first: counters, then measure. Later stages only through their gates.

**Stage 0 shipped 2026-12-23** (commit b2ee69fb): the `run_input` and kept-copy counters and the loop `steps.run_save` timings (`docs/capacity.md`, `docs/logging.md`).

**Tester level L0, 2026-12-23: stages 1-4 not built.** Release 0343e20f on the sidekick test copy, 4 loops, 200 users on
fresh 100-run chats, one level: 412 runs completed, 44 runs a minute, start p90 1.2 s. The loop gate is one per loop
process and exclusive (`scheduler.step_parallelism` 1). Runs move in bursts that reach the loop container's 5-core
limit, so the run steps waited 5,229 s at the four step sites (about 330 ms each, 12.7 s per run) against 536 s held.
Saves take a third of that hold: 31 saves per run (about 6 per model call, 14.4 ms each), of which the row work is
16 % and the record unseal 4 %; the rest is the save's one transaction, which the counters do not split.
- Stages 1-2 (record v2): G1 is met on paper (save plus unseal is 20.6 % of loop processor time), but that is wall
  time over the whole transaction; what stages 1-2 remove is about 3-5 % of the hold. Not worth the risk in the save
  path.
- Stage 3 (tail read): skipped. Its counter does not count on this path (run-key hits, misses and stale stayed 0
  while the loops did 58,818 full reads); fix that counter only together with another change to that code.
- Stage 4 (claim without re-sealing): G4 is met (claim write 14.3 s against 12.3 s of wait at the claim site), but the
  claim site is 0.2 % of all gate waits. Not worth it at this load.
- A higher `step_parallelism` does not help on that box: the bursts are processor-bound (as the 12-22 load test found).

**Next candidate: fewer saves per step.** Back-to-back saves inside one held step could become one; about 2 instead of
6 per model call would take roughly a fifth off the waits. Each save is also a fence and a recovery point, so it needs
its own design. Sizing it first needs a counter split of the save (transaction wait, record write, commit) and one
more tester level, which needs the user's go-ahead.

**Copy savings** (`long-runs-save-copy.md`, `engine-dedup-prepare-clone.md`): L0 has no counter for them. From the
record sizes they are at most a few percent of the hold (one whole-run copy per save inside the 14.4 ms, one input
copy per model call); they stay parked.

Data and analysis: `work/roadmap-build/long-chats-l0/` in the control project (`gates-L0a.md`, `gate-waits-L0a.md`).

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
