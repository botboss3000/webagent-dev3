---
status: deferred
summary: Access-check switch B5 (deferred 2026-12-23) - counter comparison instead of full validation; how the shadow works
---

# Access-check switch B5: counter comparison instead of full validation (parked 2026-12-02)

**Deferred 2026-12-23** (roadmap triage with the user). Postponed: the shadow keeps running as a detector and has found no disagreement, but the evidence comes from too few real users to drop full validation. What would bring it back: real multi-user shadow data with 0 disagreements, or access checks showing up as a measured share of loop time.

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

## How the shadow works (written 12-02 from the code at the shadow-sampling release)

The shadow never decides. At every check the full recomputation decides as before; beside it the
shadow asks what a counter comparison would have answered and counts the result.

**Revision counters per part** (`crates/modules/storage/src/revisions.rs`; every counter is moved by
SQLite triggers inside the writing statement, so no writer can forget it; a guard test refuses any
other writer of these tables or a `DROP TRIGGER rev_*`):

| Part | Counter or value read | Where | What moves it |
| --- | --- | --- | --- |
| accounts | caller's and owner's (`account_instance`, `auth_epoch`), owner id | `user_accounts`, `account_instance` in the accounts' own file, `agent_directory` in `app.db` | every account row write in `accounts/src/account_rows.rs` raises `auth_epoch` in the same statement (`update` of the record: status, tier, profile; `set_email`; `set_second_factor`; `start_widget_trial`); `account_instance` is replaced by triggers on every insert or id change of the account row, so a re-created account reads as new |
| agent | (`agent_instance`, `agent_epoch`) | agent database | triggers on `agents` (metadata: owner, levels, modes, abilities, permissions; status, model), `agent_memberships`, `agent_connections`, and the `main_chat` document |
| session_mode | `session_revisions.mode` | account database | triggers on `docs` keys `session_mode:<sid>` |
| session_abilities | `session_revisions.abilities` | account database | triggers on `docs` keys `session_ability_state:<sid>` |
| header | the session's status and agent, in plain values | account database `session_access`, kept beside `session_revisions.record` | re-read (one decryption) whenever `record` moved; `record` moves with every write of `session:<sid>` |
| participant | whether a `shared_participants` row exists for (session, caller) | `app.db` | plain row read, no counter |
| model_catalog | `plain_revisions` `model_catalog` | `app.db` | triggers on `docs` key `model_selection:catalog:v1` |
| platform | `plain_revisions` `platform_catalog` | `app.db` | triggers on `docs` keys `platform_catalog:v1` and `platform_credential:v1:*` |
| policy | digest of the access policy file | `config/access/policy.json` | any edit of the file |
| candidate | the run's `failover_state.candidate_index` | the run | failover to another model candidate (counts as moved, never as a disagreement) |

**The vector and where it is read.** `RevisionVector::read` (`engine/src/runtime/revision_shadow.rs`)
reads all parts: one statement on `app.db` and one for both accounts (`application_parts`), the session counters and header on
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
fence x1-3, P3), each then one statement on `app.db` (since the accounts are read on their own: two), one read transaction on the account database and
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
status or agent (archive, agent change) stops or cancels the
session's runs itself before any check sees the change. Participant: no writer was found that
removes the running caller's own participant row without stopping its run. Platform:
development has one platform catalog in ordinary use, and a publication there cannot be undone;
the tester has none, and a publication would leave the tester changed.

**Proposed test hook** (`access-switch-r1.md` section 5.6, not built): an engine feature
`shadow-test-hook`, compiled only into tests, adds a pause point at the start of each check's
recomputation; a root test pauses a scripted run there, writes the header or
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
