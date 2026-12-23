---
status: not pursued
summary: Build speed items 0 (compile ahead during a release-when-passed check) and 5 (top-level package shape), not pursued 2026-12-23
---

# Build speed: items not pursued

**Not pursued 2026-12-23** (roadmap triage with the user). Split out of `docs/roadmap/build-speed-next.md`, which keeps
the numbering. What would bring them back: for 0, back-to-back releases adopting compile-ahead and a pressure trial
showing the shared threads cost the check less than the compile saves; for 5, a new root compile profile.

0. **Compile ahead during a release-when-passed check (largest remaining gain).** Compile ahead was not used in any of
   the last 11 releases (remove the feature if 10 more back-to-back releases adopt none): `_ahead_tick` only targets a queued release behind a running one. A check submitted with
   `then_release` announces a release of known inputs 3 to 4 minutes before its optimized compile (102 to 206 s)
   starts. Accept such a running check as the ahead target when the slot is free (base: current release; cancel
   when the check fails or the checkout moves). About 40 to 60 lines and 2 tests. Risk: the check and the ahead
   compile share 12 threads, so the check gets slower, and the compile is wasted when the check fails; root
   compile peak memory 5.3 GB, two at once not measured. Setting, off by default, with a pressure trial.
5. **Top-level package shape: closed.** Emptying a whole area saved 7.6 s of 181 s; a storage boundary 8.5 s.
   Do not reopen without a new measurement (`work/broker-monitoring/root-compile-profile.md` on the T480).
