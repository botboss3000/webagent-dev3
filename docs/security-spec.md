---
status: living (cite requirement IDs)
summary: Security requirements with IDs, threat model, accepted risks
covers: build-service/host_helper.py, build-service/host_files.py, src/api/auth.rs, src/api/credential_routes.rs, src/api/route_guard_table.rs, crates/modules/access/src/authority.rs, crates/modules/access/src/identity.rs, crates/modules/accounts/src/authentication.rs, crates/modules/accounts/src/throttling.rs, crates/modules/accounts/src/sign_in_changes.rs, crates/modules/browser/src/lib.rs, config/browser/browser-pages.json
---

# WebAgent v3 security specification

Status: living document, started 2026-11-20 from the app security audit.
Scope: the v3 app (`/home/ar/webagent-dev3/code`), its containers, the build broker,
the root host helper and the host `ar-server` (100.87.9.65). Production and v2 are out of scope.

Every change to v3 (code, abilities, config, containers, host) must satisfy the
requirements below. A change that breaks an **in force** requirement is a defect even if its
tests pass. A change in an area with a **target** requirement must not move further away from
it, and should say how it relates to it.

Companion documents:
- Coding rules: app skill `abilities/Administrator/codebase_admin/skills/security_practices.skill.md`
  (identity, per-user stores, ID binding, SQL, UI escaping, file confinement, outbound requests).
  This spec states *what* must hold; that skill states *how* to write code that keeps it.
- Host administration: `docs/host-administrator.md` describes the administrator services (broker,
  host helper, host file service), how they are separated from the app, what in-app agents,
  administrators and operators can do through them, and the undo for each layer, citing the IDs
  below. Keep both files in step.
- Outside agents over MCP and A2A (**planned**): `docs/outside-agents/security.md` lists the known security issues, the stronger
  method for each weak point, and what must be settled before the feature is switched on.
- Audit evidence: operator notes kept on the T480 control project under `work/security-audit/`
  (`sec-host/plan.md`, `sec-browser/findings.md`, `sec-anon/anonymous-routes.md`,
  `sec-sweep/report.md`); not part of this checkout.

## 1. Status labels

| Label | Meaning |
| --- | --- |
| **In force** | Enforced on the server and covered by tests or a live check. Cited with file:line. |
| **Partial** | Enforced in part; the gap is named. |
| **Target** | Agreed requirement, not built yet. Names the work item that will build it. |

Line numbers are as of 2026-11-20 and drift; the function names are the stable reference.

## 2. Assets and threat model

### 2.1 What we protect, in order

1. **Users' data**: chats, files, workspaces, memories, provider and connection tokens
   (`state/user_data/<user>/`, `state/agent_data/<agent>/`, `/workspaces/<uuid>`), and the
   single encryption key `state/encryption.key`.
2. **The app's integrity**: source in `/home/ar/webagent-dev3/code`, release images, the build
   broker and its releases, ability manifests and config.
3. **The host**: root on `ar-server`, the Cloudflare tunnel token, SSH keys.
4. **Operator cost and availability**: model spend, run slots, disk, CPU.

### 2.2 Who we defend against

| Actor | Assumed capability |
| --- | --- |
| Anonymous internet visitor | Any request to `https://dev.webagent.live`; can guess IDs and labels. |
| Registered user, guest, embed visitor | Valid session for their own account; may be malicious. |
| Shared-chat member | Valid session plus membership in someone else's chat. |
| In-app agent | Runs tools on behalf of its owner; **assumed prompt-injectable** by any web page, email, file or message it reads. Treated as untrusted code with the owner's permissions. |
| Compromised app process | Code execution as the app user (uid 1100) or worker (uid 1103) inside `webagent-dev-v3`. |
| Operator workstation / SSH key holder | The T480 and anyone holding `ar`'s key. |

Principle: **an agent is never more trusted than the person it acts for, and a prompt-injected
agent must not be able to widen its own permissions, approve its own actions, or reach other
users.**

### 2.3 Trust boundaries

```text
Internet ─ Cloudflare ─ tunnel (host unit) ─ 127.0.0.1/100.87.9.65:8081
  └─ webagent-dev-v3 (API, uid 1100)  ── tool worker (uid 1103, Landlock + seccomp)
  └─ webagent-dev-v3-loop (uid 1100, /code read-only)
  ── Unix sockets in runtime/ ──> build broker (root), host helper (root), board
  ── Unix socket, only when configured ──> private billing program (its own account; DATA-17)
Host: ar-server, Tailscale, ufw, sshd, systemd units
```

Each arrow must authenticate the caller (cookie + CSRF, bearer digest, or SO_PEERCRED uid) and
grant only what that caller needs.

## 3. Requirements

Each requirement has an ID for reference in commits and reviews.

### 3.1 Authentication and sessions (AUTH)

Moved to its own page: [3.1 Authentication and sessions (AUTH)](security-spec/authentication-and-sessions.md).

### 3.2 Anonymous access (ANON)

| ID | Requirement | Status | Evidence / work item |
| --- | --- | --- | --- |
| ANON-1 | Routes outside `auth` are an explicit, reviewed list (`src/api/mod.rs` public router). Each either returns no user data (for example `GET /api/v3/plans`, the plans' limits) or binds the caller with its own secret (one-time code, digest-keyed secret, sealed token, PKCE). | In force | inventory in the sec-anon operator notes (2026-11-20) |
| ANON-2 | Build and broker status (task cards, job progress) requires an administrator sign-in. No public card page. | In force | `bd30aa60`, `acc1ef0` (page removed; links open the Builds page) |
| ANON-3 | Admin pages and APIs are enforced server-side by `admin_auth`, never only hidden in the UI. | In force | `src/api/mod.rs:281` |
| ANON-4 | The public wiki lists only published articles. | In force | checked by sec-anon (`src/api/wiki.rs`) |
| ANON-5 | One-time setup routes refuse once done. | In force | `setup-admin`, `authentication_api.rs:157-200` |
| ANON-6 | No anonymous client can exhaust a shared limit that blocks real users (embed challenges, harness pairing lockout). Limits are per address or per caller. | Partial | ≤16 live embed challenges per address per agent (`embed.rs` `CHALLENGES_PER_CLIENT`); pairing wrong-code cap per address under a 10× shared ceiling (`request_limits.rs` `pairing_keys`), commit `5b265e6`. The diagnostics browser-login route and its shared token cap were retired (test `retired_browser_login_route_is_gone_and_its_variables_are_ignored`). Gap: the daily new-account cap is shared by design (50 throwaway accounts pause sign-up for a day); website widget guests no longer count against it: they have their own per-address and per-agent daily caps and need an `Origin` header (`request_limits.rs` `widget_guest_admitted`, `embed.rs` `first_party_required`, 2026-12-11). |
| ANON-7 | Per-address limits apply to every request, including ones that reach the origin without Cloudflare's proof header. | In force | direct (untrusted) peers are limited by their own address; proxied requests without proof stay unknown (`request_limits.rs` `proven_client`), commit `5b265e6`. The Browser page's requests have a count of their own, ten times the API's (`address_lane`) |

### 3.3 Data isolation between users (DATA)

Moved to its own page: [3.3 Data isolation between users (DATA)](security-spec/data-isolation-between-users.md).

### 3.4 Agent tool permissions (TOOL)

Moved to its own page: [3.4 Agent tool permissions (TOOL)](security-spec/agent-tool-permissions.md).

### 3.5 Agent browsers (BROWSER)

Moved to its own page: [3.5 Agent browsers (BROWSER)](security-spec/agent-browsers.md).

### 3.6 Shared chats and members (SHARE)

Moved to its own page: [3.6 Shared chats and members (SHARE)](security-spec/shared-chats-and-members.md).

### 3.7 Source, build and deployment integrity (BUILD)

Moved to its own page: [3.7 Source, build and deployment integrity (BUILD)](security-spec/source-build-and-deployment-integrity.md).

### 3.8 Host actions and approvals (HOSTACT)

| ID | Requirement | Status | Evidence / work item |
| --- | --- | --- | --- |
| HOSTACT-1 | Every host-changing action runs only after a recorded decision or inside a live allow window; reads run at once. | In force | `build-service/host_helper.py:1-8,492-512` |
| HOSTACT-2 | Decisions come only from the admin Builds page (admin cookie + CSRF + Origin) or from root over SSH (`sudo buildctl host approve`), never from an agent's tool call. | In force | `administration/host/api/host_admin.rs:152-200`, admin router; `host_helper.py` `handle` (uid 0), `operator` |
| HOSTACT-3 | Boot and disk changes also need the host approval passphrase, set at the console and checked only by the helper. | In force | `host_helper.py:505-534` |
| HOSTACT-4 | Allow windows never cover boot, disk or no-undo actions and are capped at 24 h. | In force | `host_helper.py` defaults, `host_admin.rs:176-200` |
| HOSTACT-5 | A compromised app process cannot approve its own root actions or open allow windows: decisions and windows need a factor the app process does not hold (host passphrase, operator SSH, or a signed confirmation). Who may open windows is the root-owned profile's `window_openers` (`app` with the passphrase, `host` over SSH; production `host` only), and who may approve root-equivalent, boot/disk and grant requests is its `approvers` (same values), both enforced by the caller's uid. An empty passphrase is refused without counting towards the lock. | In force | `host_helper.py` `ACTIONS` `root`, `decide`, `allow`, `load_profile`; `tests/test_host_helper.py` `test_root_actions_need_the_passphrase_from_the_app`, `test_app_windows_need_the_passphrase_and_then_cover_root_actions`, `test_the_host_operator_route_is_root_only`, `test_window_openers_choose_who_may_open_a_window`, `test_approvers_choose_who_may_approve_root_requests`; broker tasks `helper-window-openers`, `host-window-page`, `helper-approvers`, `host-approvers-page`. Limit: the passphrase is typed into the app's page, so an attacker already in the app process can wait and capture it; the SSH route is the answer for that case. |
| HOSTACT-6 | Allow windows are visible on the Builds page with requester, scope and expiry, and are logged. | In force (logged) | helper log `event: allow`; UI visibility to confirm |

### 3.9 Host and network (HOST)

| ID | Requirement | Status | Evidence / work item |
| --- | --- | --- | --- |
| HOST-1 | Firewall default-deny inbound on IPv4 and IPv6; allowed: tailscale0, loopback, Docker bridges, established, UDP 41641. | In force | sec-host, 2026-11-20 (`ufw status` active) |
| HOST-2 | SSH: keys only, no root login, reachable only over Tailscale. | In force | `sshd -T`: `permitrootlogin no`; firewall restricts 22 |
| HOST-3 | Service metrics and admin ports listen on loopback or Tailscale only (cloudflared metrics 20241 local only). | In force | sec-host |
| HOST-4 | Unused network services are disabled (old build worker 8092, avahi). | In force | sec-host |
| HOST-5 | The tunnel token is a systemd credential, never on a command line or in a container. | In force | `webagent-development-tunnel.service --token-file %d/tunnel-token` |
| HOST-6 | `state/` is 770 `webagent:webagent`; `encryption.key` is not readable by `ar`. | In force | container review |
| HOST-7 | The operator account has no blanket passwordless root and is not in the `docker` group; routine release operations use a narrow account (`webagent-ops`) or specific sudo rules. | Target | `ar` has `NOPASSWD: ALL` and `docker`; Corrected 2026-12-07: the broker's main process runs as root (unit `webagent-build-development` sets no `User=`; its main PID is root), as do the host helper, host file, board, boot and local-models services; `ar` is the broker's configured `service_account` and source owner (`docs/host-administrator.md` section 0). Plan `trust-boundary` step 7. |
| HOST-8 | Config files under `/etc/webagent/` are readable only by root and the accounts that need them. | Target | `build-service*.json` 644 (no secrets); `webagent-ops` runs `buildctl`, which reads it, so a plain chmod could break releases. With HOST-7 in the Fable plan Plan `trust-boundary` step 7. |
| HOST-9 | Unattended security upgrades stay on. | In force | `unattended-upgrades` active |
| HOST-10 | Containers have CPU and memory limits so one runaway workload cannot starve the host. | In force | Since 2026-11-24 the API/loop run on weight shares (400/100/100, `builds.cpu_weight`), not hard caps; memory stays 2 GiB / 8 GiB (`docker update --memory`). See `docs/capacity.md` for the current values. |
| HOST-11 | App containers cannot open connections to the host's own addresses or to Tailscale peers; they reach host services only through the mounted Unix sockets. | In force | 2026-11-21 (trust-boundary step 2): `ufw allow in on docker0` removed (undo: `ufw allow in on docker0 comment containers`), so new docker0 connections to the host fall to ufw's default deny; Tailscale peers closed as in TOOL-15. A 32-minute log of new docker0-to-host connections (two app deploys included) found none before the switch. Checked after: both origins ready, a chat turn with a browser call, new SSH session. |

### 3.10 Abuse and capacity (ABUSE)

| ID | Requirement | Status | Evidence / work item |
| --- | --- | --- | --- |
| ABUSE-1 | Per-user and per-tier limits on concurrent runs, turns per run, model spend and storage, so open registration cannot take all run capacity. | Target | sweep H1 Plan `embed-and-capacity` step 3. |
| ABUSE-2 | Request bodies capped (2 MB API, 16 KiB webhooks) and per-address rate limits applied. | In force | auth review |
| ABUSE-3 | Limits on open live-update streams per user. | Partial | ≤32 open live views per user (`request_limits.rs` `stream_slot`, `chat.rs` `events`), commit `5b265e6` Gap (review R2): the notifications stream (`crates/modules/notifications/host/api.rs` `Sse::new`) takes no slot; add `stream_slot` there. |

### 3.11 Web content and UI (UI)

| ID | Requirement | Status | Evidence / work item |
| --- | --- | --- | --- |
| UI-1 | Strict CSP with `frame-ancestors 'none'`, `nosniff`, `no-store` on API responses. | In force | auth review |
| UI-2 | Markdown always through DOMPurify; plain text through `textContent`. | In force | skill "Rendering untrusted text" |
| UI-3 | User uploads are never served inline as active content (HTML, SVG) from the app origin. | Reviewed | sweep upload review; keep on every new download route |

### 3.12 File Manager outside the checkout (FILES)

| ID | Requirement | Status | Evidence / work item |
| --- | --- | --- | --- |
| FILES-1 | The File Manager reaches folders outside the checkout only through the host file service (`build-service/host_files.py`, socket `runtime/files/files.sock`). The service answers only uid 1100 (SO_PEERCRED), and every file operation needs a live `files_grant` for the signed-in administrator. A grant comes only from an approval with the host approval passphrase (on Host Admin or in the File Manager's own prompt; only the helper checks the passphrase), no allow window covers it, it lasts the time the approver sets (1 h by default, at most 24 h), and Host Admin revokes it without the passphrase. Each operation runs first in a child process as the operator account (its usual groups), so it has that account's file permissions; new files are `ar:ar 600`, new folders 700, edits keep owner and mode. The new text is complete on the disk before it takes the file's name, so a save that stops partway leaves the old file; the file keeps its owner, group, mode and access list. Another account's file is saved as root, also where the operator account may write it, and one with several hard links is refused, as is a file mounted singly; a container that mounts one file sees a save only once it is created anew (#495). An operation the account is denied runs as root only after the account's sudo password is confirmed (by running `sudo -S -k -v` as that account; the page asks for it in a popup, the password is never stored or logged), then without asking for 15 minutes, or at once while the account has passwordless sudo; 5 wrong passwords lock it for 15 minutes. App data (`state/`), sockets (`runtime/`), `/proc`, `/sys` and `/dev` are refused as well, and the checkout stays with the worker (`/live-checkout`). No link is followed: a path that goes through a link is refused for listing, opening and changing, and the answer names the real place. Every write, create, rename and delete is logged and shown on Host Admin. | In force | `host_files.py` `as_operator`, `host_helper.py` `files_grant`/`files_revoke`, `file_manager.rs` `host_files`; `tests/test_host_files.py`, `tests/test_host_helper.py`; commits `a7e5e5e`, `6ce6444` |
| FILES-2 | In-app agents never use the host file service, and only the File Manager may request its grants (an agent's or SSH request for `files_grant`/`terminal_grant` is refused); agent access outside the checkout would be a separate Administrator ability, off by default. | In force | `host_helper.py` `request`; sandboxed commands cannot open Unix sockets (TOOL-14); commit `1cb07c5` |
| FILES-3 | File Manager terminals need their own `terminal_grant` (same approval, time limit and revoke as FILES-1). Each is a login shell on a pseudo-terminal run as the operator account with its usual groups, like a login on the computer (`sudo` asks for the password in the shell). At most 4 per administrator; they close when the grant ends, after 30 idle minutes or on request. Opening and closing are logged; input and output are not recorded. | In force | `host_files.py` `Terminal`, `terminal_open`; `TerminalTests`; commits `035ce55`, `6ce6444` Review 11-21: the shell keeps the `docker` group, which is root without the sudo password; plan `trust-boundary` step 3. Fixed 11-21 (step 3): `terminal_drop_groups` defaults to `docker` (commit `0f7dab7`, `test_shells_drop_the_docker_group_by_default`); sudo stays and asks for its password, except while the development host gives `ar` passwordless sudo (HOST-7). |

The socket `runtime/files/files.sock` is reachable from the API container (rule 5.6): the File
Manager needs it to reach host folders and terminals, and it answers only uid 1100.

## 4. Multi-tenant and other hosted servers

A hosted deployment for other people must meet all **In force** requirements plus:

1. Ship signed, immutable images built elsewhere. No source mount, no build broker, no
   Codebase Admin, Host Admin or other Administrator abilities exposed to tenants.
2. One container, uid and volume set per tenant, or at minimum per-tenant directories that
   the app user of another tenant cannot open (DATA-5, DATA-7).
3. A per-tenant encryption key held in a KMS or systemd credential, not on the state volume.
4. Default-deny firewall, SSH only through a bastion or Tailscale, no passwordless-sudo or
   docker-group operator accounts (HOST-1, HOST-2, HOST-7).
5. Agent egress cannot reach the host's private addresses, metadata endpoints or other
   tenants' sockets (TOOL-15).
6. Per-tenant capacity and spend limits (ABUSE-1).

## 5. Rules for future work

1. **Cite the IDs.** A change that touches an area in section 3 names the requirement IDs it
   keeps, moves to In force, or affects, in its broker task summary or commit message.
2. **New routes** start inside `auth`. Adding a public route updates the ANON-1 inventory and
   names its own secret.
3. **New tools** declare a `default_policy` that is `require_approval` or `off` for members and
   visitors unless the tool only reads the caller's own data. A tool that changes agents,
   permissions, settings, other users or the host is never `allow` for anyone but an
   administrator owner, and never `allow` when web content is in the run (TOOL-13 target).
4. **New abilities** with host, shell, SSH, source or cross-user reach go in the Administrator
   group (TOOL-3, TOOL-4).
5. **New connections and credentials** are stored encrypted in the owner's store, never logged,
   never placed in model context (DATA-6), and used only by their owner unless TOOL/DATA-8
   says otherwise.
6. **Containers, mounts, sockets and capabilities** only shrink. Adding a mount, capability or
   socket to an app container needs an entry here with the reason.
7. **Tests** for every access rule cover both sides with two real accounts (allowed and
   refused), kept in the owning module.
8. **Accepted risks** are recorded in section 6 with who accepted them and when, rather than
   silently left.
9. **Keep this file current.** When a Target ships, change its status to In force with the
   commit and test. When a requirement changes, record the decision and date in section 7.

## 6. Accepted risks

| Risk | Accepted by | Date | Until |
| --- | --- | --- | --- |
| Closed for approvals and Auto: shared-chat writers could approve tools that use the owner's data and connections (SHARE-3). What stays: a joined person's requests use the tools their level allows without a question; staff's changing ones ask (SHARE-9). | User | 2026-11-20 | closed 2026-12-26; SHARE-4 stays a target |
| While an allow-all window the operator opened (with the passphrase or over SSH) is live, the app process can run root-equivalent host actions under it; windows may last 24 h and cover all requesters (`session: "*"`). | User (trust-boundary D1) | 2026-11-21 | — |
| SSH listens on all interfaces; the firewall restricts it to Tailscale. | sec-host recommendation | 2026-11-20 | — |
| A compromised worker process can still write the checkout's `.git` (config, hooks) and so reach `ar` at the next Git command (BUILD-10). | User (option c) | 2026-11-21 | trust-boundary step 5 |
| With a File Manager grant (up to 24 h), the File Manager and its terminals can do anything the operator account can, including the live checkout without a broker task and root through sudo (the sudo password, typed in the page, passes through the app process) (FILES-1, FILES-3). | User | 2026-11-21 | — |

## 7. Work items and decision log

Moved to its own page: [7. Work items and decision log](security-spec/work-items-and-decision-log.md).
