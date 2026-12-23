---
status: planned
summary: Build speed work left after the 2026-12-21 broker speed project, ranked by measured effect; scheduled 2026-12-23 (lock holds first)
---

# Build speed: what is left

**Scheduled 2026-12-23** (roadmap build agreed with the user). Order: the broker lock holds 6, 7 and 8 come first of
the broker work, because they make sessions wait on each other. Then measure 1, 3, 8a, 9, 10 and 11 before changing
them; 2 and 4 are trials (4 only as a trial; the user decides whether to use it); then the removals in 12. Items 0
and 5 are not pursued (`docs/roadmap-deferred/build-speed-not-pursued.md`).

State on 2026-12-21: a full Rust release takes 6 to 7 minutes (14.4 at the start of the day; 5.8 for a module-crate
change). The optimized compile is 102 to 206 s, the two image builds about 70 s with the voice layer reused, container swap and health checks about 55 s. The Rust
tests run on the sidekick beside the compile and are not on the critical path.

## Releases

1. **Image hand-over to Docker.** In the API image's "exporting to oci image format" step, the part after
   "exporting layers" (presumed to be the `--load` hand-over) took about 84 s in 85589bd5 (voice layer rebuilt)
   and 28.6 s in a86b04eb (voice layer reused); measure what it is before changing anything.
2. **Both image builds at once** (saves about 20-70 s; the loop image takes 18-72 s). Tried and undone: both builds
   read the lazily loaded voice context through one BuildKit session and the first to finish cut the other's read
   (jobs 7fb55d77, 7d35b1ea, a1f7a2a9, f156476b, 5a16e190, "unsupported offset"). Needs a per-build session or a
   daemon-local voice image, a setting that is off by default, and a trial measuring packager memory and host
   pressure during two exports.
3. **BuildKit space limit.** The packager keeps 8.59 GB (`package_cache_max_bytes`); its volume held 9.53 GB, and
   6 of 14 releases rebuilt the unchanged 821 MB voice layer after eviction. Check hits after the 12-21 layer
   reorder (b1330529) before changing the limit.
4. **Compiler parallel front end** for the top-level package (about 180 s on under 4 of 12 threads). Needs an
   unstable compiler flag: trial with a runtime speed comparison of the binary, user decision.

## Broker lock holds above 2 s

6. **Checkout-drift report at admission, 10.8 s.** `_start_next -> _sync_job -> _sync_report ->
   release.checkout_drift -> release.entries` parses an archive under the lock. Compute before the lock keyed by
   release id and checkout digest, re-check the digest under the lock, fail closed: a stale report could admit a
   release over a checkout change it should have paused on.
7. **Candidate extraction at admission, 8.7 s.** Extract to a temporary folder before the lock, verify the digest
   and rename under it; sweep leftovers; the extracted tree must be bound to the admitted digest.
8. **Work-items file save, about 2 s.** `items.json` (8.3 MB) is rewritten and synced under the lock at 43 call
   sites. Serialize under the lock, write and sync outside, ordered per file, reply after the sync. Keep both
   syncs (11-02 power-loss empty files); needs a power-loss test.

## Checks

8a. **Warm check overhead.** With kept check folders on (2 since 12-21), a check with nothing changed still takes
    95 to 122 s and one root-file change 150 s (cold 223 s), while the bare warm test build measured 2 s unchanged
    and 97 s with one root file changed. Profile where the other 90 s go (dependency step, compile:live, audit,
    source hashing, container starts).

## Queue

9. **Same-file merges.** Two queued releases merge only when they touch different files; `Cargo.toml` and
   `Cargo.lock` count too unless `scheduler.merge_shared_build_files` is on (off by default). Rule to add: merge when both edits apply cleanly on top of each other.
10. **Merge wait** (`merge_wait_seconds`, 0): switch on or remove after a week of merge counts.
11. **Live compile on the sidekick first:** wait briefly for it instead of falling back to the server.

## Removals

12. Remove observe mode and the old batching code (user decision 12-23). Keep the watch-only check of uncertain
    releases.
