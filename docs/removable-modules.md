---
status: product
summary: Removable module lifecycle
covers: crates/modules/extensions/host/modules.rs, crates/modules/extensions/src/record.rs, crates/modules/extensions/src/health.rs, abilities/Core/automation/service/*, src/plugin_packages/outbound_notifications/main.rs, src/plugin_packages/outbound_notifications/package.json, web/admin/pages/modules/modules-page.js
---

# Optional service modules

Automation and Outbound Notifications are independent executable packages. Automation is
an ability package in `abilities/Core/automation`; Outbound Notifications' source lives under
`src/plugin_packages/outbound_notifications`. The core binary contains the scoped host
protocol, not the scheduling or webhook engines.

Automation installs in place: an administrator's install writes a host activation marker
(`modules/activation-automation.json` under the state root; `automation_lifecycle` in
`crates/modules/extensions/host/modules.rs`), and nothing is copied. For Outbound
Notifications, explicit administrator installation copies a fixed reviewed distribution into
the installation's data-root plugins/services folder (/state/plugins/services in
the containers, overridable by V3_MODULE_ROOT). Both API and loop share that
installation directory; app source permissions are never widened. Startup never
installs a missing package. Re-enable requires its last reviewed installation
identity; changed or unregistered directories require explicit reinstallation.
Installations can omit either service. Admin > Modules (`#/admin/modules`) controls installation;
package-owned pages appear in the main catalog only while available.

The host sends bounded protocol-1 JSON frames with server-authored caller,
agent, generation, settings, activation cursor and dispatch authority. Packages
return state transitions and work proposals. They never receive encryption keys,
raw session databases or arbitrary SQL access. Model context receives at most
16,000 bytes of UTF-8 source evidence with an explicit truncation marker; full
remembered state remains sealed. External event payloads and
remembered state become bounded untrusted evidence, never approval authority.

User-owned module_state documents are always sealed. Atomic occurrence receipts
commit with ordinary message/run/manager admission. Module generation, effective
access, policy, chat and quota fences apply to new and recovered work.
Package lifetime leases protect in-flight dispatch from administrative removal.

Disable and uninstall withdraw new work. Definitions and receipts are retained.
A new installation generation deactivates retained definitions; explicit resume
starts future recurring ticks or a fresh event cursor. Uncertain external effects
remain recorded and are never silently replayed.

### What the record keeps

Each account has one record per package, at most 3 MB. Every write first trims it
(`webagent_extensions::record`), so an account over the limit because of the receipts or
finished runs below recovers with its next change:

- Request receipts: the newest 256, for both packages. Automation receipts keep no copy of the
  prompt or the remembered state. A receipt only answers a repeat of the same request.
- Finished automation runs: the newest 300 and each automation's newest 20 stay, and those of
  deleted automations go. Older runs scheduled today (UTC) stay without their event data, because
  the daily cap counts them. Above 2 MB all finished runs lose their event data; if
  that is not enough, only the newest 300 stay, without the 20 per automation.
- Never removed: automations themselves (prompt, remembered state), unfinished runs, and runs the
  host still tracks (`admission_results`, `pending`). So the texts of very many
  automations, active or ended, can still fill the record; deleting some frees it.

## Public interfaces

- GET /api/v3/admin/modules lists reviewed distributions and availability.
- POST /api/v3/admin/modules/{id} accepts install, enable, disable or uninstall.
- GET /api/v3/modules/{id}/status returns bounded availability.
- POST /api/v3/modules/{id}/call accepts action, args and client_request_id.
- Package UI assets are authenticated fixed local files.
- Automation tools use the normal model capability and approval path. Critical tools an
  automation needs are approved once, on the card of the call that sets it up
  ([critical-tool-guard.md](critical-tool-guard.md), "Tools approved at setup").
- An automation call the package refuses returns `rejected` with `no_effect: true` and its
  reason: nothing was stored, so the agent can correct the call. When Automation is switched off
  for an agent, the refusal says so and where to switch it on (the agent's Abilities page) or to
  ask its owner, and the Automations page shows that notice for the agent's manager before the
  form is filled in.

The modules use revisioned operations and request receipts. Destinations
are explicit; `existing_chat` without a `session_id` is the chat of the call, and remind_me names
its originating chat. Cron uses five fields and an
IANA timezone. Repeated DST times fire once; nonexistent times are skipped.
Missed recurring ticks during downtime are skipped. Overdue one-shots fire once
unless expired. Work serializes per definition; distinct event occurrences use
bounded queues. Retries default off and require reconciled prior effects.

A due time whose message the agent owner's catalog switch refuses (docs/model-assignment.md) is
cancelled with that page's neutral sentence as the definition's last error (never why, whoever pays) instead of being tried again every tick;
the definition stays active for its later times. A one-time definition has none: it is paused with its
time kept, and Resume runs it. The next admitted occurrence clears the error.

A tick acts only on active definitions its gates let through, checked fresh on every tick: the
agent's access, its automation settings (recurring schedules, event subscriptions, approval), and
for Main Notes definitions the agent's Main Notes being on in the same chat. The next deadline
counts only those definitions, so a blocked one cannot keep the account re-ticking (broker task
automation-gated-deadline). A definition its agent's access or settings stop shows
`agent_not_allowed` as its last error on the Automations page until it can run again. Its
schedule is kept: once unblocked it runs on the next tick, within the 60 s fallback or at once
on a wake. A missed one-shot then fires once; a recurring one skips the time it missed while
blocked and continues at its next scheduled time, as after downtime (the first tick that lets it
through sees `agent_not_allowed` still set and does not queue the past time; a time that falls due
between the unblocking and that tick, at most 60 s, is skipped too).

When the account record of an agent's owner cannot be read (docs/account-databases.md, "An account
that cannot be read"), nobody knows what the agent allows. Its automations are then **held**: they
stay on, show `agent_owner_unreadable`, run nothing, and hold up none of the person's others. What
they miss is kept:

- A watch keeps its own position in the person's events (`held_seq`). Once the record is repaired it
  reads from there, one page per tick, until it has caught up with the account's position. Events
  from the hold itself (up to `held_until`) beyond its daily limit or its full queue wait for a later
  tick instead of being dropped; later ones are dropped beyond them as usual.
- A missed one-shot runs once. So does a missed recurring time, also after a restart during the hold.
  It is skipped, as after any downtime, only when the first tick after a start lets it through.
- A change of Main Notes on an agent that was deleted meanwhile is passed over.
- A watch whose end date passes meanwhile ends, without what it missed.
- Events are kept for 30 days. After a hold that lasts longer, a watch can be paused with
  `event_gap`; that stops no other automation.

A database that does not answer is no damaged record: then the whole tick ends and is tried again.

The loop ticks an account's automation again at its next deadline, one second after a change,
and at most every 60 s otherwise (`webagent_extensions::health::delay`). A deadline the tick
leaves in the past (due but neither run nor rescheduled) waits one second, so a schedule due
behind it runs at most one second late; before broker task automation-overdue-wait it waited
1 ms and re-ticked the account without pause.

Outbound webhooks use HMAC-SHA256 signing and stable delivery IDs. Receiver
addresses must be public HTTPS destinations, with DNS resolution pinned and
redirects disabled. External delivery is at-least-once; receivers deduplicate IDs.
Delivery claims commit before transport and are separate from agent execution.

Unported source/channel/scheduler/clone/device implementations are reported
unavailable. Their versioned adapter contracts do not establish live support.
The ability remains partial until the applicable authenticated acceptance passes.

Index: docs/index.md — generated at release from this file's front matter; set status or summary at the top instead.
