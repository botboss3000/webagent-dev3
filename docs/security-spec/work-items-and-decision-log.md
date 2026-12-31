---
title: "7. Work items and decision log"
status: living (cite requirement IDs)
summary: "7. Work items and decision log, a part of Security specification"
index: false
---

# 7. Work items and decision log

Part of [Security specification](../security-spec.md).

## 7.1 Open work

Designed in the 2026-11-21 planning window. The plans are operator notes on the T480 control
project under `work/security-audit/plans/`; each names its files, tests, broker tasks and the
decisions the user must make.

| Plan | Requirements it builds |
| --- | --- |
| `trust-boundary.md` | HOSTACT-5, DATA-5, BUILD-3/4/5/8/10, HOST-7/8/11, BROWSER-8, FILES-3 gap, sweep L11 |
| `tool-rules.md` | TOOL-4/6/7/9/10/13, BROWSER-4/5, BROWSER-2 gap |
| `sharing-and-credentials.md` | SHARE-3/4, DATA-8/9, sweep L1, L3 (test only), L5, L7 |
| `embed-and-capacity.md` | AUTH-9, BROWSER-7, ABUSE-1; L10 recorded as accepted for this host |

Small fixes from the review of shipped work, not in a plan: AUTH-11 (sign-in queue), ABUSE-3
(notifications stream slot). The ANON-6 browser-login fix became moot when that route was retired.

Build order across plans: trust-boundary steps 1-3 (close the three paths to root), tool-rules
step 1 (the approval floor), embed-and-capacity step 1, sharing step 1, then the rest.

## 7.2 Decisions

- 2026-11-20: Audit baseline written. Host hardened (sec-host). Agent browser page limits
  shipped (`233a9b6`). Anonymous build status closed and the public Broker card page removed
  (`bd30aa60`, `acc1ef0`). User accepted the shared-chat member risk and the operator allow
  window (section 6). Tool code is compiled in; the open question is classification, not the
  tools' code (TOOL-4).
- 2026-11-20 (night): batches B–F. Shipped: `5b265e6` (AUTH-5/6, ANON-6/7, ABUSE-3, media slots
  per user), `76b0fe6` (Git 443 only), `642e192` (TOOL-12). Host: app container network fence
  (TOOL-15), CPU limits (HOST-10), supply-chain scanner repaired (BUILD-8), two inactive `muse-*`
  sudo files deleted. Deferred with reasons: BROWSER-8 (needs `module:broker`), HOST-8 (`webagent-ops`
  reads the config), L10 origin timeouts (origin is loopback/Tailscale only behind cloudflared),
  L3/L5/L7 (latent or mitigated; Fable). Assumptions to review: login queue allows two of the
  longest delays; 16 live embed challenges per address; 32 live views per user; media share is half
  the slots; Tailscale left reachable from containers; CPU limit 4 per app container.
- 2026-11-21: File Manager outside the checkout restored here after the B–F status update dropped
  it (FILES-1..3). File operations now run as the operator account instead of root (new files
  `ar:ar 600`); grant time is set at approval (default 1 h, maximum 24 h); terminals added with a
  separate grant.
- 2026-11-21 (planning window): four plans written (section 7.1). Review of the shipped fixes
  corrected ANON-6, ABUSE-3, BROWSER-2 and FILES-3 to Partial and added AUTH-11, DATA-9, BUILD-10
  and HOST-11. Decisions taken without the user, to confirm: containers lose access to Tailscale
  addresses (TOOL-15), since SSH Control is not built; SSH Control joins the Administrator group
  before it is built; sweep L3 is treated as mitigated by the command sandbox (a test is added);
  L10 is accepted for this host and becomes a hosted-server requirement. Still open for the user:
  the decision lists at the end of each plan.
- 2026-11-21 (evening): the user answered every plan decision (unified plan sections 8 and 9).
  Trust-boundary step 1 shipped (HOSTACT-5): app approvals of root-equivalent actions and
  windows opened from the page need the host passphrase; root over SSH lists, decides and opens
  windows (`sudo buildctl host ...`); the root-owned profile's `window_openers` chooses who may
  open windows (development `app` and `host`, production `host` only). Windows still cover root
  actions (D1), recorded in section 6.
- 2026-11-21 (night): trust-boundary steps 2 and 3. Containers lost access to the host's own
  addresses and to Tailscale peers (HOST-11, TOOL-15); the plan's DOCKER-USER rule alone did not
  close Tailscale, so a mangle-table rule was added. File Manager terminals lost the docker group
  (FILES-3). The read-only `.git` half of step 2 was deferred to step 5 (BUILD-10 gap accepted).
- 2026-11-24 (stream D5): the API runs with no added capabilities and a read-only checkout, and the
  API and loop mount only the socket folders they use (BUILD-3, BUILD-4); both now In force while the
  worker container is on. The diagnostics database moved out of the checkout. D6 (slimmer images)
  and D7 (worker as a release role) are not started.
- 2026-12-05: AUTH-9 widened by owner decision. Widget credentials may `PUT` a conversation's
  mode and model (Chat options panel); `GET /sessions/{id}/mode` stays refused. Administrator
  sign-ins stay refused, `embed::scope_request` still binds the conversation to the widget's
  agent, and the handlers accept only that agent's modes and connected models. Accepted risk: on
  an agent that offers Auto, a visitor can run its tools without approval.
- 2026-12-07 (owner decision): administrator agents may run the broker's dependency preparation
  (`prepare_dependency_cache`, `dependency_cache_status`) and the two failed-release retries, which
  were local-operator only (BUILD-6 per-action grant, TOOL-3 admin-only tool). Preparation changes
  only broker-held images, never the host or a running container; it needs an owned task but no
  `module:broker` claim (unblocks BROWSER-8), one runs at a time, and a forced refresh from the app
  is refused while the bases are under a day old. No approval prompt for administrators: the
  release that consumes new bases still runs the full suite (BUILD-8 is not yet a gate). Checkout
  Git, capacity and sidekick actions stay operator-only (BUILD-10, HOST-7). Host history: `/etc`
  is tracked by etckeeper (installed the same day, see `docs/host-administrator.md` section 5); the
  root LVM volume group has no free space for snapshots, and `packages_upgrade` keeps its saved
  package list as the only undo for package versions.
- 2026-12-15 (docs audit, checked against code): AUTH-9 In force (administrator widget
  sign-ins refused by `embed::administrators_refused`; the Auto risk stays accepted). ANON-6's
  browser-login gap closed with that route's retirement. BUILD-8 scans `web/vendor`. ABUSE-3
  stays Partial: the notifications stream still takes no `stream_slot`.
- 2026-12-21: GitHub PR 7 ported (broker task `security-pr7-app`). An element card's request counts
  as clicked only when focus moved into its frame in the last 5 seconds (one click, one
  request; `artifact-element.js` `clickGate`), and turning a UI preview on or off also needs the
  user's press of Confirm in a strip the app draws below the frame (since #459: opening one needs
  the Open button there, and closing its tab ends it). Uploaded content goes out with
  `served_media` (`files/src/uploads.rs`): HTML, script, style and XML text is sent as plain
  text (UI-3). The CSRF token is compared in constant time (AUTH-3). Passkeys belong to the host
  of the configured public origin (`V3_PUBLIC_ORIGIN`), falling back to the request host only
  when none is set. Revoking a sign-in record that names no owner no longer matches the
  administrator. Both egress tables refuse NAT64 (`64:ff9b::/96`) addresses. Secure deployments
  (`V3_SECURE_COOKIE` not `false`) send `Strict-Transport-Security: max-age=31536000`.
- 2026-12-24: AUTH-9 widened by owner decision (2026-12-23). Session and message actions a widget
  credential was refused outright now follow the agent's controls for the person's member level,
  guests included, as in the app (`docs/web-chat-config.md`, "Controls per member level").
  `website_actions: false` in `config/web/chat-controls.json` refuses them all again. The same
  controls bind the app's own routes, and costs, model names and context figures are left out of
  what a person without those controls is sent. Reviewed independently before release.
- 2026-12-27: AUTH-9 widened by owner decision (2026-12-26), SHARE-10 added. A widget credential may use
  eight more routes: links of a chat, letting joined people invite, People messages, taking somebody out
  and the answer to the agent's request for staff. Staff may join website chats by the same rules as the
  app's (SHARE-7, SHARE-8). A failure while a widget request's access to its chat is checked is now answered
  as a failure, never as a refusal, so the widget does not take it for a removal.
- 2026-12-30: AUTH-9 widened by owner decision (audit fix, task session-sections). A widget credential may
  un-archive its own chat (`POST /api/v3/sessions/{id}/unarchive`), gated by the same `Action::Archive`
  member-level control as archive in `website_action`, so a visitor can undo an archive from the shelf's
  Archived section. The session `settled` mark uses the existing `Action::Dismiss` control, and a
  settled-only PATCH reaches an owned archived chat through `scope_request`'s lifecycle path.
  The user confirmed on 2026-12-30 that website visitors may bring back their own archived chats.


Index: docs/index.md — generated at release from this file's front matter; set status or summary at the top instead.
