---
id: roadmap
title: Deferred work and design directions
when_to_use: Use before designing in tool policy, retry risk, file access, network egress, browser sessions, storage limits or plugin installation, to respect decided future directions.
default_mode: on_request
examples: what is planned for the egress proxy; is per-user browser limits designed; tool audit plans
keywords: roadmap, future, deferred, plan
minimum_access: registered
---

# Deferred work and design directions

Decided directions the owner has parked for later releases. They are not
authorization to build them during unrelated work; follow them when the user
picks one up.

## Tool retry-risk framework (2026-11-03)

- Repeat boundary: a repeat matches only within one run. After the v2 task
  progress ability is ported, consider grouping by task instead.
- Agent-written approval wording at the approval gate, beside the fixed
  `<tool>.tool.json` warning.
- Abilities page: show each tool's retry-risk level, agent hint and user warning.
- Tool audit UI: track repeat approvals/declines per tool to review risk levels.
- Policy change requests: a "Request policy change" button; requests appear in
  the tool audit with requester, note and an admin-set status. The change itself
  is an ordinary coding request editing `<tool>.tool.json`.
- Reset by citing a fix: let an agent clear the repeat guard by naming the fix.
- Intent check: a small model judges whether an unasked write matches what the
  user asked (user messages only count as authority) and returns allow, ask or
  deny; failure or timeout asks; per-tool opt-in. Settle model, latency budget
  and audit counting first.
- Tool audit: demote audited tools, typed rejections naming the cause, per-tool
  match keys and automatic outcome checks.

## Tool reach and file access (2026-11-06)

File tools and command sandboxes reach only the session workspace and checkout
source; commands connect over TCP only to 80/443, their preview ports and the
ephemeral range. Deferred:

- Egress proxy: an in-app HTTP(S) proxy allowing hosts from an installation list,
  the only place commands may connect; also covers UDP and raw sockets. Build it
  with computer access.
- Installation config file: one JSON file of allowed folders and hosts,
  defaulting to app self-editing scope; computer access never widens that.
- Computer access as its own ability: off by default, approvals on, never
  reaches the app's `state/`.
- `/proc` visibility: fix with a `hidepid` mount, not a sandbox block.
- Drop the old `/live-checkout` seed prefix once nothing stored uses it.
- Python sandbox connect rules cost about 75 ms per command; move to the Rust
  runner or batch the rules.

## Browser sessions (2026-11-08)

Browser folders are temporarily capped at 100 (`MAX_PRIVATE_SESSIONS`). Target:
configurable running browsers per app (5) and per user (4) in a described JSON
setting, a queue at either limit, and folders deleted with their chat session.
Measure real memory before production.

## Storage limits (2026-11-09)

Near a storage limit: a review-and-trim process across everything the user owns,
with user-approved deletions. Its own session.

## Installed plugin packages (2026-11-11)

Diagnostics, optimization and MCP packages live under the checkout (Git-ignored,
root-owned binaries). Before production, move installed packages and their data
to an installed-plugins location; until then leave them.

## Model context limits (2026-11-15)

Every model without a published context limit got a placeholder `context` of
256000 in its provider file (`config/models/providers/*.json`):
Claude Bridge, Muse Bridge, OpenCode Bridge and GPT-6 Sol. Compaction treats
this as the hard limit. Validate each value against the provider's real limit
(bridge harnesses may differ from the API) and correct the file; until then do
not raise compaction triggers or ceilings above it.

## Cheaper pickup of live ability file edits (2026-11-27)

Not built and not decided. Picking up checkout edits to ability JSON and Markdown
without a release costs an estimated 10-13 % of the agent loop's processor time
per run (11-27 profile): repeated skill-body hashing (`live_version`) and file
`stat`s on every step. It still lags: drift is rechecked every 5 s, and presence
takes about 3 s. A same-size rewrite that keeps the modification time is never
seen. A `core: true` tool skips the ability gate, so its checkout removal is not
refused at execution while the live-edit check rejects that edit.

- Preferred: redo the file work only when the abilities folder watcher's change
  count or the release path changes. With the watch off, read as today. Never
  cache schemas or permission decisions. Permissions, settings, agent
  assignments and module and MCP tools stay checked on every step.
  - Benefit: up to the estimated 10-13 % of loop processor time per run above.
  - Risk that stopped it: a missed change would run a step on stale guidance,
    such as old permission or approval wording, a withdrawn skill still shown or
    a new tool's skill missing. With the watch off, or after a same-size rewrite
    that keeps the modification time, nothing would notice.
- Alternative: pick up ability edits only at a release or plugin_deploy. It is
  simpler, but App Default profile saves would then need a publish to apply.
  - Benefit: the same saving, with no change detection to get wrong.
  - Risk that stopped it: edits saved in the app (App Default profile) would not
    apply until a publish, which changes what owners see after saving.
- Before building, add tests showing each of these is seen on the next step: an
  edit, a delete, a rename-over, a watcher failure or overflow, and a release
  switch.

## Loop processor: small gains not pursued (2026-11-28)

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
- **Count kept-copy hits and misses per key family** in the counted document cache. Plain reads
  grew from 0.011 to 0.038 processor-seconds per run between 200 and 400 users (measured); the
  cause is not known.
  - Benefit: it would show whether that growth is worth a change. No saving by itself.
  - Risk that stopped it: none to the app (counters only); it was not the next question.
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

## Database statements per model call: reductions not pursued (2026-11-28)

Measured on the test machine, one user, a statement trace of the loop process. One span is one
model call with its tool step.

Built on 11-28. A span went from 554 account-database, 234 agent-database and 124 `app.db`
statements and 199 decryptions to about 459, 139, 65 and 171. What was built:

- the shadow revision reads in fewer statements;
- one statement per counted-document miss;
- the run's tail delete only when needed;
- the mode revision without the agent's modes and Main Chat;
- deduplication settings without the mode;
- Main Chat state in one statement;
- `live_access` in one statement per database;
- one access read per check;
- no re-read of a run's stored input rows when its counter proves them;
- the notice delete only when a notice can exist.

The items below were weighed and not built. Savings are per span.

- **Merging the model step's back-to-back saves** (dispatch fields, workflow record and the
  pre-dispatch save).
  - Benefit: about -44 account statements (estimate from the measured save shape), about 1-2 % of
    loop processor time (estimate).
  - Risk that stopped it: a stopped, paused or rebuilt run must keep exactly what it records today
    (`dispatch_mode`, `context_controls`, `attempt`). That needs extra saves on four fence exits.
    Two differences cannot be removed:
    - when the run moved or was shut off at the fence, the dispatch fields would not be stored;
    - the run's revision counter and update time would differ, because there are fewer saves.
  - What would have to be true: fault-injection points inside the dispatch fence, so that
    crash-point tests can prove the state before and after the merged save. None exist today.
- **The dispatch fence's own repeated access reads** (the model grant, the candidate and the
  deduplication fingerprint each read the caller's access again).
  - Benefit: about -12 statements and -9 decryptions (estimate: three access reads), plus one model
    grant read (-2 and -2).
  - Risk that stopped it: one read at the last position would reorder the fence's decisions (stop
    before restart and so on), and the dispatch fences must stay unchanged.
- **Keeping an absent ability state** (and other absent counted documents) against its counter.
  - Benefit: -11 account statements (estimate; the absent ability state is read 11 times per span,
    measured).
  - Risk that stopped it: the ability state decides tool availability. Keeping even a
    counter-checked absence reuses an access input across steps. The step rules allow only
    unused results, or reads in the same snapshot. Decided "not now".
  - What would have to be true: an explicit rule allowing counter-checked reuse of availability
    inputs, as is already done for present documents.
- **Sampling or stopping the access-check shadow** (the revision vector read at every check).
  - Benefit: about -37 statements after the 11-28 merge (about -100 before it; measured groups).
  - Risk that stopped it: the shadow is the evidence for switching access checks to "decide once
    per step". With fewer samples, a writer that changes an access record without moving its
    revision could go unseen. Decided "no".
- **A shutoff counter** (read the `control` record only when a new trigger counter moved).
  - Benefit: -7 `app.db` statements and -7 decryptions (measured reads).
  - Risk that stopped it: the shutoff stops all work. Reusing it against a counter adds a revision
    write path, and a missed trigger would let work continue after a shutoff. Decided "no".
- **Previous usage from the run instead of `run_view`** (design T8).
  - Benefit: -9 account statements and -9 decryptions (measured reads).
  - Risk that stopped it: some runs have no `run_view` (legacy-migrated runs, possibly older ones),
    and a `run_view` holds the usage view of the release that wrote it. Reading the run instead
    would count those runs' usage differently. Giving exactly today's answer needs the very read
    it saves.
- **Operator rules the built items rely on:**
  - Restart the app after any database restore or manual SQLite edit. A save trusts a run's
    stored rows when its counter equals a copy the running process kept, so a file replaced
    under a running process is not noticed until a restart.
  - Detection of row damage is delayed. Damage to stored rows that does not move the counter
    (file damage, or a write with the counter trigger missing) is no longer refused at the next
    save of the running process. It is refused at the next read by a fresh process, which
    checks every row against the manifest.

## Access-check switch B5: counter comparison instead of full validation (parked 2026-12-02)

What it is: at each access check, compare the revision counters that cover the caller's access
records. If none moved since the previous check, reuse the previous answer; if any moved, run
the full validation as today. The check still runs every time; only the work behind an
unchanged answer is skipped.

State: shadow only since 11-25 (commit `e88bee6`). The shadow reads the counters at every check
and compares what the switch would have answered with the full validation. Disagreements so far:
0. Nothing is answered from the counters. Its cost today is about 12 statements per model call
(estimate).

User decision 12-02: keep the shadow running as a detector; revisit only with real multi-user
shadow data. A design to pause or sample the shadow under high load is proposed and not built.

- **Switching access checks to counter comparison** (design and evidence in
  `work/unified-plan/access-switch-r1.md`, sections 5.5a, 5.6 and 8, in the control project).
  - Benefit: an estimated 30-60 fewer statements and 20-40 fewer decryptions per model call, out
    of the 389 account, 139 agent and 67 `app.db` statements and 172 decryptions measured on
    11-28. That is an estimated 1-3 % of loop processor time, not measured. Most of the original
    saving was already taken by the 11-28 statement reductions (one access read per check).
  - Risk that stopped it: a write path that does not move its counter would leave a stale
    "allowed" answer, which today's full validation cannot have. The evidence is too thin with a
    single development user: the pass rule of 20 changed-with-effect checks per part is met only
    for `model_catalog`; the header, participant and platform parts were never exercised.
  - What would have to be true before any switch:
    - the test hook of section 5.6 exists, so every part can be exercised on purpose;
    - a three-position setting (shadow / compare / switched) exists;
    - at least 3 days in compare with 0 disagreements, on real multi-user traffic.
