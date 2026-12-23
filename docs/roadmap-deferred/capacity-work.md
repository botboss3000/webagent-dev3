---
status: deferred
summary: Capacity work (deferred 2026-12-23) - more loops, a higher run ceiling, maximum users, per-role images, sidekick as a peak worker; with the 12-23 design conclusions
---

# Capacity work not started (listed 2026-12-03)

**Deferred 2026-12-23** (roadmap triage with the user). Postponed: these need live capacity settings, which the user decides, and tester measurements first. The 12-23 designs' conclusions are summarized at the end. What would bring it back: the user choosing a loop count, run ceiling or image split after the tester measurements below.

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

## Conclusions of the 12-23 designs (design only, nothing built)

**More loops and the maximum users.**
- Development runs 2 loops with no processor cap; one loop uses about one thread. The real limit on development is the
  run ceiling of 10 (`scheduler.max_active_runs`), not the loop count.
- Tester: 35 / 62 / 98 runs a minute at 1 / 2 / 4 loops with 20 users (near-linear). An earlier lack of gain came from
  the tester's own 5-core cap on its loop container.
- Recommended, in steps: 4 loops, no processor cap, run ceiling 10 -> 20 -> 32. Before passing 20 runs, give the loop
  heartbeat its own database connection: above about 20 runs the fixed 4-connection administrator/agent pool starved
  the heartbeat on 11-21 and restarted the loop.
- Measure on the tester only: a ladder of 50 to 600 users, two passes, chats deleted between levels, sidekick lane off,
  plus one level with a realistic 3-8 s model delay per call. Stop rules: start p90 over 10 s steady or 20 s in the
  rush, errors over 0.5 %, any loop restart, panic, "database locked", connection-wait timeout, unfinished or duplicate
  run, or a leaked run slot.
- User decisions: loop count, run ceiling, a loop processor cap or none, and the start-time p90 to claim a user count.

**Smaller images (D6/D7).**
- The API, worker and browser containers all run one 5.74 GB image; the loop has its own 696 MB image.
- Recommended: one shared base stage with the users, groups, python3 and tini, and a final stage per role: the API
  with the binary and the voice and model files; the worker with the binary and the programs tool calls run; the
  browser with Chromium only; the loop unchanged. The bge-small model and ONNX Runtime stay in the API and loop images.
  No extra Rust compile.
- Needed first: release records with an image per role (today fixed to api and loop), cleanup of the new images, the
  baked-source identity check for each new image, and a worker program list derived from the worker's real command
  calls, failing the image build when one is missing.
- Order: broker records and cleanup, then the browser image, then the worker image with a rollback drill, then trim
  the API image. Measure each image's size and build time instead of estimating.
- User decisions: keep the debug tools (valgrind, heaptrack, perf) in a development-only image or drop them; whether
  the worker must still compile Rust; per-role images or a trim first; the disk budget for rollback images.
