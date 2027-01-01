---
status: living (update it in the release that switches a broker feature on or off, or removes it)
summary: Broker features that are built but switched off, only recording, or on without proven benefit - what each was meant to do, what was measured with job IDs, why it fell short, its cost, and what another trial needs
covers: build-service/scheduler-defaults.json, build-service/config.py, config/system/build-audit.json
---

# Switched-off build features

The values are the defaults in `build-service/scheduler-defaults.json`. An installation can override them;
`buildctl settings` shows the ones in use. The measurements are from 2026-12-21 unless another date is given. An 8-character code is a job ID; its record is
`build-jobs/<job ID>.json` on the server. Files under `work/` are in the control project on the T480. "Not measured"
means no job record or note holds a number. "Receipts" are the 6,722 job records from 10-18 to 12-21.

| Feature | Setting | Default | Verdict |
|---|---|---|---|
| [Fast releases](#fast-releases) | `fast_lane.mode` | `off` | New, trial not started |
| [Early release work beside a check](#early-release-work-beside-a-check) | `early_release_work: on` | `off` | Slower in its one trial |
| [Early release work for the next release](#early-release-work-for-the-next-release) | `early_release_work: stacked` | `off` | Missed the pass bar twice |
| [Merge wait](#merge-wait) | `merge_wait_seconds` | `0` | Never tried |
| [Sleep when idle](#sleep-when-idle) | `idle_sleep_minutes` | `0` (records only) | Records first, see its next step |
| [Test-skip recording](#test-skip-recording) | `test_skip_shadow` | `false` | Two releases recorded, too few |
| [Automatic settling of uncertain releases](#automatic-settling-of-uncertain-releases) | `uncertain_auto_resolve` | `observe` (records only) | Nothing recorded yet |
| [Refusing unrecorded checkout edits](#refusing-unrecorded-checkout-edits) | `authorship_gate` | `report` (lists only) | Ready to decide |
| [Trimming old broker records](#trimming-old-broker-records) | `retention_days` | `0` | Never run |
| [Build auditors](#build-auditors) | roles in `config/system/build-audit.json` | Blocking (Build Auditor), Broker Steward assigned | On, no longer a switched-off feature |
| [Broker observe mode](#broker-observe-mode) | `mode` | `observe` | Replaced by `enforce`, removal decided |
| [Old batching](#old-batching) | none; runs only in `mode: observe` | does not run in `enforce` | Replaced, removal decided |
| [Compile ahead](#compile-ahead) | `sidekick.compile_ahead` | `off` | Tried switched on, no benefit yet |
| [Ahead-of-time check of merged releases](#ahead-of-time-check-of-merged-releases) | `merge_precheck` | `false` | Tried switched on, no benefit yet |

All settings are under `scheduler` unless a file is named.

## Fast releases

`scheduler.fast_lane.mode` is `off`. Meant to bring a development release from order to live in under 5 minutes: the app's
own code is built without optimisation, its images start before the tests end, and the release waits for its audit before it
takes a build slot. It goes live once the most important tests and most others passed; the rest finish while it is live, and
a failure brings the version before back. How it works: `build-service/README.md` "Fast releases".

- **Measured 2026-12-31** (server, warm folder, one changed line): such a build took 98 s, and 141 s when 49 packages also had to be
  built. The optimised build of the 23 releases before had a median of 359 s, often with more changed packages.
- **Audits, 4 days to 2027-01-01**: a median of 2.8 minutes from the auditor's start to its verdict, 7.7 minutes at the 90th percentile.
- **One whole fast release**, 2027-01-01 (job `9622d3bc`, cold folder, every test before going live): 554 s from start to live.
  The compile took 251 s, the images 85 s and the tests 313 s.
- **The app until the next full build**, same day: the conversation list answered in 543-607 ms against 322-349 ms, a single
  conversation in 65-103 ms against 43-61 ms; other pages changed less.
- **Not measured**: a release that goes live before its last tests (`gate_seconds`), and how often such a one is taken back.
- **Another trial needs**: those, from a few ordinary releases with `mode` set to `always`.

## Early release work beside a check

| | |
|---|---|
| Setting | `scheduler.early_release_work`, value `on`; default `off` |
| Intent | Compile and test the release while its own check still runs. Expected from sending to live: 700 s down to 500-560 s, small changes 550 s down to 400-480 s (`work/broker-monitoring/design-early-release-work.md`) |
| Measured | One trial, 12-21: 868 s from sending to live, against about 550 s without it. Check `f1a9834c` 601 s (199 s in the earlier check `8b5c5657`), early job `d2d013f4` 229 s, release `ea410210` 254 s. The release used the early compile and tests and waited 0 s. Verdict: slower |
| Why it fell short | The early job took the sidekick, so the check compiled three parts on the server one after another (176 s, `work/broker-monitoring/speed-plan-2026-12-20.md`). A false alarm in the check-folder audit then made it compile again (fixed in `d1b31826`). The reusing release hashed its test folder 102 times, twice: 73.8 s (fixed in `f5ad14ac`) |
| Cost when on | A second full compile and test run per check, wasted when the check fails; the check loses the sidekick |
| Worth another trial if | The check and the early job no longer need the sidekick at the same time |
| Waits for a user decision | No. The user decided on 12-21: stays installed, switched off |

## Early release work for the next release

| | |
|---|---|
| Setting | `scheduler.early_release_work`, value `stacked`; default `off`. Tried on 12-21 from 19:57:49 to 20:23:44 |
| Intent | Compile and test the next queued release while the release in front finishes. Expected start to live: about 200 s in the better case, 285 s in the median case (`work/broker-monitoring/design-early-release-stage2.md`) |
| Pass bar, set before the trial | Second release at least 60 s under the median of comparable releases, after taking off the 73 s that belong to the hashing fix. Front release live at most 160 s after its tests and last image |
| Measured, pair 1 | Front `6109b0a5`: 123 s, pass. Second `2ca384f8` with early job `54fb8983`: 337 s against 415 s, 78 s faster, **5 s** after taking off 73: fail |
| Measured, pair 2 | Front `84668964`: 117 s, pass. Second `f9e5d11a` with early job `5a42d91d`: 320 s against 415 s, 95 s faster, **22 s** after taking off 73: fail |
| The 415 s | Median of the three past releases with the nearest compile times: `a86b04eb` 348 s, `85589bd5` 415 s, `8e983a8d` 585 s. Against all eight past releases with a top-level change (median 534 s) pair 2 would pass; five of those compiled for 206-241 s, about twice as long |
| Why it fell short | The second release waited 118 and 119 s for its early job. It then needed 50 and 47 s to check and copy the kept build inside the busy broker. The early compiles took 118 and 112 s because the top-level package really recompiled |
| Cost when on | Compile ahead and the ahead-of-time check start nothing. The early job is wasted when the front release fails or another release goes first. In the trial: no failed release, no counted memory pressure, at least 19.9 GB free |
| Cost when on: other checks | A check that starts while the early job holds the sidekick runs its parts on the server. Not measured in this trial. In the trial beside a check, `f1a9834c` took 601 s against 199 s, partly from a defect fixed since (`d1b31826`) |
| Cost when on: build slot | The release waits for its early job while it holds the build slot: 118 and 119 s measured, at most `scheduler.early_release_wait_seconds` (300) |
| Cost when on: broker lock | Two more threads ask for the broker lock every 2 s: one while a Rust release runs, one while an early job runs. Their effect on how long the lock is held: not measured |
| Worth another trial if | Checking and copying the kept build stays short. Since `5944be2b` it runs in its own process: 3.6 and 7.3 s in two timings outside a release, not yet measured in one. With about 7 s there, the estimate is 48 and 62 s: one of two pairs would pass |
| Waits for a user decision | No. The user decided on 12-21: stays installed, switched off |

All trial numbers: `work/broker-monitoring/early-release-stage2-trial.md`. How it works:
`build-service/README.md` "Early release work".

## Merge wait

| | |
|---|---|
| Setting | `scheduler.merge_wait_seconds`, default `0`; the suggested value is 300 |
| Intent | Hold a release briefly when another task's check, sent with release-when-passed, is about to end, so both build once. Expected from three days of history: about one case a day, 24 minutes saved against 8 minutes of waiting (`work/broker-monitoring/speed-plan-2026-12-20.md`) |
| Measured | Not measured. No receipt has a `merge_wait` record |
| Why it is off | Released switched off (`af11bd29`). The forecast used builds that took much longer than today's 6-7 minutes, so the saving is now smaller; how much is not measured |
| Cost when on | A release can wait up to 300 s for a check that then fails |
| Worth a trial if | Merged builds become common. `coordination/merge-stats.json` counts two so far: compile group `1148968f` failed and cost 2 extra builds, test group `a4e01782` completed |
| Waits for a user decision | Yes: switch on or remove (`docs/roadmap/build-speed-next.md`, item 10) |

## Sleep when idle

| | |
|---|---|
| Setting | `scheduler.idle_sleep_minutes`, default `0` (records only); the agreed value is 15. `scheduler.idle_wake_minutes`, default `60` |
| Intent | Free the broker's memory (about 2.5 GB after its own memory reductions) while there is nothing to build |
| Measured | Not yet: `coordination/idle-sleep.json` counts the minutes it could have slept |
| Cost when on | The first request after a sleep waits for the broker to start |
| Next step | Read a day of that count, then set it to 15. How it works: `build-service/README.md` "Sleep when idle" |

## Test-skip recording

| | |
|---|---|
| Setting | `scheduler.test_skip_shadow`, default `false`; the file `coordination/test-skip-shadow.json` can also switch it, for all tasks or for one |
| Intent | Record which test programs could be skipped because no file they read has changed. It skips nothing itself. No expected number was written down |
| Measured | Two releases on 12-20, 180 test programs run. `aba506b0`: 1 of 88 could have been skipped, 0 s. `77d1586a`: 73 of 92, 14.4 s. Wrong skips: 0 |
| Why it fell short | Two releases are too few to trust skipping, and the possible saving was 14.4 s. The tests now run on the sidekick beside the compile, so shorter tests do not shorten a release while the compile takes longer |
| Cost when on | About 0.5 µs per recorded file access (`build-service/README.md`); the effect on a whole test run is not measured |
| Worth another trial if | The tests become the slowest step again |
| Waits for a user decision | Only real skipping would. Recording was approved on 12-20 |

## Automatic settling of uncertain releases

| | |
|---|---|
| Setting | `scheduler.uncertain_auto_resolve`, default `observe`; the acting values are `on` and `on_conflict_adopt` |
| Intent | When a release ends uncertain and holds the queue, prove whether it is live and settle it without an operator. No expected number was written down |
| Measured | Nothing to judge. No receipt has an `uncertain_auto` record since it was installed on 12-20 (`293d76f9`) |
| Why it only records | It has not yet made a decision that could be compared with an operator's |
| Cost when acting | A wrong decision would accept or discard a release by mistake. It acts only when a second fresh check proves the same decision |
| Worth switching on if | Several recorded decisions match what the operator did |
| Waits for a user decision | Yes, before it may act |

## Refusing unrecorded checkout edits

| | |
|---|---|
| Setting | `scheduler.authorship_gate`, default `report`; the refusing value is `enforce` |
| Intent | Refuse a release while the checkout holds edits nobody recorded. Plan: report for a week, then enforce |
| Measured | Of 1,061 preflights saved on the T480 (`work/*/preflight.json`), 4 listed an unrecorded edit, all the same file: `web/pages/sessions/js/sessions-page.js`. Preflights of in-app tasks: not counted |
| Why it only reports | The week has passed; nobody has switched it. No reason is recorded |
| Cost when enforcing | A release stops until the edit is recorded with `buildctl authorship-adopt`. Those 4 preflights would have stopped |
| Worth switching on if | It can be now; the evidence shows few stops |
| Waits for a user decision | Yes |

## Trimming old broker records

| | |
|---|---|
| Setting | `scheduler.retention_days`, default `0` (keep everything); otherwise 7-365 |
| Intent | Delete old records of finished tasks. A count on 12-20 for 14 days with an earlier draft's rules: 144,111 of 196,008 request files (500 of 584 MB) and 171,440 of 234,994 ownership rows (`work/broker-monitoring/cleanup-notes.md`) |
| Measured | The shipped version (`e3adbab5`) has not run on the live records. Any effect on broker speed: not measured |
| Why it is off | Released switched off; it deletes records |
| Cost when on | One run a day outside the broker lock. Deleted records come back only from its backup, kept 14 days. The database file does not shrink by itself |
| Worth switching on if | A fresh dry run (`build-service/README.md` "Broker record retention") shows acceptable counts |
| Waits for a user decision | Yes |

## Build auditors

| | |
|---|---|
| Setting | `config/system/build-audit.json`: the Build Auditor runs as Blocking (`prebuild` set, `report` empty), and the Broker Steward is assigned. The separate docs auditor was removed on 12-26: in 10 releases it reported one small fault, while the pre-build auditor checked the same pages before the release. Releases of local operators (Claude Code, Codex, OpenCode) are audited too |
| Intent | An agent judges each release before it goes live; only one that went live without a verdict is judged afterwards. Four fixed rules (path, permission code, test coverage, change size) were recorded beside it to see whether they could replace part of that judgement. No expected number was written down |
| Measured, fixed rules | 197 audits (`coordination/audit.sqlite`, table `shadow_controls`), last on 12-18. Coverage rule: flagged all 197, agreed with the auditor in 49. Change-size and permission rules: flagged none, agreed in 148. Path rule: flagged 30, of which the auditor also flagged 11 |
| Measured, auditors | Time added to a build and faults found: not measured here |
| Why it was off | Switched off by a settings edit on 12-18 (`012308cb`); the reason is not recorded. The user had it switched on again on 12-23, after `dfb4776e` and `9ef690fa` made it cover local operators |
| Why the fixed rules fell short | Three of the four rules gave the same answer every time, so they could not tell good changes from bad. The coverage rule also flags a missing report |
| Cost when on | A release waits for the pre-build auditor, and each audit uses an agent run |
| Fixed rules worth another trial if | They receive real coverage, change size and change text |
| Waits for a user decision | No |

Details: `docs/build-audit.md` "Unassigned stages" and `docs/build-audit/records.md` "Shadow deterministic controls".

## Broker observe mode

| | |
|---|---|
| Setting | `scheduler.mode`, default `observe`; a working installation sets `enforce` |
| Intent | A first stage for introducing ownership and memory rules: calculate them without applying them. No expected number was written down |
| Measured | Not measured. All 602 current task records use the isolated workflow (`coordination/items.json`) |
| Why it is off | `enforce` replaced it. Several settings need `enforce`, for example in-memory packaging and the package cache |
| Cost when on | Edits are no longer protected by ownership, and `config.py` refuses the settings that need `enforce` |
| Worth another trial if | Not foreseen |
| Waits for a user decision | No. The user decided on 12-23 to remove it (`docs/roadmap/build-speed-next.md`, item 12); about 65 places in the code |

## Old batching

| | |
|---|---|
| Setting | No setting of its own. The code in `Broker._start_next` runs only with `scheduler.mode` `observe` |
| Intent | Build up to 8 queued releases of the same user and workspace together. No expected number was written down |
| Measured | Not measured. No receipt has `batch_members` or `batch_parent` |
| Why it is off | Merged releases (`scheduler.merge_queued_releases`) replaced it |
| Cost when on | Only possible together with observe mode, with the costs listed there |
| Worth another trial if | Not foreseen |
| Waits for a user decision | No. It goes together with observe mode (`docs/roadmap/build-speed-next.md`, item 12) |

## On, but no benefit yet

### Compile ahead

| | |
|---|---|
| Setting | `scheduler.sidekick.compile_ahead`, default `off`; switched on 12-21 09:34. `observe` only compares |
| Intent | Compile the next queued release on the sidekick while the current one finishes. Expected: one full compile saved, about 100-230 s (`work/broker-monitoring/compile-ahead-payoff.md`) |
| Measured | 15 releases on 12-21 looked for a finished compile and none used one. Of 4 ahead jobs, one finished (`1da17544`, 376 s) and its result did not match; `4fedc77e` and `26dc90fc` lacked dependencies; `143e51b9` met a conflict in `Cargo.toml`. Comparisons made with `observe`: 0 |
| Why it falls short | Usually no release was running in front. In the first ten releases: 6 had none, 2 lacked dependencies, 1 had the conflict, 1 did not match |
| Cost while on | Sidekick time; it gives way to a release's tests |
| Worth keeping if | Two Rust releases often queue back to back. Rule in `docs/roadmap-deferred/build-speed-not-pursued.md` (item 0): remove it if 10 more such releases use none |
| Waits for a user decision | No, until that count is reached |

### Ahead-of-time check of merged releases

| | |
|---|---|
| Setting | `scheduler.merge_precheck`, default `false`; switched on 12-21 06:43 |
| Intent | Test the next release or merged set before its turn, on the sidekick or, while that is off, on the server (`scheduler.merge_precheck_here`), so a failure shows early. Its design expected it to often not finish in time (`work/broker-monitoring/design-merge-precheck.md`) |
| Measured | 5 runs, none applied. `c023ca26` passed after 602 s, but the set had changed. `ce2589e8` was cancelled after 265 s. `1abb796f`, `2f6f9bcc` and `9d4cd866` gave no verdict |
| Why it falls short | It runs only in the last minutes of the release in front, and any change to the queue makes its result useless |
| Cost while on | Sidekick or server time; a starting build cancels it |
| Worth keeping if | Merged builds become common and fail often enough for an early warning to matter |
| Waits for a user decision | No |

## Tried, with no switch in the broker

- **Parallel compiler front end** (`-Zthreads=6`). Intent: shorten the single-threaded part of the top-level compile. One try
  on the sidekick ran out of memory (16 GB, beside another test job); the one step that finished took 66 s against 93 s
  (`work/broker-monitoring/root-compile-profile.md`). Total compile time and the speed of the built app: not measured. It
  needs an unstable compiler flag, so another trial waits for a user decision.
- **Both images built at once.** Expected 20-70 s. Undone after the errors in `7fb55d77`, `7d35b1ea`, `a1f7a2a9`, `f156476b` and
  `5a16e190` (`docs/roadmap/build-speed-next.md`, item 2).

## Checked and not listed

Off by default, for an installation to switch on, with their own sections in `build-service/README.md`: merged releases, shared build
files in merges, kept check folders, the warm release folder, the memory pressure factor, the worker container, the package
cache, in-memory packaging, live memory growth of a compile, the sidekick and concurrent page preparation. Empty limits such as `container_capacity.*.cpu_cap`
mean "no limit", and a `0` under `steward` means "at once"; neither is a switched-off feature.
