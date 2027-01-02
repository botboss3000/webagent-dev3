---
status: living
summary: Boot supervisor contract and sandbox
covers: build-service/boot_host.py, build-service/reconfigure.py, crates/boot-contracts/src/*, crates/boot-service/src/*, crates/boot-supervisor/src/*, src/boot_host_main.rs, crates/modules/engine/src/sandbox.rs, tests/test_boot_supervisor.py
---

# Event-driven boot supervision
The status console is a client outside this checkout. Container lifecycle and
Docker health events remain independent of presentation. Docker restart policies
handle process exits; the host handles startup and bounded unhealthy recovery.

The version-1 boot.plan contract contains at most 32 metadata-only service positions.
webagent-boot-supervisor implements selection/deadlines; webagent-boot-service uses
the reusable confined pipe wrapper. The stable linked build calls that library
directly through --boot-plan before application state initialization. Neither
implementation receives container names, credentials, persistence paths or grants.

Host adapters own desired state, manual/uncertain pauses, crash limits, observations,
container generation fencing and all Docker effects. Idle healthy plans have no
timer. Component withdrawal retains pending state and pauses its effects; restored
availability rechecks current observations and resumes only eligible desired work.
No linked fallback occurs in live mode. Compatible updates use registered engine
publication after actual host adoption; shared contracts/host changes are coordinated.

The fixed webagent-boot-host launcher is a host authority executable, not a
replaceable implementation. It reuses src/engine/sandbox.rs to install Landlock,
seccomp, descriptor and memory limits before implementation exec. The daemon
drops UID/groups, clears the environment and verifies the launcher's protected
receipt. A whole process-group drain retires both launcher and service. The
launcher is installed only from the attested artifact of a successful coordinated
release; compatible policy publication leaves it unchanged.

The protected boot_host.py daemon subscribes to Docker container/health transitions
and inotify publication/control/job events. It performs no host/public network probes.
Only the API and loop containers (`api_container`, `loop_container`) are controlled; existing production
supervision remains outside this conversion. Desired/manual/uncertain state is saved
before effects. A changed container identity/start generation aborts the effect.
The planner's artifact is read once, without following a link; those checked bytes are what its root-owned copy
holds, and a damaged copy is written again from them (#479).
Three recoveries per hour trigger a manual guard; sustained healthy recovery clears
attempts after one 120-second deadline. Docker transport faults use a 30-second retry.
Automatic recovery and manual Start/Stop/Restart are fenced only by the effects lease below
(an unfinished job does not hold recovery back). While any job is running the unhealthy grace before a restart is
180 s instead of 45 s (an unreadable job receipt counts as running), so a server slowed by compiling is not
restarted in a loop; three recoveries per hour still trigger the manual guard. `adoption.json` records
`recovery` (on, waiting for a named deploy, guarded, paused, off, with a reason) and the Builds page's Host
access popup shows it as the Boot recovery card (host helper `list` reply `boot`, administrators only). `tests/test_boot_supervisor.py`
`LeaseHoldersTests` lists every build-service call that stops, starts, renames, removes, kills or updates a
container, so a new one cannot bypass the lease unreviewed. Lifecycle reconfigure
(`reconfigure.py apply`) holds the lease for its whole container swap and rollback too. The broker holds the lease from
deploy admission through its health checks; a refused manual action names the deploying job. A protected
effects.lock lease also serializes host recovery/manual actions with broker catalog
switches and container deployment/rollback, closing the admission race. Host adapters
are installed as reviewed immutable broker modules; their permissions and root run
authority remain outside independently replaceable implementation packages.

## Who stopped, started or restarted a container
The boot host logs each such change as one JSON line in `boot-supervisor/actions.jsonl` (readable by root and the operator
account's group; at 4 MB it becomes `actions.jsonl.1`, replacing the older one) and in its journal:
`journalctl -u webagent-boot-<instance> | grep "container action"`. Times are UTC. `kind` is one of:

- `control`: a Start, Stop or Restart sent to the boot host, with its `result` (`done`, `refused: ...`, `failed: ...`).
  `from` names the program that sent it, the programs that started it, its terminal, the address of its remote login and
  its systemd unit, for example "app.py on the server's own screen (tty1)".
- `recovery`: the boot host's own start or restart, with the state (`was`) that led to it.
- `docker`: Docker's events (kill, oom, die, stop, start, restart, destroy) for the API, loop, worker and browser
  containers, whoever caused them. `command` names the docker command behind it in the same way, and `lock_held_by` who held
  the effects lock, such as the broker during a release. Docker does not say who asked, so `command` is null for a
  program that talks to Docker's socket itself, and for a change nobody ordered, such as a crash.

Only program names are kept, never their other arguments. A Stop's time and origin are also kept with the desired state and
shown as the reason on the Boot recovery card. A stop keeps automatic recovery off only until the container runs again:
a release or a docker command that starts it also switches recovery back on, logged as `recovery` `switched on` (#1090). `command` is also null for a docker command that ended at once and for `docker
run` or compose. The address is known for Tailscale SSH logins only.

A `docker` line `watching` marks each time the boot host starts to follow Docker's events, `not watching` each time it loses
them. After a loss it asks Docker for the changes in between, as far back as Docker still has them. `happened` is Docker's own
time of a change, `at` the time its line was written. A change read more than 5 seconds late has no `command` and no
`lock_held_by`, because what runs by then says nothing about who did it. Changes while the boot host itself was not running are not logged. A failed write to the log never stops the action.

The console only shows status and sends Start, Stop and Restart. Host startup, Docker-native exit recovery
and bounded health recovery go on without it.
Broker log writes do not wake a healthy host. A fault that the effects lease keeps from being repaired is kept
and tried again. The receipts of the first live adoption are in
`docs/engine-modularization/boot-idle-completion-evidence-2026-10.md`.

Index: docs/index.md — generated at release from this file's front matter; set status or summary at the top instead.
