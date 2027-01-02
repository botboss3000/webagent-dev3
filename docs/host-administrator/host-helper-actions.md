---
title: "3. Host helper actions (host_admin tool)"
status: living (cite security-spec IDs)
summary: "3. Host helper actions (host_admin tool), a part of Host administrator specification"
index: false
covers: build-service/host_helper.py, build-service/host_files.py, build-service/lifecycle.py, build-service/install.py
---

# 3. Host helper actions (`host_admin` tool)

Part of [Host administrator specification](../host-administrator.md).

Agents call `host_admin` with `status` (runs at once), `request` (files a host action for
approval), `check` (reads one request) or `cancel` (stops an approved install that has not started). Every change runs only after a recorded decision or
inside a live allow window (HOSTACT-1).

A local operator session can withdraw its own `broker_install` until it stops other work: `buildctl host withdraw REQUEST_ID --task TASK --session SESSION`
(#407). `buildctl` then asks the broker to drop the release order recorded for that request and, when
the task has no other approved or running install, the tree's place in the install queue; if the broker refuses it says so
and exits 1, and the same command may be repeated. SESSION is the id given to `host request --session`; a request without one cannot be withdrawn this way. The
helper takes this only from the operator account, for an install asked for over SSH with the same task and
session, and refuses anything pending, draining or finished, and helper updates. One that has not started (it waits behind
another install, or its trial told it to wait) ends at once. One that runs but has drained nothing is marked
(`withdrawn_by`) and ends at its next look: within seconds while it waits for a gap, which also lifts its hold on new
checks and releases (#714), otherwise when its trial ends. A withdrawal excludes a start and the beginning of a drain
through `transition.lock`, so exactly one wins. All local sessions use one operator account: matching task and session
prevents mistakes, it does not prove which session calls.

| Action | Root-equivalent | Undo | Notes |
| --- | --- | --- | --- |
| `host_status` | no (read) | — | uptime, disk, listed units and containers |
| `file_write` | yes | exact (`host_revert`) | only `/etc/webagent/*`; boot/disk paths need the passphrase and no window; the card shows the current content only when the mode bits let every account read the file and its folders and no ACL is set (otherwise its size, owner and mode, and the new content); a link anywhere on the path is refused with a message naming it, never written through |
| `host_revert` | yes | exact | undoes one finished `file_write`, `broker_install`, `boot_launcher_update` or `supervisor_update`, once. The card of a `broker_install` revert says when the restored release lacks the staged install (no `STAGED_INSTALL = 1` in its `lifecycle.py`): installs then run only from trees that carry it. A `supervisor_update` revert puts back the helper (and host file service) that update kept, runs in its own transient unit like the update, and puts the newer helper back when the restored one is silent for 30 s (Night S) |
| `unit_restart` | no | best effort | only units in the host profile |
| `container_restart` | no | best effort | only containers in the host profile. Waits its turn for the boot host's effects lock (`boot-supervisor/effects.lock`, held by releases replacing containers, `reconfigure.py apply` and boot recovery) up to `restart_lock_seconds` (120), restarts while holding it, and lets go on every exit; still held then, it refuses naming the running deploy and leaves the container untouched. Without a boot host (no effects.lock, no ui.sock) it restarts directly |
| `packages_upgrade` | yes | best effort | `apt-get update` + `upgrade -y`; saves `dpkg-query` package list first |
| `broker_install` | yes | exact | supervised: tries the new broker, waits for a gap, drains, installs, health-tests, reverts itself on failure (BUILD-7). Once it is live its task must be released: the broker does that itself when a release was ordered with the install (local sessions; `build-service/README.md` "Release when live"), else the owner finishes the task. Without a release within `install_safety.unreleased_limit_seconds` (default 3600) the install is reverted. At the end of its trial it may be told to wait for another install's release and then for one turn of the releases that already waited; the request stays approved, says what it waits for and until when, and is tried again every minute (`build-service/README.md` "One turn between installs"). While it waits for the gap, new checks and releases are held (except one page or plugin release short enough to end before the wait does) and running ones finish, except checks less than 5 minutes in: the broker puts those back in the queue unless an older check runs; it drains after `scheduler.park_after_minutes` (default 15) at the latest. A refused drain or resume is sent again until the helper's `health_seconds` (120); one with no answer within 60 s is never sent again, and the broker's `coordination/maintenance.json` decides whether it took effect. After a failed drain the helper resumes only this task's own drain or hold, never another task's (`build-service/README.md`). It waits for running releases and production releases to end and never kills them. After the drain starts it waits for running checks up to another `park_after_minutes`, and up to 30 minutes from the drain for a check whose test compile is done or whose tests are running; the restart puts a check that still runs back in the queue. Queued jobs do not hold it and stay queued across the restart, and neither do releases parked for a decision before any deployment effect once they have been parked for `install_safety.decision_hold_seconds` (default 300; their receipts survive the restart). Past `scheduler.install_drain_seconds` in `build-service.json` (default 600) it keeps waiting and logs `broker_install_waiting` once with the jobs; the result's `drain` block (also logged as `broker_install_drained`) gives the seconds waited, the jobs, the cap and `past_cap`. A repeated request for the same task whose `build-service/` files have the same bytes (whatever its tree folder) gets the request already made, marked `repeat` (one still waiting for approval then moves to the new folder; an approved one keeps its folder); changed bytes make a new request. The request stores the digest of the task's `build-service/` files, per file, and of its merge base (`baseline.tar`); its card shows the first. Root copies the task's broker files once into a folder only root can write, checks the copy against these approved files, and installs only that copy (Night S, release B1, see "Staged install: the host helper's side" in `build-service/README.md`): a request without the digests is refused first; then the tree is read once without following links (a link, fifo, socket or device, a second hard link, a file of another account than the broker's, or past 16 MiB a file, 64 MiB or 4,096 files and folders is refused) and must equal the digests, `baseline.tar`'s top-level `build-service/` members must equal the recorded base (names and bytes), and the copy goes to `<install_root>/staged/<request id>/<tree>/` (root:root 0755/0644, no `__pycache__` or `.pyc`). `lifecycle.py trial|install --staged` read only that copy: the running release's `lifecycle.py` when it carries the staged install (`STAGED_INSTALL = 1` and an installer that takes `staged`), else the copy's own when the copy carries it; with neither, nothing runs and the refusal says to rebase the task onto current source and request again. Right before the stop the tree and the copy are hashed again; a tree changed after approval is refused, since its release would publish other bytes than were installed. Every refusal after a passed trial runs `lifecycle.py leave-queue` so the tree leaves the install queue. After `lifecycle.py install`, before the new broker starts, every file `install.py` published (its `installed.json` manifest) must match the approved per-file digests or, for a file both changed (stacking), the helper's own `git merge-file` of the staged copy's file, the staged base and the running release's file, whose base must pass rule A3 (for some release in the running release's ancestry, `service_dir` and the `previous` chain of `install-lineage.json`, merging the base onto it gives the running file unchanged); the running release's own bytes no longer pass; otherwise the previous release is restored and nothing starts. Staged copies are removed while no install holds `install.lock`. Not covered: other open tasks' installed trees that stacking merges in, each installed under its own approval. A refusal while the boot effects lock is held names the running deploy from job receipts written in the last 6 hours only. The health test fails only when a receipt is lost or a completed, failed, cancelled or stale receipt changes; receipts of queued or running jobs may change |
| `supervisor_update` | yes | exact | replaces the helper; old copy returns if the new one is silent for 30 s. The request records the sha256 of the running release's `host_helper.py` and `host_files.py` and its card shows them; the update refuses other bytes (a broker install that landed after approval), and refuses a request made without them: request again. `host_revert` undoes it (Night S) |
| `boot_launcher_update` | yes | exact (`host_revert`) | no arguments. Installs the boot launcher (`boot-supervisor/launcher`) built by the release the api and loop containers run now: the api image carries it at `/usr/local/lib/webagent/engine/boot-supervisor/launcher` and that release's receipt records its sha256 (`runtime_preflight.boot_launcher_sha256`, recorded only by a release that built its images; older receipts are refused, never filled in later). Refuses unhealthy containers, a held boot effects lease (a release replacing containers), symlinks, a launcher not matching `launcher.json`, or a copied file whose sha256 differs. Keeps both old files, writes a swap marker, swaps launcher then `launcher.json` (only `sha256` and `release_id` change), restarts `webagent-boot-<instance>` and waits up to `boot_health_seconds` (60) for the unit to be active and `adoption.json` to be rewritten live, required, not paused, not pending, at the published revision; otherwise it puts the old pair back and restarts again. A helper that starts and finds the marker restores the kept pair. Its revert is health-checked too: after a release that needs the newer launcher the boot planner refuses to start under the old one, so the revert puts the newer pair back and fails. The result gives old/new sha256, release, image, unit state and `restored` |
| `files_grant`, `terminal_grant` | passphrase always | exact (revoke) | File Manager only; agents and SSH cannot request them (FILES-2); see section 3a |

Root-equivalent actions need the passphrase from the app unless an allow window covers the
request. Windows are opened by the profile's `window_openers` (dev: `app` with the passphrase,
`host` over SSH), last at most 24 h, never cover boot, disk or grant actions (HOSTACT-4), and
are shown and logged (HOSTACT-6); the helper's `list` answer gives each one's end (`windows`) and
start (`window_starts`) for the time bar on the Builds page. While an allow-all window (`session: "*"`) is live, any
administrator agent's root-equivalent requests run without a prompt; this is an accepted risk
(security spec section 6). Agents never approve their own requests, and neither do operator
agents: decisions belong to the human administrator.

Profile: root-owned `/etc/webagent/host-profile.json` (`window_openers`, `approvers`, `units`,
`containers`, `operator_account`, `allow_max_seconds`, `terminal_drop_groups`). Log:
`/var/lib/webagent-host/log.jsonl`.

The helper reaches every file it reads or writes for an action without following a link: a linked folder anywhere on
the path, from `/` down, makes it refuse. That covers `file_write` targets, the broker's
config, unit and boot pin restored after a failed install, and the broker's `coordination/` folder used by the
automatic revert. Since release B1 it also reads without following a link,
refusing a link: the build config, the config and unit it saves before an install and puts back after a refused one, the
files an install published, and the running release's `host_helper.py` a helper update copies; these must be there. The
boot pin (saved, compared and put back) and the release's `host_files.py` are read the same way but may be missing,
which means nothing to save or install. So these paths must have no linked folders. On a host that has one (for example `/var/run` or
merged-usr `/bin` and `/lib`), name the real folder in the profile and the broker config; today's development host
has none.

Broker startup readiness (`broker_install` health test and every broker start): the supervisor
(`build-service/install.py` `_supervisor`) forks the broker and probes `build.sock` every 0.1 s
until the broker's accept loop answers. It waits up to `scheduler.startup_ready_seconds`: default
90 in `build-service/scheduler-defaults.json`; the installation JSON may set a whole number from
10 to 900, and `config.validate` refuses anything else. Startup time grows with the number of job
receipts, because the broker parses every receipt and runs its recovery passes before it accepts
connections. A broker that exits first fails with "broker exited during startup"; one that never
answers fails with "broker did not become ready within N seconds (scheduler
startup_ready_seconds)". In both cases the supervisor sends SIGTERM to the broker's process group,
waits up to 10 s, then SIGKILLs it and publishes `ready.json` as `{"ready": false}`; the broker's
stderr is in `broker-error.log` under the runtime root. During `broker_install` that failure fails
the health test, so the helper restores the previous release.

With `scheduler.idle_sleep_minutes` set the broker process may be absent on purpose: `ready.json` then has
`"asleep": true`, `asleep.json` lies beside `build.sock`, and any request (a drain or an install too) starts it again
(`build-service/README.md` "Sleep when idle").

Stale-tree guard (`broker_install` and `lifecycle.py install --install-tree`): `lifecycle.py`
`install_conflict` refuses a tree that would revert installed broker bytes that are not in its
base, not in git history and not carried forward from a recorded install. Each install records its
tree hash in `install-lineage.json` under the install root. The guard looks that tree up in the
broker task list (`coordination/items.json`): bytes from a task now `closed` or `abandoned` were
never committed and are dead, so the install replaces them and logs them under `replaced` in its
new record. A task's own earlier uncommitted bytes are replaced too, also when a closed task's install carries them;
a draft older than the file's newest commit is then refused with "apply again to rebase". Bytes from a task still open are three-way merged (`git merge-file`) into a separate
root-owned copy at `merged/<tree hash>` under the install root, which is installed instead of the
task tree (the tree is never changed); the record lists them under `replaced` with `merged: true`.
A file that does not merge cleanly because an open or releasing task changed the same lines makes a
requested install wait behind that task. Any other such file refuses, as does a direct `lifecycle.py install`: the refusal lists every holder first
(`file=task ID (status)`), then says each clears when its task's finish is admitted, or to begin a fresh task from checkout
HEAD and re-apply. A draft whose base has changes that no installed release has is refused too: the message says to apply
again to rebase, or to install after the task that holds those changes commits. `build_work preflight` runs the same check and reports `install_conflict` before an
install is requested. `allow_stale_tree` remains the override for a deliberate rollback.
