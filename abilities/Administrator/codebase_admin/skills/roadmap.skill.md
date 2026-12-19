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
  simpler, but Ability configuration page saves would then need a publish to apply.
  - Benefit: the same saving, with no change detection to get wrong.
  - Risk that stopped it: edits saved in the app (Ability configuration page) would not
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

### Released 12-02 from the run-save work on long chats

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
    revision could go unseen. Decided "no" on 11-28; on 12-02 sampling only under high load was
    built (see "How the shadow works" in the B5 entry below): measured -35.6 statements per model
    call while sampling.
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
0. Nothing is answered from the counters. Its cost is about 36 statements per model call (5.9 %,
measured 12-02 on the tester); under high load it compares only a sample of checks (12-02).

User decision 12-02: keep the shadow running as a detector; revisit only with real multi-user
shadow data. Under high load the shadow compares only a sample of checks and returns to every
check when load falls (built 12-02, commits `85492cf`, `4f759eb`, `79befa7`).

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

### How the shadow works (written 12-02 from the code at the shadow-sampling release)

The shadow never decides. At every check the full recomputation decides as before; beside it the
shadow asks what a counter comparison would have answered and counts the result.

**Revision counters per part** (`crates/modules/storage/src/revisions.rs`; every counter is moved by
SQLite triggers inside the writing statement, so no writer can forget it; a guard test refuses any
other writer of these tables or a `DROP TRIGGER rev_*`):

| Part | Counter or value read | Where | What moves it |
| --- | --- | --- | --- |
| accounts | caller's and owner's (`account_instance`, `auth_epoch`), owner id | `app.db` `user_accounts`, `account_instance`, `agent_directory` | every account row write in `accounts/src/account_rows.rs` raises `auth_epoch` in the same statement (`update` of the record: status, tier, profile; `set_email`; `set_second_factor`; `start_widget_trial`); `account_instance` is replaced by triggers on every insert or id change of the account row, so a re-created account reads as new |
| agent | (`agent_instance`, `agent_epoch`) | agent database | triggers on `agents` (metadata: owner, levels, modes, abilities, permissions; status, model), `agent_memberships`, `agent_connections`, and the `main_chat` document |
| session_mode | `session_revisions.mode` | account database | triggers on `docs` keys `session_mode:<sid>` |
| session_abilities | `session_revisions.abilities` | account database | triggers on `docs` keys `session_ability_state:<sid>` |
| header | the session's status, agent and participation, in plain values | account database `session_header`, kept beside `session_revisions.record` | re-read (one decryption) whenever `record` moved; `record` moves with every write of `session:<sid>` |
| participant | whether a `shared_participants` row exists for (session, caller) | `app.db` | plain row read, no counter |
| model_catalog | `plain_revisions` `model_catalog` | `app.db` | triggers on `docs` key `model_selection:catalog:v1` |
| platform | `plain_revisions` `platform_catalog` | `app.db` | triggers on `docs` keys `platform_catalog:v1` and `platform_credential:v1:*` |
| policy | digest of the access policy file | `config/access/policy.json` | any edit of the file |
| candidate | the run's `failover_state.candidate_index` | the run | failover to another model candidate (counts as moved, never as a disagreement) |

**The vector and where it is read.** `RevisionVector::read` (`engine/src/runtime/revision_shadow.rs`)
reads all parts: one statement on `app.db` (`application_parts`), the session counters and header on
the account database (a read transaction), the agent epoch on the agent database, and the policy
file's digest. It is read at the top of every run step (before that step's `CallContext`) and again
at each check (after the check's own reads), so a write in between always shows as a moved vector.

**Check kinds and their windows** (the window is the time between the step top and the check):

| Kind | Where | Window | Compares |
| --- | --- | --- | --- |
| fence | `run.rs` dispatch fence (1-3 times per dispatch pass) | step top to just before the model call: context preparation, a few hundred ms | model grant, mode revision, access digest |
| tool_check | `tools/dispatch.rs` `foreground_authorized` | milliseconds: the tool step's own step top to the tool's execution | grant (when reached), mode revision, access digest |
| tool_decision (P1) | `run.rs` when the model proposes a tool | milliseconds, in the tool step | mode revision, access digest |
| approved_dispatch (P2) | `run.rs` before an approved tool is dispatched (only when the access record was readable) | the resumed step's top to the dispatch | admission + model grant |
| model_return (P3) | `run.rs` after the model call returns | the whole model call | model grant only |

**Outcomes.** *Unchanged*: no part moved and the recomputed inputs equal the step's. *Changed
without effect*: a part moved, the recomputed inputs are still equal (the switch would only have
rebuilt). *Changed with effect*: a part moved and the inputs differ (the switch would have rebuilt
and found the change). *Disagreement*: no part moved but the inputs differ: a writer changed an
access record without moving its counter. Disagreements are logged with a content-free example.

**Counters route and tile.** `GET /api/v3/admin/system/revision-shadow`: per kind checks,
unchanged, changed, changed without effect, disagreements, the newest example, per part and per
caller class, `skipped_by_load`; `sampling.settings`, `sampling.step_top` and `sampling.loops[]`.
Stored in `app.db` tables `revision_shadow` and `revision_shadow_detail`. Dashboard tile "Access
revision check (shadow)" (`web/admin/pages/dashboard/advanced.js`).

**Cost per model call** (measured 12-02 on the tester, one user, 10 model calls; trace scripts in
`work/unified-plan/shadow-sampling/`): 9 vector reads per model call (step top, P1, tool check,
fence x1-3, P3), each one statement on `app.db`, one read transaction on the account database and
one statement on the agent database. Every check compared: 602.4 statements per model call (account
391.0, agent 146.4, `app.db` 65.0) and 173.0 decryptions; sampling forced on (1 in 10): 566.8 and
170.2. The shadow costs about **36 statements per model call (5.9 %)** and about 3 decryptions; a
steady idle loop runs no shadow statement.

**Sampling under load** (12-02, `engine/src/runtime/shadow_sampling.rs`). Setting `revision_shadow`
in `config/engine/loop-runtime.json`: `sampling` `under_load` (default) / `off` (compare every
check; set it while testing a new revision writer) / `always` (measurement only); `high_percent` 80,
`low_percent` 60, `hold_seconds` 60, `sample_every` 10; invalid values are refused by the save and
a broken file keeps its last good version.
- Gauge, per loop process: runs in flight against the loop's share of the server's run limit,
  `max_active_runs / loops` rounded up (the limit is server-wide). On at `high_percent`, off after
  `hold_seconds` continuously below `low_percent`. With one agent at the default per-agent cap
  (half the limit) the threshold is not reached, by intent: sampling is for a server near its
  run limit.
- While on, each kind compares one check in `sample_every`. A due check without a starting point
  marks its kind wanted; the next step tops read a starting point (at most 4 reads per mark, then
  the kind waits `sample_every - 1` more of its own checks), so a kind that never occurs, or a
  rare one, does not keep every step top reading.
- A step that builds no starting point drops the run's older baseline, so a compared check always
  uses its own step's starting point and a skipped check can never make a false disagreement.
- Only the shadow's reads and counts are skipped; every real check, fence and trigger runs.
- Evidence keeps coming while sampling is on: each kind still compares about 1 check in
  `sample_every`, so busy periods produce evidence at about a tenth of the rate; the tile's
  "skipped under load" count shows how much was not compared.
- Route fields `kinds.*.skipped_by_load`, `sampling.settings`, `sampling.step_top`,
  `sampling.loops[]` (on now, since, runs in flight, share, mode); tile rows "skipped under load",
  "Sampling mode", "Loop N sampling".
- Known property: when a rare kind occurs, its reads move the other kinds out of step, so they no
  longer share one read; in a model of one run (approved dispatch every 50 steps) step-top reads
  rose from 477 to 806 per 5000 steps, still about 84 % fewer than the 5000 without sampling,
  with each kind's compares unchanged (231-239).
- Tester pass at the default thresholds, 4 loops (12-02, release `79befa7`, 60 users holding runs
  8 s, per-agent cap raised to the run limit 10, share 3 per loop): all 4 loops switched on within
  24 s of the load and off 69-84 s after it ended (the 60 s hold); fence 29 compared / 184 skipped,
  model return 22 / 191; step tops 42 read / 171 skipped; disagreements 0.

**Pass rule and its state on 12-02** (at least 20 changed-with-effect checks per part, 0
disagreements; counts since R1 on development, read 12-02 7:41AM): model_catalog 24 (met), accounts
17, session_mode 8, session_abilities 5, policy 4, agent 2, header 0, participant 0, platform 0.
Disagreements: 0 in every kind. Callers seen: administrator and member (one guest check).

**Why three parts cannot be reached through the API.** Header: every writer of the session's
status, agent or participation (archive, participation off, agent change) stops or cancels the
session's runs itself before any check sees the change. Participant: no writer was found that
removes the running caller's own participant row without stopping its run. Platform:
development has one platform catalog in ordinary use, and a publication there cannot be undone;
the tester has none, and a publication would leave the tester changed.

**Proposed test hook** (`access-switch-r1.md` section 5.6, not built): an engine feature
`shadow-test-hook`, compiled only into tests, adds a pause point at the start of each check's
recomputation; a root test pauses a scripted run there, writes the header, participation or
participant row through a second store handle, and expects `Changed` with effect; a control with
the part's trigger dropped expects a counted `Disagreement`.

**Three-position setting** (needed before any switch): `shadow` (today) / `compare` (the
switch's answer is computed and compared, the full check still decides) / `switched` (an
unchanged vector answers without the full check). At least 3 days in `compare` with 0
disagreements on real multi-user traffic first.

**Undo.** R1: revert commit `e88bee6f` in a broker task; its tables and triggers can stay (they
write only themselves). Sampling: in one revert task, revert the sampling
commits (`85492cf`, `4f759eb`, `79befa7`) AND remove the `revision_shadow` section from
`config/engine/loop-runtime.json` with its 5 descriptors in
`config/configuration/settings/loop-runtime.settings.json` (an older release refuses unknown keys
in that file); its `revision_shadow_detail` rows (kinds `step_top`, `sampling`, dimension `load`)
can stay. To stop sampling without a release, set `sampling` to `off`.

**Evidence and scripts** (control project): `work/unified-plan/access-switch-r1.md` (R1 design,
journeys, pass rule), `work/access-switch/` (`gap-journeys.py`, `tally.py`, `test-agent.py`,
`tester-platform.py`, journey records), `work/access-r1/shadow-*.json` (counter snapshots),
`work/unified-plan/shadow-sampling.md` and `shadow-sampling/` (sampling design, review, traces),
`work/unified-plan/statement-reduction-s2.md` (statements per model call).

## Chat page: first open loads only the newest part (parked 2026-12-02)

What it is: a chat opened without the browser's saved copy asks the server for only the newest
messages (for example 60) with a cursor, and older parts load when the reader scrolls up; the
saved copy grows as pages arrive. Evidence: `work/unified-plan/long-chat-page-speed/report.md`
in the control project (item 4).

Measured 12-02 on development, 250-item chat, after the open reads only the session row first
(commit `41d70cd`): a cold open (no saved copy) reads the whole history once, 515.8 KB
uncompressed, 64.9-66.9 KB on the wire, 0.6-1.8 s; the newest message showed after 3.5-5.7 s on
desktop. A warm open (saved copy: at most 30 chats per browser, 7 days) already reads only new
messages plus the newest 50, 22.9 KB on the wire, and showed the newest message after 3.2-3.9 s.
A profile of the cursor read put message rows at 0.2 % of its API processor time; before commit
`aafbec7` the runs it carries cost about 63 %, after it about 30 % (20.4 + 9.7).

- Benefit: a cold open of a 250-item chat would read about 60 messages instead of 250 (estimate:
  about 50 KB less on the wire per cold open). Warm opens gain nothing.
- Risk that stopped it: the bytes saved are small next to the runs cost, and these parts of the
  page assume the whole chat is in memory (`web/` at `4d5bd8d`):
  - the saved reading position (`web/chat/core/transcript-window.js` `open()` finds the saved seq);
  - scroll-up loading, which draws older rows from memory and would have to ask the server;
  - the panel-answer filter (`web/chat/messages/messages.js` `setPanelAnswers`);
  - undo and fork from a message (message id and seq);
  - the saved copy in IndexedDB (`web/chat/core/conversation-cache.js`), the base of every
    cursor read on the next open;
  - Refresh message (`web/chat/session/session.js` reads a full snapshot to find one message).
  The task list, the More menu's run facts, copy and full view do not need older messages; there
  is no in-chat search, jump-to-message or whole-chat export in `web/` today.
- Files it would touch: `crates/modules/chat/host/api/sessions.rs`, `src/storage/mod.rs`
  (`chat_snapshot_*`), `web/chat/core/client.js`, `web/chat/core/conversation-cache.js`,
  `web/chat/core/transcript-window.js`.
- Released before parking it: the open reads the session row (`41d70cd`), the run-progress poll
  uses the cursor read (`4d5bd8d`), the run rows read the run view (`aafbec7`). Revisit if cold
  opens of long chats are still slow for users, or when the tester long-chat level
  (`loop-cpu-profile.md` section 21 in the control project) shows the full read as the limit.

## Chat snapshot: send only the runs that changed (released 2026-12-02)

Released 12-02 as commit `474efeab`, after being parked earlier that day. Every
`GET /sessions/{id}` answer carries a `run_cursor`; a cursor read that sends it back as
`runs_after` gets only the runs written since, plus the ids of the 100 newest runs, and the page
merges them. Measured on development on a 100-run chat: 62 % less API processor time per idle
read (about 52 to 19.5 ms), and the run data per idle read fell from 140.9 KB to 4.0 KB.

Still open:

- **One-time backfill of old runs.** Runs saved before the run-view releases (up to `aafbec7`,
  which added who may decide an approval to the run view) still take the full path: the whole
  run record is read for them until they are saved again.
  - Benefit: old long chats would get the same cheaper reads as new ones (not measured).
  - Risk that stopped it: a backfill rewrites stored run views of existing chats once, for a gain
    only on old chats that are still read; the measured gains came without it.

## Kept-copy cache size (measured 12-03, no change)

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

## API memory: allocator (2026-12-03)

The API was killed at its 2 GiB limit during a long-chat level on 12-02.

Released:

- `abbc0b23` (M0): the storage settings file can be saved from the app.
- `39489e80` (M1): per-process memory and allocator counters on the Capacity page, an
  administrator action that gives free allocator memory back to the system, the
  `process.allocator` setting (`arena_max`, `trim_threshold_bytes`; both 0, which changes
  nothing) and an administrator alert when a container's program memory stays at 80 % of its
  limit.

Measured on the tester at `39489e80`: after a long 200-user level the API held 1,304 MB of
program memory with only about 104 MB in use; the rest was free memory the allocator kept, and
the release action took it to 427 MB. Start-up showed the same (702 MB to 177 MB). Evidence:
`work/unified-plan/allocator-measurement/report.md` in the control project.

In progress:

- **Automatic release of kept free memory (M1b).** The API and each loop give free memory back
  by themselves above a threshold. Ships switched off; it needs its own tester measurement
  (release pause, read times, memory).

Still to build:

- **A bound for the compression dictionaries (M2).** The loaded dictionaries are never removed:
  about 251 KiB each, at most 46 MiB for the tester's 185 (803 accounts), growing with accounts.
  Planned: a byte budget that drops the least recently used and reloads it at next use.
  - Benefit: the one memory structure found with no bound that grows with accounts gets one.
  - Risk: a dropped dictionary costs a reload and unseal at its next use, and one still in use
    must never be dropped.

Not adopted or not pursued:

- **Allocator pool limit (`arena_max`).** Left at 0.
  - Benefit: memory after the level fell from 1,304 MB to 934-1,190 MB (settings 8, 4 and 2).
  - Risk that stopped it: reads that users see got slower: cursor read p90 went from 1.68 s to
    2.33-4.74 s, and API processor time per run rose 14-27 %. One level per setting.
- **SQLite process-wide soft heap limit.**
  - Benefit: a hard target for the memory SQLite's page caches use.
  - Risk that stopped it: it adds allocation accounting to every SQLite allocation, unmeasured.
- **A smaller SQLite page cache per connection** (dropped 12-03).
  - Benefit: a lower worst case if many account connections are open and warm.
  - Risk that stopped it: measured live memory is only about 104 MB, and a smaller cache means
    more page reads on long chats.
- **One real-byte budget for all JSON caches.**
  - Benefit: honest memory numbers; at most about 100 MB at the time of the design.
  - Risk that stopped it: it touches counter-checked kept copies, which sit close to access
    checks, for little gain.

## Long runs: read only the new part of a run (open, 2026-12-03)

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

## Capacity work not started (listed 2026-12-03)

- **More than two loops.** Development runs two (`54139540`, `d99f3f5`, `eb8a5ae`).
  - Benefit: more users before runs start late; on the tester 4 loops passed 400 users and 6
    loops 500 with short chats (release `0d6a558`).
  - Waits for: clean maximum levels and the user's go. At 6 loops the 12-thread test machine
    itself was the limit.
- **Maximum users on development.**
  - Benefit: a measured maximum of concurrent chat users on the real server, to plan capacity
    and billing around.
  - Waits for: a quiet window named by the user.
- **D6: smaller images** (separate app, tools and browser images). Inactive broker parts are in
  `78fd8dd`.
  - Benefit: smaller, separately scanned images; the API image was 5.65 GB on 11-24 against an
    estimated 0.7-1.0 GB for an app image.
  - Waits for: blocked; the optimization plugin must run through the worker before the API image
    can shrink.
- **D7: the worker as a release role** in deploy and rollback.
  - Benefit: the worker is deployed and rolled back with a release like the other roles.
  - Waits for: D6, and the worker having run as a follower.
- **The sidekick as a worker machine at peak.**
  - Benefit: capacity beyond what the main server holds, used only after that is reached.
  - Waits for: a validated maximum on one server, the worker set-up and a sidekick hardened like
    the main server.

## Android app: own the edge swipes (2026-12-03)

On a phone, swiping in from the left edge opens the sidebar, and from the right edge opens the
chat or, in the chat, the session shelf (`web/components/edge-swipe.js`, zone in
`config/web/rubber-band.json` `edge_swipe`). In a browser the page claims the swipe and turns
off Chrome's swipe-back (`overscroll-behavior-x: none`), but Android's own system back gesture
and iOS's edge swipe can still take it first; a web page cannot override either.

- **Direction:** the Android app wrapper (APK) asks Android for the left and right edges with
  `View.setSystemGestureExclusionRects` over the app's content, so edge swipes reach the page.
  Android limits this to about 200 dp of height per edge; use it where the swipes matter (the
  middle of the screen) and keep back working everywhere else, plus the app's own back button.
- **iOS:** no web or wrapper override is planned; Safari's edge back stays.
- **Waits for:** the APK work.

## Guest limits: parked follow-ups (2026-12-14)

From the guest-limits design (`docs/guest-accounts.md`, `docs/person-limits.md`). None is built.

- **Archive expired guest data instead of deleting it.** The retention pass (`docs/guest-accounts.md`,
  "Retention") deletes an expired guest's chats and folder for good.
  - Options: heavy compression, a secondary server, remote storage, or the owner's own storage or
    an export they download.
  - Waits for: the user choosing where archives live and who may read them.
- **Account scope: per agent or per owner, with explicit linking.** Accounts are app-wide, so one
  sign-up links a person across unrelated websites that happen to use the app.
  - Direction: accounts belong to an agent or an owner; linking two is an explicit act by the person.
  - Waits for: a decision on how upgrade-in-place ("Sign-up upgrades the guest in place") behaves
    per scope.
- **Waiting-line position for the `agent_users_at_once` queue.** Show a visitor in the line "3rd in
  queue, your run will start soon", counting down as the line moves.
  - Waits for: the queue exposing each waiter's position cheaply to the chat and the widget.
- **Refine what counts as an active agent user.** Widget-trigger auto-runs can count visitors who
  never typed a message against `agent_users_at_once`.
  - Direction: count only a visitor who sent a message, not one whose page event started a run.
  - Waits for: the widget-trigger design (`work/widget-triggers/design.md`) settling which runs
    are visitor-started.
- **Cloudflare client-proof header.** Public visitors currently all arrive as address `0.0.0.0`
  because `x-webagent-client-proof` is not added at the edge, so the per-address guest caps
  (`guests_per_address_per_day`) are shared app-wide on the public origin.
  - Direction: add the header in a Cloudflare rule for `dev.webagent.live` (and production later),
    then prove one visitor's address reaches the admission step.
  - Waits for: the Cloudflare change; the app side already reads the header.
- **Explicit new-guest default for administrators' agents.** `shared_default` has no tier ceiling,
  so its new-guest cap is the agent's own setting, or else the built-in fallback
  `request_limits.default_guests_per_agent_per_day` (500). The design did not set a per-agent figure
  for administrators, so the 500 is implicit and not in the shipped policy file.
  - Direction: set an explicit default for administrators' agents in the shipped policy file, so the
    cap does not depend on the fallback. Lean 300 (the figure raised in review), but the number is
    unconfirmed in the design docs.
  - Waits for: the user choosing the number (300 or 500); the app-wide `app_guests_per_day` (500)
    stays as the separate cap across all administrators' agents.
- **Operator visibility of guest counts on Member access.** The counts (cap and its source, guests
  admitted in 24 hours, retention) are sent when `rights.can_manage` is true (`crates/modules/agents/host/api.rs`),
  and `can_manage` is true for every active operator (`crates/modules/access/src/repository.rs`). So
  operators see them, not only the owner, although `docs/person-limits.md` says "managers".
  - Direction: owner-only. The cap's plan ceiling and the owner's own number are the owner's account
    data, and an operator needs only the busy message. Operators keep the agent's own settings and
    Access policy; the counts move to the owner and administrators.
  - Waits for: the user confirming owner-only. Until then the code and doc stay as they are.

## Run lookup and caching: parked gaps (2026-12-18)

Left by the run-lookup/caching work (GitHub PR #3, commit `c5b315ed3`). None is built.

- **Global active-runs window can miss a live run.** Tool approval lookup by approval id
  (`tool_approval.rs`, `src/api/user.rs`, `src/api/embed.rs`), global shutoff, crash recovery,
  the background orphan check and admin/status views still read the global `active_runs` window
  of the 200 oldest unfinished runs. An account with more than 200 stale stopped or paused runs
  can hide a live run from them.
  - Options: index runs by approval id, or expire/close stale stopped runs.
- **Stamped UI files cached as immutable.** Browsers that cached stamped UI files as immutable
  before live UI editing was switched on keep them until the next stamp change.
- **Resume busy guard without a session.** Resume's busy guard uses the run's `session_id`; a run
  with no `session_id` now checks nothing.
