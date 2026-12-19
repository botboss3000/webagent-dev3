---
status: roadmap
summary: Capacity work not started (2026-12-03) - more than two loops, maximum users on development, smaller images, worker as a release role, sidekick as a peak worker
---

# Capacity work not started (listed 2026-12-03)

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
