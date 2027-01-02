---
status: runbook
summary: Recreate the dev installation from Git
---

# Recreate the development installation from Git

This profile is a reviewed snapshot, not a continuously synchronized copy of
runtime state. `docs/restore/development.json` records non-secret live app
settings, broker installation policy and installed MCP, Diagnostics and
Optimization package configuration. Their executable source remains in
`src/plugin_packages/`; binaries are rebuilt from the matching checkout.
The ordinary `config/*.json` files remain general defaults.

## Boundaries

Use only a fresh, offline v3 checkout on the replacement development server.
Do not run this bootstrap against an existing deployment or overwrite its data.
Keep the same checkout path, account and Tailscale address recorded in the
profile, or review a new host-specific profile before installation.
The profile retains current access-policy tiers; it does not recreate users,
agent assignments or encrypted provider connections stored in databases.

Credentials, encryption keys, databases, sessions, workspaces, task receipts,
release history, package logs and temporary diagnostic capture sessions are
excluded. Restoring existing application data requires a consistent separate
backup together with its original encryption key. For a genuinely new app,
provision new users and connections through supported administration.
When such a backup is restored, keep this order. Until step 6 every program of the app stays stopped:

1. Move away everything the backup will replace: `db/app.db`, `encryption.key`, the whole `user_accounts/` folder
   and every other database the backup holds, each with the logs beside it (`-wal`, `-shm`). Move
   `user_accounts/` also when the backup is from before the accounts had a file of their own: a present
   `user_accounts/app_accounts/` left there stops the start. This version refuses such a backup.
   Do steps 1 to 5 with it all the same. Then, with the public tunnel stopped, start the version that moves the accounts once
   (docs/account-databases.md, "Older accounts"), stop it, and only then go on with step 6 on this version.
2. Put back all of it, from the same backup. A `-wal` in the backup is normal: it belongs to its database, often
   holds the newest changes and goes back with it (docs/account-databases.md, "Every later start"). If other databases stay as they are, the
   backup's `encryption.key` must be the same as the present one, or nobody can read them any more.
3. Run the app's program with `--end-all-sign-ins` on the restored state folder, as the user who owns
   `db/app.db`. It ends every sign-in, one-time link and widget credential the backup brought back, and switches off the sign-in
   from clients' websites. Never leave this step out, also when a whole disk or machine was set back, a copy was written into
   the existing files, or the files moved away in step 1 are moved back to undo a restore: the app can't notice those by itself.
4. As the same user, run the two groups of statements below on `db/app.db`, after `PRAGMA foreign_keys=ON;` in the
   same connection: only then do waiting deliveries go together with the connections they belong to.
5. If the host has the protected copy of account events, run its program once (docs/audit-copy.md). Otherwise
   new events could get numbers it has already passed, and would be missing from the copy. After an older
   `db/app.db` this run ends with an error that says an older database was put back, and administrators get
   that warning after the start. Both are expected; once is enough.
6. Start the app, but not reachable from outside: the public tunnel stays stopped. Block the people again who
   were blocked since the backup, give new passwords, and look through the webhooks and the paired bridge computers
   (docs/account-databases.md, "Copies"). Only then make it reachable.

The first group: `DELETE FROM push_device; DELETE FROM push_job; DELETE FROM docs WHERE key='push_server_key';`.
A backup brings back notification devices people had removed, together with their
sign-ins and the key; this ends them all, and people turn notifications on again
(docs/push-notifications.md).
The second group:
`DELETE FROM outside_tokens; UPDATE outside_connections SET ended_at=strftime('%s','now'),end_reason='person' WHERE ended_at IS NULL; UPDATE handover_links SET ended_at=strftime('%s','now') WHERE ended_at IS NULL; UPDATE handover_pages SET ended_at=strftime('%s','now') WHERE ended_at IS NULL;`.
A backup brings back connections of outside agents that people had cancelled, their tokens, and links
and pages that were used; this ends them all, and the app stops their work within a few minutes of its
start. People connect their outside agents again (docs/outside-agents.md). A backup from before outside
agents answers "no such table": nothing has to be ended then.
The accounts have a file of their own, so `db/app.db` and
`user_accounts/app_accounts/app_accounts.db` are backed up and restored together: a start refuses
one without the other (docs/account-databases.md).
Cloudflare tunnel credentials and Tailscale enrollment are separate secrets.

## First-start configuration

Install Docker/Buildx, Python 3, systemd and the Linux acl utility. Create the
non-root source/service account declared by the profile and grant the required
Docker access. Restore network connectivity first. Docker-group membership is
privileged host authority. Clone the intended reviewed commit into the recorded
checkout path, owned by that account. Do not use recursive submodule cloning:
the legacy v2_ref gitlink lacks a .gitmodules mapping and is not a v3 build input.
Shared base styles, fonts and icons are tracked in ui/ with the rest of the UI.

The following root-only first-install procedure creates app-owned configuration
and the root-owned broker input. It refuses existing data, plugin packages or
protected configuration. Run from the clone with no v3 containers or broker
service running. It never starts services, builds, deploys or modifies tracked
source. Its symlink checks complement the offline/no-other-writers requirement.

```python
# Run with: sudo python3 -  (paste this block on standard input)
import json, os, stat
from pathlib import Path
root = Path.cwd()
profile = json.loads((root / "docs/restore/development.json").read_text())
assert profile["schema_version"] == 1
broker = profile["broker"]
assert os.geteuid() == 0
assert str(root) == broker["checkout_root"]
protected = Path("/etc/webagent") / broker["instance"] / "build-service.json"
targets = [protected]
targets += [root / value.get("install", "plugins/" + name) for name, value in profile["plugins"].items()]
for target in targets:
    if target.exists() or target.is_symlink():
        raise RuntimeError("Fresh-install target already exists: " + str(target))
def directory(path, uid, gid, mode):
    if path.is_symlink():
        raise RuntimeError("Symlink directory rejected")
    if not path.exists():
        directory(path.parent, uid, gid, mode)
        path.mkdir(mode=mode)
        os.chown(path, uid, gid)
        path.chmod(mode)
    if not stat.S_ISDIR(path.lstat().st_mode):
        raise RuntimeError("Regular directory required")
def write(path, value, uid, gid):
    directory(path.parent, uid, gid, 0o770 if uid else 0o755)
    fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW, 0o600)
    with os.fdopen(fd, "w") as stream:
        os.fchown(stream.fileno(), uid, gid)
        os.fchmod(stream.fileno(), 0o660 if uid else 0o600)
        json.dump(value, stream, indent=2)
        stream.write("\n")
        stream.flush()
        os.fsync(stream.fileno())
# App-owned live configuration is owned by broker releases (a frozen read-only
# mount), not by files written into the checkout. The tracked config/ tree holds
# general defaults; the 2026-10-17 profile capture predates that layout, so a
# fresh restore must re-capture profile["application"] against the current tree.
write(protected, broker, 0, 0)
print("Configuration seeded; no service started")
```

Do not retry a partially completed bootstrap blindly. Inspect the created files
and reconcile the interrupted operation first. The committed profile is desired
configuration, not permission for agents to edit root-owned live configuration.
For an existing installation use domain revision-fenced app APIs and protected
lifecycle reconfiguration during an idle task-owned drain.

## Build and start through the supported installation workflow

1. Review the protected JSON. Root must not run files the broker account can still change, so take the
   lifecycle installer from the checkout's reviewed commit into a new root-only folder, check that it holds no
   link, and run it from there as root:
   ```
   sudo install -d -o root -g root -m 0700 /root/webagent-lifecycle
   git -C /home/ar/webagent-dev3/code archive --format=tar HEAD build-service | sudo tar -C /root/webagent-lifecycle --no-same-owner -xf -
   sudo find /root/webagent-lifecycle -type l        # must print nothing; stop if it does
   sudo WEBAGENT_BUILD_CONFIG=/etc/webagent/development/build-service.json python3 -B /root/webagent-lifecycle/build-service/lifecycle.py install --config /etc/webagent/development/build-service.json --checkout-root /home/ar/webagent-dev3 --service-account ar
   ```
   (`git archive` writes the commit's files, not the working copy's.)
   The installer computes service_dir from exact installed source; the profile's
   releases/bootstrap value is deliberately not an old machine's package hash.
   It generates the protected broker service and validates identities/paths.
2. Run lifecycle validate and start with that same --config. Confirm broker health.
   Pull the exact pinned Rust and BuildKit images declared by executor.py.
   Rebuild the frontend-test image from build-service/ui-test.Dockerfile, inspect
   its exact image ID, and adopt that ID through protected scheduler
   reconfiguration during an idle task-owned drain. The recorded old ID is an
   identity reference, not a pullable registry name or authority to accept a
   different image. Retain normal resource admission and ownership enforcement.
3. Use the documented first-install deploy.py build and build-loop
   commands with the explicit protected configuration, as root. The build helper
   supplies the virtual v3/ and ui/ archive namespaces; docker build . and the
   historical compose.yaml are not substitutes. Initial downloads require access
   to the pinned registries, crates and signed Debian repositories. Caches can be
   recreated; preserve signature/checksum verification. Do not request offline
   Cargo checks until the registry cache has been populated.
4. Explicitly install each package listed below from the freshly built API image,
   before starting the application. Extract only the named executable from
   /usr/local/bin into a private temporary directory using a disposable container
   created from the exact new API image ID. Verify its hash against that image.
   Assemble the package in a private staging directory: copy its tracked
   source_assets from the clone, replace configuration files with profile values,
   add the matching executable, set administrator ownership, directories 0755,
   executable 0755 and assets 0644, then rename the complete directory into its
   absent destination: the profile's install path, else plugins/NAME (strip ACLs
   with setfacl -b under abilities). Keep Diagnostics configuration writable by
   app UID/GID 1100 (0660); do not restore logs.db or capture-session grants.
   Remove the disposable extraction container after reconciliation.
5. Run deploy.py start and start-loop as root, with the explicit
   WEBAGENT_BUILD_CONFIG. Check both containers, readiness, actual plugin
   readiness and a persisted authenticated app journey. Restore the named
   Cloudflare tunnel using separately supplied credentials and verify the public
   origin. Register boot supervision through the separately documented
   docs/boot-supervisor.md workflow; generated systemd units are host outputs,
   not backups of task state.

| Package | Tracked source assets | Image executable |
| --- | --- | --- |
| mcp | abilities/Core/mcp/service/plugin.json, servers.json | webagent-mcp |
| diagnostics | src/plugin_packages/diagnostics/plugin.json, diagnostics.json | webagent-diagnostics |
| optimization | src/plugin_packages/optimization/plugin.json, optimization.json, optimization.skill.md, measure.py, workload.py | webagent-optimization |

Relative asset names after the first comma use the same package directory.
The machine-readable source_assets list in the profile is authoritative for
this restore inventory. Installed executable packages are not automatically
recreated merely by restarting the app.

## Keep the snapshot current

After a deliberate configuration change, export only the named app/plugin
configuration and protected broker JSON into an isolated broker task. Inspect
all string values for credentials and connection secrets, remove temporary
capture authorizations, normalize service_dir to releases/bootstrap, validate
against the current configuration contracts, and publish/commit the reviewed
profile. Publishing this profile does not overwrite existing runtime settings.
Preserve secrets in a separate secure backup and report when the Git remote
does not yet contain the restore commit.

Index: docs/index.md — generated at release from this file's front matter; set status or summary at the top instead.
