---
status: living (update it when the quick build is tried again, switched on or removed)
summary: The quick build for development releases - how it works, its trials and measurements of 2027-01-01, its gaps, why it is off, and what makes releases faster instead
covers: tests/test_fast_lane.py, tests/test_fast_lane_ahead.py
---

# Quick builds for development releases

A quick build compiles the app's own code without optimisation. It was made to bring a development release from start to
live in under 5 minutes. It works, but it does not reach that, and it makes pages slower. It stays installed and switched off
(user decision, 2027-01-01). Two parts of the work help every release and are on: going live before the last
tests, and using the sidekick again as soon as it answers.

The rules and the code are in `build-service/README.md`: "Fast releases", "Live before the last tests" and
"Broker sidekick". An 8-character code below is a job ID. All measurements are from 2027-01-01 unless another date is given.

## What was built

| Part | State | Setting |
|---|---|---|
| Quick build of the app's own code | Off | `fast_lane.mode`: `off`, `auto` (only while the broker is backed up) or `always` |
| Waiting for the audit without a build slot, so another release can build meanwhile | Only with a quick build | `fast_lane.audit_first` |
| Live before the last tests, and back to the version before when one fails | On for ordinary releases | `fast_lane.full_ahead`, `gate_seconds`, `always_tests` |
| Sidekick back as soon as it answers | On | `sidekick.return_probe_seconds` |

Every value is live: `buildctl settings --set fast_lane.mode=always`. To remove the quick build for good, take out
`release_mode` `light`; the other parts do not depend on it.

These releases always wait for every test and are never built quickly: shared build files, the broker, high-risk files,
changes of the database layout, checkout rebuilds. Of 176 releases in the four days before, 76 (43%) would have qualified; 51
changed a high-risk file, 30 a shared build file, 6 the broker, and 13 were merged builds.

## The trials

| Release | Start to live | What happened |
|---|---|---|
| `9622d3bc` | 554 s | First quick release; waited for every test |
| `d195d7bb` | about 21 min | The sidekick lost its Wi-Fi, and the tests ran again after a limit on threads was hit (since raised) |
| `d60c6c14` | 707 s | Live before its last tests, confirmed 34 s later; 5,077 tests passed |
| `ebd3043b` | 19.7 min | The sidekick was paused, so build and tests shared the server; waited for all 5,107 tests |

Where the 707 s of `d60c6c14` went: preparation 62 s, quick compile 281 s (210 s of it the top-level program), images ready
after 492 s, waiting for tests 130 s, last checks and the switch 82 s. Most of those 130 s were the documentation tests. They
now run last and no release waits for them before it goes live; no quick release has run since that change.

## Quick against optimised

| | Quick | Optimised |
|---|---|---|
| Whole compile | 251-281 s with the sidekick | 222-548 s |
| Top-level program alone | 165-230 s | 181-289 s, once 410 s |
| Conversation list | 636 ms (543-607 ms in the first trial) | 322-349 ms |
| One conversation | 88-100 ms | 43-61 ms |

- **Why it is hardly faster.** About 145 s of the top-level compile runs on one thread whatever the optimisation (profile of
  12-20). In `d60c6c14` it used 380 s of processor time in 210 s.
- **A misleading first number.** A test on 2026-12-31 gave 98 s. It rebuilt nearly the same source; real changes take 251 s and more.
- **The slower pages stay** until the next full release, because nothing makes an optimised build by itself
  (`docs/roadmap/full-release-when-quiet.md`).

## What decides the time of a release

Seventeen optimised releases on the same day:

| | Start to live |
|---|---|
| With the sidekick (9) | 625-1,274 s, median 829 s |
| Without it (4) | 1,174-2,046 s |
| Time between finished images and the last test | 37-766 s, usually 2-3 min; on 12-31 about 5-6 min |

In 6 of the 17 the sidekick was paused or lost. It costs about 9 minutes each time. Two causes were found:

- **A short loss of the Wi-Fi** paused it for 30 minutes, although it answered again within a minute. The pause now ends when it answers.
- **Another job taking it** was counted as a fault of the sidekick: check `26a941ec` gave way to check `0d20a644`, the
  sidekick was paused, and release `e9b84021` took 34 minutes. That is no longer counted.

On the sidekick the test programs take 171-279 s, the documentation tests about 130 s and the top-level program's own tests 325-498 s.

**Expected, not yet measured:** with both changes an ordinary release should usually take 10 to 12 minutes from start to live.

## Rehearsal: a late test fails

Release `84eb434a` carried a test made to fail after six minutes. It was never part of the source.

| Time | What happened |
|---|---|
| 0:00 | Build started |
| 8:37 | Live, with its tests still running; the app did not answer for about 25 s |
| 12:54 | The test failed, and the broker began to bring the version before back |
| 13:37 | That version answered again, after about 40 s without an answer |

The source and its history never held the test. One part went wrong: the tool worker container stayed stopped, so tools
failed for over two minutes until it was started by hand (issue 1054). The broker now brings it back with the rest; that
part is tested, but not yet seen in a real release.

## Gaps

- **Under 5 minutes is out of reach** with either build while the top-level program compiles for 165 s or more on mostly one thread.
  The way there is a much smaller top-level program.
- No full release follows a quick one by itself.
- A quick release that goes live with the documentation tests last has not been measured.
- How often a release that went live early is taken back is not known: so far only the rehearsal below was.
- Without the sidekick a release may go live early too, as long as its tests can be followed on the server. How much that
  saves is not measured: `ebd3043b`, the one trial without it, waited for every test.
- The sidekick is on Wi-Fi. A loss during a test run still costs that run; only the time after it is saved.

## Another trial makes sense when

- the top-level program compiles in well under 100 s, or
- many small releases wait in the queue and slower pages are acceptable for that time.

Switch `fast_lane.mode` to `always`, compare at least five releases that used the sidekick with optimised ones of the same
day, and measure the conversation list before and after.
