---
status: planned
summary: Core-file limit 0 set on the containers themselves (parked 2026-12-20, broker change)
---

# Containers: core-file limit 0 at container level (parked 2026-12-20)

**Scheduled 2026-12-23** (roadmap build agreed with the user). Grouped with the other small broker fixes.

Since broker task `memory-nodump` every role of the v3 executable sets its own core-file limit to
0 as the first statement of `main` (soft and hard, inherited by everything it starts), and the
API, the loops and the engine services are non-dumpable (`docs/security-spec.md` DATA-10). Two
processes in the containers are outside that: `tini`, which is process 1 of every container and
is not our code, and anything started with `docker exec` (for example the loop health check).
The containers are created by the broker (`build-service/host.py`) without a `--ulimit` option,
so those processes keep the host's unlimited core limit.

- Benefit: one container setting (`--ulimit core=0` on the API, loop, worker and browser
  containers) covers `tini`, `docker exec` processes and any program started outside `main`,
  even if a future role forgets to call `keep_memory_out_of_dumps`.
- Risk that stopped it: it is a broker change (`module:broker`, one session at a time, a broker
  install and a container re-creation for every container), and the host's crash handler is a
  pipe (apport), for which the kernel does not apply the core limit itself; the non-dumpable flag
  already stops the dumps that matter. Little gain for a broker install now.
