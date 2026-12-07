# Host control specification

Scope: what in-app agents and operators can do to the development host `ar-server`
(100.87.9.65) and its build broker, through which channel, with which approval, and how each
change can be undone. The requirements themselves live in `docs/security-spec.md`; this file
cites their IDs and describes the mechanism. Production and v2 are out of scope.

## 1. The two control planes

| Plane | Process | Socket | Answers | What it changes |
| --- | --- | --- | --- | --- |
| Build broker | `webagent-build-development.service` (runs as `ar`) | `runtime/build/` | uid 1100 (the app) and the local operator | Source tasks, compiles, tests, releases, broker-held images (dependency bases) |
| Root host helper | `host_helper.py` (root) | `runtime/host/` | uid 1100 and root | Host files under `/etc/webagent/`, units, containers, packages, broker installs |
| Host file service | `host_files.py` | `runtime/files/files.sock` | uid 1100 only | File Manager outside the checkout and its terminals (FILES-1..3) |

Each socket authenticates its peer by `SO_PEERCRED` uid and grants per-uid operations
(BUILD-6). App containers reach the host only through these sockets (HOST-11).

## 2. Who is who

- **In-app agent**: a model run in the v3 app. Host control comes from the Administrator
  ability Host Admin (`abilities/Administrator/host_admin/`), tools `host_admin` and
  `build_work`. Both run only when the agent's owner and the caller are administrators
  (TOOL-3). The app passes `administrator: true` in the broker's trusted identity for such a
  caller.
- **Administrator (human)**: approves host requests on the Host Admin page (admin cookie, CSRF,
  Origin; HOSTACT-2), using the host approval passphrase for root-equivalent actions
  (HOSTACT-3, HOSTACT-5).
- **Operator**: anyone with `ar`'s SSH key (the T480 control project, Claude Code, Codex,
  OpenCode). Broker calls from the host carry `local_caller: true` and the fixed identity
  `t480`. Root over SSH can approve host requests (`sudo buildctl host approve|deny|allow`).

## 3. Host helper actions (`host_admin` tool)

Agents call `host_admin` with `status` (runs at once), `request` (files a host action for
approval) or `check` (reads one request). Every change runs only after a recorded decision or
inside a live allow window (HOSTACT-1).

| Action | Root-equivalent | Undo | Notes |
| --- | --- | --- | --- |
| `host_status` | no (read) | — | uptime, disk, listed units and containers |
| `file_write` | yes | exact (`host_revert`) | only `/etc/webagent/*`; boot/disk paths need the passphrase and no window |
| `host_revert` | yes | exact | undoes one finished `file_write` or `broker_install`, once |
| `unit_restart` | no | best effort | only units in the host profile |
| `container_restart` | no | best effort | only containers in the host profile |
| `packages_upgrade` | yes | best effort | `apt-get update` + `upgrade -y`; saves `dpkg-query` package list first |
| `broker_install` | yes | exact | supervised: drains, installs, health-tests, reverts itself on failure (BUILD-7) |
| `supervisor_update` | yes | exact | replaces the helper; old copy returns if the new one is silent for 30 s |
| `files_grant`, `terminal_grant` | passphrase always | exact (revoke) | File Manager only; agents and SSH cannot request them (FILES-2) |

Root-equivalent actions need the passphrase from the app unless an allow window covers the
request. Windows are opened by the profile's `window_openers` (dev: `app` with the passphrase,
`host` over SSH), last at most 24 h, never cover boot, disk or grant actions (HOSTACT-4), and
are shown and logged (HOSTACT-6). While an allow-all window (`session: "*"`) is live, any
administrator agent's root-equivalent requests run without a prompt; this is an accepted risk
(security spec section 6). Agents never approve their own requests, and neither do operator
agents: decisions belong to the human administrator.

Profile: root-owned `/etc/webagent/host-profile.json` (`window_openers`, `approvers`, `units`,
`containers`, `operator_account`, `allow_max_seconds`, `terminal_drop_groups`). Log:
`/var/lib/webagent-host/log.jsonl`.

## 4. Broker actions (`build_work` tool)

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

### Dependency bases

Release images are built offline from prepared runtime bases (OCI images built from
checksum-pinned Debian bookworm images plus current packages from bookworm-security). The APT
bases (`api`, `loop`) expire after 7 days (`scheduler.package_cache_max_age_seconds`); pinned
dependency stages (`voice`) are kept until their recipe changes. An expired or missing base
fails a release before compiling with "Verified runtime dependency bases unavailable
(<reason>); run build_work prepare_dependency_cache on this task (refresh: true when they
expired), then retry the release". No timer refreshes them; the first release after expiry
triggers the fix.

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
| Rest of `/etc`, systemd units | none (etckeeper planned) | operator by hand |
| Whole disk | none: ext4 on LVM with 0 free in `ubuntu-vg`, no snapshots | — |

Planned: etckeeper, which keeps `/etc` in Git and commits before and after every apt run, so
`packages_upgrade` and manual changes leave a diff that can be reverted.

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
| FILES-1..3 | File Manager grants are human-only and passphrase-bound |
| BROWSER-8 | unblocked: refreshing bases no longer needs a `module:broker` claim |

Changes to host control cite these IDs in their broker task summary and update this file and
the security spec in the same patch (security spec section 5).

Index: docs/index.md — update this doc's row there whenever you change it.
