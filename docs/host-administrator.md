---
status: living (cite security-spec IDs)
summary: Administrator services and their separation from the app; host and broker control for agents and operators, approvals, undo by layer, broker startup readiness wait
covers: build-service/host_helper.py, build-service/host_files.py, build-service/lifecycle.py, build-service/install.py, build-service/operator_shell.py, crates/modules/administration/host/api/host_admin.rs, crates/modules/administration/src/renewal.rs, crates/modules/files/host/api/file_manager.rs, config/administration/job-renewal.json, abilities/Administrator/host_admin/tools/*
---

# Host administrator specification

Scope: what in-app agents and operators can do to the development host `ar-server`
(100.87.9.65) and its build broker, through which channel, with which approval, and how each
change can be undone. The requirements themselves live in `docs/security-spec.md`; this file
cites their IDs and describes the mechanism. Production and v2 are out of scope.

## 0. Administrator services are separate from the app

The app's own services are the four containers `webagent-dev-v3` (API), `-loop` (agent loop),
`-worker` (tool worker) and `-browser` (agent browser). Everything that can change the host,
the source or a release runs outside them, as separate host services:

| Service (systemd unit) | Runs as | Role |
| --- | --- | --- |
| `webagent-build-development` | root (main process) | build broker: tasks, compiles, tests, releases, dependency bases |
| `webagent-host-helper` | root | approved host actions (section 3) |
| `webagent-host-files` | root | File Manager outside the checkout (section 3a) |
| `webagent-board-development` | root | blocker board notes between tasks |
| `webagent-boot-development` | root | boot supervisor (`docs/boot-supervisor.md`) |
| `webagent-local-models-development` | root | local model relay |
| `webagent-development-tunnel` | systemd credential | Cloudflare connector (HOST-5) |

How the separation holds:

- **No shared process or privilege.** App containers run unprivileged with `cap_drop ALL`,
  no-new-privileges, a read-only root filesystem and no Docker socket (BUILD-2). They reach the
  administrator services only through one Unix socket each, mounted per folder (BUILD-3), and
  cannot open connections to the host or Tailscale peers (HOST-11, TOOL-15).
- **The service decides, not the caller.** Each service authenticates its peer by
  `SO_PEERCRED` uid and grants per-uid, per-action operations (BUILD-6). A compromised app can
  ask, but cannot approve its own root actions or open allow windows without a factor it does
  not hold (HOSTACT-5).
- **Separate code and release path.** Administrator service code lives in `build-service/` and
  is installed by a supervised `broker_install` or `supervisor_update` that health-tests and
  reverts (BUILD-7), never by an app release; app releases cannot replace it.
- **Separate surface in the app.** Administrator pages and APIs (Builds, Host Admin, File
  Manager, App Defaults) sit behind `admin_auth` in `src/api/mod.rs`; administrator abilities
  (Host Admin, Codebase Admin) run only for an administrator owner and caller (TOOL-3, TOOL-4).
- **Separate data.** The services keep their state outside app data: broker
  `build-jobs/`, host helper `/var/lib/webagent-host/`, profile `/etc/webagent/` (root-owned).
  The app's `state/` is closed to the tool worker (DATA-5) and to the File Manager (FILES-1).

Known gaps (security spec Targets): the services run as root and `ar` has passwordless sudo and
the `docker` group, so an operator account compromise is a host compromise (HOST-7, HOST-8; plan
`trust-boundary` step 7). Hosted multi-tenant servers must not expose these services or the
Administrator abilities at all (security spec section 4).

## 1. The two control planes

| Plane | Process | Socket | Answers | What it changes |
| --- | --- | --- | --- | --- |
| Build broker | `webagent-build-development.service` (main process runs as root; see section 0) | `runtime/build/` | uid 1100 (the app) and the local operator | Source tasks, compiles, tests, releases, broker-held images (dependency bases) |
| Root host helper | `host_helper.py` (root) | `runtime/host/` | uid 1100 and root | Host files under `/etc/webagent/`, units, containers, packages, broker installs |
| Host file service | `host_files.py` | `runtime/files/files.sock` | uid 1100 only | File Manager outside the checkout and its terminals (FILES-1..3) |

Each socket authenticates its peer by `SO_PEERCRED` uid and grants per-uid operations
(BUILD-6). App containers reach the host only through these sockets (HOST-11).

The folders lie below `runtime/`, which the app's account owns, so another account can rename or replace them. At
every start the helper, the file service and the board service (#438) therefore
make sure their folder is root's, closed to other writers and not a link. A folder
with the wrong owner or mode and nothing but an old socket in it is taken over where it is, so running containers
keep it. Anything else at that name is renamed to `NAME.set-aside-…` and a new folder is made; containers then reach
the service again once they are created anew (the next release does that). If no socket can be made, for example
because a folder higher up is a link, the service says so in its log and tries again every 30 s. `sudo buildctl
host`, `buildctl host` and the board's clients send nothing when the answer does not come from root.

## 2. Who is who

- **In-app agent**: a model run in the v3 app. Host control comes from the Administrator
  ability Host Admin (`abilities/Administrator/host_admin/`), tools `host_admin` and
  `build_work`. Both run only when the agent's owner and the caller are administrators
  (TOOL-3). The app passes `administrator: true` in the broker's trusted identity for such a
  caller.
- **Administrator (human)**: approves host requests on the Builds page, in the Host lane; a broker update that waits
  for approval stands there as its task, with Approve and Deny on the task's card (admin cookie, CSRF,
  Origin; HOSTACT-2), using the host approval passphrase for root-equivalent actions
  (HOSTACT-3, HOSTACT-5).
- **Operator**: anyone with `ar`'s SSH key (the T480 control project, Claude Code, Codex,
  OpenCode). Broker calls from the host carry `local_caller: true` and the fixed identity
  `t480`. Root over SSH can approve host requests (`sudo buildctl host approve|deny|allow`).

## 3. Host helper actions (`host_admin` tool)

Agents call `host_admin` with `status` (runs at once), `request` (files a host action for
approval) or `check` (reads one request). Every change runs only after a recorded decision or
inside a live allow window (HOSTACT-1).

A local operator session can withdraw its own `broker_install` that is approved and has not started (it waits behind
another install, or its trial told it to wait): `buildctl host withdraw REQUEST_ID --task TASK --session SESSION`
(#407). `buildctl` then asks the broker to drop the release order recorded for that request and, when
the task has no other approved or running install, the tree's place in the install queue; if the broker refuses it says so
and exits 1, and the same command may be repeated. SESSION is the id given to `host request --session`; a request without one cannot be withdrawn this way. The
helper takes this only from the operator account, for an install asked for over SSH with the same task and
session, and refuses anything pending, started or finished, and helper updates. A start and a withdrawal exclude each
other through `transition.lock`, so exactly one wins. All local sessions use one operator account: matching task and session
prevents mistakes, it does not prove which session calls. An install that already runs, even one still waiting for a gap,
cannot be withdrawn.

| Action | Root-equivalent | Undo | Notes |
| --- | --- | --- | --- |
| `host_status` | no (read) | — | uptime, disk, listed units and containers |
| `file_write` | yes | exact (`host_revert`) | only `/etc/webagent/*`; boot/disk paths need the passphrase and no window; the card shows the current content only when the mode bits let every account read the file and its folders and no ACL is set (otherwise its size, owner and mode, and the new content); a link anywhere on the path is refused with a message naming it, never written through (helper from task helper-leak-fixes on) |
| `host_revert` | yes | exact | undoes one finished `file_write`, `broker_install`, `boot_launcher_update` or `supervisor_update`, once. The card of a `broker_install` revert says when the restored release lacks the staged install (no `STAGED_INSTALL = 1` in its `lifecycle.py`): installs then run only from trees that carry it. A `supervisor_update` revert puts back the helper (and host file service) that update kept, runs in its own transient unit like the update, and puts the newer helper back when the restored one is silent for 30 s (Night S) |
| `unit_restart` | no | best effort | only units in the host profile |
| `container_restart` | no | best effort | only containers in the host profile. Waits its turn for the boot host's effects lock (`boot-supervisor/effects.lock`, held by releases replacing containers, `reconfigure.py apply` and boot recovery) up to `restart_lock_seconds` (120), restarts while holding it, and lets go on every exit; still held then, it refuses naming the running deploy and leaves the container untouched. Without a boot host (no effects.lock, no ui.sock) it restarts directly |
| `packages_upgrade` | yes | best effort | `apt-get update` + `upgrade -y`; saves `dpkg-query` package list first |
| `broker_install` | yes | exact | supervised: tries the new broker, waits for a gap, drains, installs, health-tests, reverts itself on failure (BUILD-7). While it waits for the gap, new checks and releases are held (except one page or plugin release short enough to end before the wait does) and running ones finish, except checks less than 5 minutes in: the broker puts those back in the queue unless an older check runs; it drains after `scheduler.park_after_minutes` (default 15) at the latest. A refused drain or resume is sent again until the helper's `health_seconds` (120); one with no answer within 60 s is never sent again, and the broker's `coordination/maintenance.json` decides whether it took effect. After a failed drain the helper resumes only this task's own drain or hold, never another task's (`build-service/README.md`). It waits for running releases and production releases to end and never kills them. After the drain starts it waits for running checks up to another `park_after_minutes`, and up to 30 minutes from the drain for a check whose test compile is done or whose tests are running; the restart puts a check that still runs back in the queue. Queued jobs do not hold it and stay queued across the restart, and neither do releases parked for a decision before any deployment effect once they have been parked for `install_safety.decision_hold_seconds` (default 300; their receipts survive the restart). Past `scheduler.install_drain_seconds` in `build-service.json` (default 600) it keeps waiting and logs `broker_install_waiting` once with the jobs; the result's `drain` block (also logged as `broker_install_drained`) gives the seconds waited, the jobs, the cap and `past_cap`. A repeated request for the same task whose `build-service/` files have the same bytes (whatever its tree folder) gets the request already made, marked `repeat` (one still waiting for approval then moves to the new folder; an approved one keeps its folder); changed bytes make a new request. The request stores the digest of the task's `build-service/` files, per file, and of its merge base (`baseline.tar`); its card shows the first. Root copies the task's broker files once into a folder only root can write, checks the copy against these approved files, and installs only that copy (Night S, release B1, see "Staged install: the host helper's side" in `build-service/README.md`): a request without the digests is refused first; then the tree is read once without following links (a link, fifo, socket or device, a second hard link, a file of another account than the broker's, or past 16 MiB a file, 64 MiB or 4,096 files and folders is refused) and must equal the digests, `baseline.tar`'s top-level `build-service/` members must equal the recorded base (names and bytes), and the copy goes to `<install_root>/staged/<request id>/<tree>/` (root:root 0755/0644, no `__pycache__` or `.pyc`). `lifecycle.py trial|install --staged` read only that copy: the running release's `lifecycle.py` when it carries the staged install (`STAGED_INSTALL = 1` and an installer that takes `staged`), else the copy's own when the copy carries it; with neither, nothing runs and the refusal says to rebase the task onto current source and request again. Right before the stop the tree and the copy are hashed again; a tree changed after approval is refused, since its release would publish other bytes than were installed. Every refusal after a passed trial runs `lifecycle.py leave-queue` so the tree leaves the install queue. After `lifecycle.py install`, before the new broker starts, every file `install.py` published (its `installed.json` manifest) must match the approved per-file digests or, for a file both changed (stacking), the helper's own `git merge-file` of the staged copy's file, the staged base and the running release's file, whose base must pass rule A3 (for some release in the running release's ancestry, `service_dir` and the `previous` chain of `install-lineage.json`, merging the base onto it gives the running file unchanged); the running release's own bytes no longer pass; otherwise the previous release is restored and nothing starts. Staged copies are removed while no install holds `install.lock`. Not covered: other open tasks' installed trees that stacking merges in, each installed under its own approval. A refusal while the boot effects lock is held names the running deploy from job receipts written in the last 6 hours only. The health test fails only when a receipt is lost or a completed, failed, cancelled or stale receipt changes; receipts of queued or running jobs may change |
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
the path, from `/` down, makes it refuse (task helper-leak-fixes). That covers `file_write` targets, the broker's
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
new record. Bytes from a task still open are three-way merged (`git merge-file`) into a separate
root-owned copy at `merged/<tree hash>` under the install root, which is installed instead of the
task tree (the tree is never changed); the record lists them under `replaced` with `merged: true`.
Only a file that does not merge cleanly refuses: the refusal lists every such holder first
(`file=task ID (status)`), then says each clears when its task's finish is admitted, or to begin a
fresh task from checkout HEAD and re-apply. `build_work preflight` runs the same check and reports `install_conflict` before an
install is requested. `allow_stale_tree` remains the override for a deliberate rollback.

## 3a. File Manager outside the checkout (humans only)

The File Manager page (`#/admin/file-manager`) reaches the whole computer, not just the checkout. It is
for a signed-in administrator in a browser; in-app agents and SSH requests can never use it or
request its grants (FILES-2). Code: `crates/modules/files/host/api/file_manager.rs` (routing),
`build-service/host_files.py` (service, root, `webagent-host-files.service`).

Routing. Paths under `/live-checkout` stay with the tool worker and the broker (checkout edits
are broker-written, BUILD-4; its Git runs through the broker, BUILD-10). Any other absolute path
(`/`, `/home/ar`, `/etc`, ...) goes to the host file service over `runtime/files/files.sock`,
which answers only uid 1100 (the app). The sidebar can step up from the checkout to its parent
(`locate`) and from there anywhere on the disk.

### Sidebar browsing and editing (`files_grant`)

- The first request outside the checkout files a `files_grant` on the Builds page (Host lane) and the page says
  it is waiting. Approval needs the host approval passphrase every time; no allow window covers
  it. The approver sets its length (1 h default, 24 h maximum); the Builds page revokes it without
  the passphrase. Live grants: `/var/lib/webagent-host/file-grants.json`.
- Operations: `tree` (at most 2000 entries, hidden files on request), `read` and `write` (files
  up to 1 MB; a write states the digest it read, so a changed file is not overwritten),
  `create`, `rename`, `delete`. `/` itself cannot be changed.
- Each operation first runs in a child process as the operator account `ar`, with its groups
  minus `terminal_drop_groups` (`docker`, which is root without a password). New files are
  `ar:ar 600`, folders 700; edits keep owner and mode.
- No link is followed: a path that goes through a link is refused for listing, opening and
  changing, and the answer names the real place; a listing row for a link carries `target`.
  Saving a file keeps its group where the saving account may set it.
- When `ar` is denied, the operation can run as root after a sudo check: at once while `ar` has
  passwordless sudo (on the development host only while development work has it switched on,
  HOST-7; not always), otherwise after the page asks for
  `ar`'s sudo password (checked by sudo itself, never stored or logged), then without asking for
  15 minutes. Five wrong passwords lock it for 15 minutes. Results run as root carry
  `as_root: true`.
- Always refused, even as root: app data (`webagent-dev3/state`), sockets
  (`webagent-dev3/runtime`), `/proc`, `/sys`, `/dev`, the checkout by its real path (open it as
  `/live-checkout`), and deleting or moving a folder that contains any of them.
- Every write, create, rename and delete is logged to `/var/lib/webagent-host/files-log.jsonl`
  and shown on the Builds page. Reads are not logged.

### Terminals (`terminal_grant`)

- A separate grant, approved like `files_grant` (passphrase, 1 to 24 h, revocable). Live grants:
  `/var/lib/webagent-host/terminal-grants.json`.
- Each terminal is a login shell on a pseudo-terminal as `ar` without the `docker` group,
  starting in the folder the page is showing (the checkout's real path for `/live-checkout`).
  `sudo` works as in any login: with no password while `ar` has passwordless sudo, otherwise it
  asks in the shell.
- At most 4 per administrator; they survive a page reload and close when the grant ends, after 30
  idle minutes, or on request. Opening and closing are logged; input and output are not.
- The service ignores SIGCHLD; each shell restores the default before it starts, otherwise
  programs that wait for their children fail (apt reported "dpkg-preconfigure ... wasn't there").
  Fixed 2026-12-07, commit `05985ab`, test `test_shells_can_wait_for_their_children_while_the_service_ignores_sigchld`.
  Restarting the file service (`supervisor_update`) closes open terminals.

### What this access means

While either grant is live, the administrator in the browser can do anything `ar` can, and root
through sudo: edit the live checkout by its real path from a terminal (bypassing broker tasks),
install packages, change `/etc`. This is the accepted risk in security spec section 6 (FILES-1,
FILES-3). Changes made this way have no automatic undo; `/etc` changes are recorded by etckeeper
(section 5), and package changes through `/var/log/apt/history.log`.
Use host_admin requests where one exists (exact undo, recorded decision) and the terminal for
what they cannot do.

## 4. Broker actions (`build_work` tool)

Agents call the broker through three front tools, each with its own actions and small skill:
`build_edit` (begin, review, reservations, reserve, rebase, heartbeat, take_over, recover,
suspend, note, note_remove, ui_waivers), `build_release` (check, finish, reopen, abandon, job
control, evidence, dispute, reconcile, dependency-cache and production requests) and `build_status`
(status, notes, receipt, preflight and the other reads). The engine renames each call to the
internal `build_work` at reply ingestion (`canonical_build_calls` in the engine output module),
only when the action belongs to that tool, so policy, approvals, the repeat guard and the deploy
gate still see `build_work`; maintenance drain and resume stay on `build_work` itself. The
administration host drops fields an action does not take with a one-line `warning`, and bounds
read results (status, notes, reservations, preflight, production_list, maintenance,
takeover_preview) to 16 KB, summary first, listing the rest in `omitted_fields`.

Agents run the ordinary task cycle (begin, reserve, check, finish, status, wait, cancel,
abandon, notes and the claim actions) on their own tasks (BUILD-1). Since 2026-12-07 these
operator actions also accept a live administrator caller:

| Action | What it does | Limits |
| --- | --- | --- |
| `dependency_cache_status` | Ages and readiness of the runtime dependency bases | read only |
| `prepare_dependency_cache` | Builds missing bases; `refresh: true` rebuilds them from current Debian packages; `candidate_job` prepares the bases a failed release's changed Dockerfile needs | owned task, no claims needed; one at a time; a forced refresh from the app is refused while the APT runtime bases are under a day old; refused during a maintenance drain |
| `retry_verified_failed_release`, `retry_packaging_release` | Retry a failed release on its sealed inputs, reusing verified compile output | the caller's own failed job, exact revision and epoch |

Still local-operator only: `checkout_git`, `checkout_git_owner`, `authorship_adopt` (BUILD-10,
BUILD-5), resource and memory reloads, compiler and package caps, resource probes, opt-in test
groups, UI test runtime provisioning, and production promotion decisions. Maintenance drain and
the sidekick switch accept the operator or an administrator.

### Job leases from the app

A long build call (finish, check and the like) admitted for a session writes a renewal record
(`administrator_host:<sid>`), and the app's renewal watcher keeps that session's broker jobs
leased (180 s per lease) while its authority holds. The watcher passes every 5 s and checks each
record's authority on every pass, revoking the jobs at once when it changed. A withdrawn permission
is marked in the record before the broker is told, and the record stays until the broker confirms
(#548): an unconfirmed revoke is repeated after 5 seconds, doubling up to a minute, for a day, also
after an app restart. A marked record is never leased again, even when the permission comes back; a
new build call first gets the owed revoke confirmed, or is not sent. The lease call
itself is spaced out (`config/administration/job-renewal.json`, read live): every
`renew_seconds` (30) while the last lease renewed a job, every `idle_renew_seconds` (120) while
it renewed nothing, which still keeps the session's open broker tasks owned (the broker orphans
a task after 300 s without a lease), and at once after a new build call rewrites the record. The
idle bound (two thirds of a lease) means a job that starts without the record changing still
renews in time. The state behind it is one `administrator_renewed:<sid>` row per record, dropped
with the record. Until 12-21 every record leased every 5 s: about 4.8 broker calls a second,
18 % of the broker lock's time.

### Dependency bases

Release images are built offline from prepared runtime bases (OCI images built from
checksum-pinned Debian bookworm images plus current packages from bookworm-security). The APT
bases (`api`, `loop`) expire after 7 days (`scheduler.package_cache_max_age_seconds`); pinned
dependency stages (`voice`) are kept until their recipe changes. The broker refreshes them by
itself: on its 60-second tick, when the oldest current APT base is older than
`scheduler.package_cache_refresh_after_seconds` (default 6 days), the broker is not drained and
no job is queued or running, it starts the same claim-free preparation as
`prepare_dependency_cache` with `refresh: true` (a "check" job, summary "Automatic refresh of
runtime dependency bases"). A release that still meets expired bases refreshes them itself
before packaging and continues (`dependency_auto_refresh` on its job record). Both follow
`scheduler.package_cache_auto_refresh` (default on). A missing or changed base, or the switch
off, still fails the release before compiling with "Verified runtime dependency bases
unavailable (<reason>); run build_work prepare_dependency_cache on this task (refresh: true
when they expired), then retry the release". (Until 12-21 nothing refreshed them and a release
failed at every expiry.)

A refresh never touches the host OS, `/etc`, or a running container: it adds a new generation
of bases in the broker's BuildKit cache (`build-jobs/dependency-cache/state.json`). Older
generations stay until retention cleanup (7 days, 8 GB cap), and the release that first uses
new bases runs the full suite and health checks before switching over; rollback containers for
the 5 newest releases remain.

### What was built on 2026-12-07

Trigger: release `54b6aea3` failed because the api and loop bases were 7.12 days old, and the
in-app agent had no way to refresh them. Commits, all broker-promoted:

| Commit | Broker task | Change |
| --- | --- | --- |
| `1249aed` | `dep-refresh-admin` | administrator gate on the four actions; no `module:broker` claim; one at a time; daily limit; error names the fix |
| `93d6e5a` | `dep-refresh-tool` | tool schema, hints, skill section "Dependency bases and retries", security spec decision |
| `79565c4` | `dep-status-args` | status accepts the `request_id` the app adds to every call |
| `a40da1c` | `dep-refresh-limit` | the daily limit counts only APT runtime bases |
| `f38a11f`, `7ff1326` | `dep-prep-waiting`, `dep-prep-flag` | preparation jobs carry `claim_free`, so a task still waiting for claims passes the job's ownership check and the one-at-a-time check through every phase |

Verified live from an in-app administrator session: status read, a refused second forced
refresh, and a completed preparation job (`e341569c`) on a claim-free task. Tests:
`tests/test_scheduler_broker.py` `DependencyPreparationAccessTests` (administrator allowed,
member refused) and `tests/test_scheduler_package_cache.py` `RefreshLimitTests`.

## 5. Undo and history by layer

| Layer | History | Undo |
| --- | --- | --- |
| App source | Git in the checkout, one commit per release | broker task or operator |
| App releases | 5 rollback containers, 2 archives, job receipts | operator or agent |
| Broker releases | saved previous release per install | automatic on failed health test; `host_revert` |
| `/etc/webagent/*` files | helper snapshot per `file_write` | `host_revert` (exact) |
| Dependency bases | old generations until cleanup | not needed: new bases only add |
| Host packages (Ubuntu) | `/var/log/apt/history.log`; package list saved by `packages_upgrade` | operator by hand (apt downgrade) |
| `/etc` (all of it, incl. systemd units under `/etc/systemd`) | Git via etckeeper since 2026-12-07: a commit before and after every apt run and a daily commit of other changes | operator: `sudo git -C /etc log`, `diff`, revert with Git |
| Whole disk | none: ext4 on LVM with 0 free in `ubuntu-vg`, no snapshots | — |

etckeeper (installed 2026-12-07, first commit `eafe752`, `etckeeper.timer` enabled) keeps `/etc`
in a Git repository at `/etc/.git`, readable by root only. It records configuration only: package
versions still need an apt downgrade, and nothing outside `/etc` is covered. Undo is manual (an
operator with root reverts with Git); no service reverts `/etc` automatically.

## 6. Relation to `docs/security-spec.md`

| ID | How host control keeps it |
| --- | --- |
| BUILD-1 | source and releases only through broker tasks; dependency preparation deploys nothing |
| BUILD-6 | per-uid, per-action grants; operator-only actions refuse the app |
| BUILD-7 | supervised broker installs revert on failure |
| BUILD-10 | checkout Git actions stay operator-only |
| TOOL-3 | Host Admin is an Administrator ability |
| HOSTACT-1..6 | decisions, passphrase, windows, logging (section 3) |
| HOST-7 | `ar` still has passwordless sudo and docker during development (Target) |
| HOST-11 | containers reach the host only through sockets |
| FILES-1..3 | File Manager grants are human-only and passphrase-bound (section 3a) |
| BROWSER-8 | unblocked: refreshing bases no longer needs a `module:broker` claim |

Changes to host control cite these IDs in their broker task summary and update this file and
the security spec in the same patch (security spec section 5).

## 7. App-side administrator ability limits

These Administrator abilities run inside the app, not on the host, but their fixed limits are
collected here (they were in the retired Administrator coding record):

| Ability | Limit | Where |
| --- | --- | --- |
| Source Control (`git_control`) | At most 8 repository connections per agent; URLs must be HTTPS with no embedded credentials, query or fragment. Routes `GET /api/v3/agents/{id}/repository-connections` and `PUT .../repository-connections/{connection}`; only the connection's owner may update it, and a stale revision answers 409. | `src/api/repository.rs` |
| Source Control | One agent setting, `git_control.notify_repo_changes` (boolean, default off). | `abilities/Administrator/git_control/git_control.json` |
| Remote Tunnel | A preview lease lasts 30–1800 s (default 300), one active lease per workspace. | `crates/modules/worker/src/tunnel.rs` |
| Sandboxed commands | A command's preview servers bind its own ports in 20000–29999 (four per command). | `crates/modules/worker/src/commands.rs`, `sandbox.rs` |
| Diagnostics | A browser recording returns at most 30 PNG frames over at most 30 s, never a video. | `crates/modules/worker/src/browser/service.rs` |

Index: docs/index.md — generated at release from this file's front matter; set status or summary at the top instead.
