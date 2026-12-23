---
status: not pursued
summary: Loop processor small gains (2026-11-28) - measured and not pursued; includes what was released 12-02 from the run-save work
---

# Loop processor: small gains not pursued (2026-11-28)

**Not pursued 2026-12-23** (roadmap triage with the user). Rejected: the gains left are small; what paid off shipped 12-02. What would bring it back: a new loop processor profile showing one of these as a large share.

Not built and not decided. On 11-27 and 11-28 the agent loop's processor time per run was
measured on the test machine: 4 loops, a 10 s model, about 4.8 model calls and 4 tool calls
per run. Copying the tool-schema list once per tool name was fixed then, and a run's loop cost
fell from 2.4 to 1.0 processor-seconds at 200 users. The items below were measured or estimated
and parked as small. Shares are of one loop's processor samples unless stated.

- **Scheduler visits only accounts with work.** Estimate 4-7 %, at most 8.6-10.9 % (measured
  ceiling: the pass outside run steps plus the account scan). Moderate risk.
  - Today a pass reopens every account with a run in progress on each wake.
  - Instead, visit the accounts named by wake hints, accounts with refused claims when a slot
    frees, deadline accounts and accounts holding an admitted but unclaimed run, plus a full
    sweep at least every 10 s.
  - Before any build, also cover:
    - a run whose loop process died (lease expired) is taken over by another loop through the
      sweep, tested;
    - resume, recovery retry or accept, and an answered approval each emit a hint or are named
      sweep-only;
    - no ordinary route depends on the 10 s sweep, since the pass rule is start p90 under 5 s.
  - Invariants: claims, fences and fair order unchanged. A missed hint is a late start, never a
    lost or duplicated run.
  - Benefit: the estimate above (4-7 %, at most 8.6-10.9 %).
  - Risk that stopped it: a run in an account no hint names would wait for the 10 s sweep (a
    late start), and a dead loop's run would be taken over only by that sweep.
- **Tool steps run the shared step top.** About 2 % of a run (estimate), about 1 % of it thrown
  away: a tool step reads the model call's access context and probably repeats the model grant
  check and catalog reload, but only uses the access and workflow policy.
  - Invariants: every model dispatch still validates tool availability and assembles its
    schemas in that step; the per-tool decision at execution stays fresh; dispatch fences
    unchanged; nothing kept across steps.
  - Benefit: about 1 % of a run (estimate).
  - Risk that stopped it: a tool step that skips a read it still needs would act on an older
    access answer; each skipped read must be shown to be unused by that step.
- **Reusing ability text or source digests across steps** (the original fixes 3 and 4): not
  built. Whole-digest reuse could let a changed source dispatch without a pause.
  - Only reuse within one call was built: one live-version computation per source check.
  - The fail-closed conditions for anything more are in "Cheaper pickup of live ability file
    edits (2026-11-27)" above; that entry is the place to decide it.
  - Benefit: part of that entry's estimated 10-13 %.
  - Risk that stopped it: a changed source could be dispatched without the pause that a
    rejected or changed source must cause.
- **Smaller copies and hashes, each under about 5 % at 200-400 users (measured shares):**
  - scheduler queue copies: about 4-5 % of samples, including the run-queue map drain;
  - kept-run copies (return the kept run shared instead of copied, weigh it by its stored byte
    length): 1.6-3.6 %;
  - save hashing of input items: 0.2-0.6 %;
  - the planned statement reductions (main-chat reads once per step, step values for
    non-decisions, steering without the write lock): under 0.5 % (estimate), because statements
    and decrypts are not where the processor time goes. Several statement reductions were
    built on 11-28; see "Database statements per model call" below.
  - Benefit: each under about 5 % (the measured shares above).
  - Risk that stopped it: sharing a kept run instead of copying it lets any caller that changes
    the run in place change the kept copy too, so every caller would need checking; the rest
    were too small to be worth a release each.
- **Count kept-copy hits and misses: released 12-02** (commit `90e0ff57`). The Capacity answer
  now counts each process's kept-copy hits, misses and evictions (not split by key family), and
  the budget is a setting (`kept_copies.budget_bytes`, default unchanged at 4 MiB). What they
  showed is in "Kept-copy cache size (measured 12-03, no change)" below. Why plain reads grew
  between 200 and 400 users is still not known.
- **Open, not yet a gain: each step costs more at high load.** At 4 loops a run costs about 1.46x
  more processor time at 400 users than at 200 (measured).
  - Model calls per run, step preparations per run, refused claims, restarts and database
    evictions are unchanged or zero (measured with the loop step counters).
  - The hardware explains about 5-12 % (instructions per processor-second, measured).
  - The rest is about 1.3x more instructions per run, in user and kernel code alike: kernel
    share about 24 % at both levels, so it is not file access.
  - Next: count per-step walks over process-wide state, or profile a build with frame pointers.
  - Benefit: unknown until the cause is found.
  - Risk that stopped it: no cause is known; a change without one would be a guess.
- **Measurement improvements:**
  - run the load generator on a separate machine (at 6 loops the 12-thread test machine itself
    was the limit);
  - keep per-run records (step and save events) before the generator deletes its test chats;
  - save the loop logs before a restore recreates the loop container.
  - Benefit: valid figures at loads the 12-thread test machine cannot reach today.
  - Risk that stopped it: none to the app; each needs test-machine time or a second machine.

## Released 12-02 from the run-save work on long chats

On a long chat, saving and copying the whole run record was the loop's main cost (tester
profile, 12-02). Nothing stored changed.

- `9f223136`: the claim keeps what it wrote, so the first read after it decodes nothing; fewer
  whole-run copies per save; only changed input items are hashed again (design items A1-A3).
- `1fea0625`: deduplication takes the input instead of copying it (half of item A5; copying its
  projection only once was not built); retained recall checks old runs without a deep copy (A6).
- `98219935`: a step reuses its own run copy when a fresh counter read and an equal kept copy
  prove it current (A4). Counters `runs_reused` / `runs_reread`; in one long 200-user level on
  the tester (release `39489e80`) the 4 loops reused 216-244 times each and re-read 0 times.
- Loop processor time in that level was 2.74 processor-seconds per run, against 3.08 and 3.37 in
  an earlier pair on release `474efeab`. That is one level, so the gain is not yet proven; a
  repeated tester pair was agreed 12-03.
