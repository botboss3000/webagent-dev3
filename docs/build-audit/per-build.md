---
status: living
summary: One build's own audits — the switches "Audit before release" and "Audit after release", what the card shows, and handing an audit to an agent outside the app
covers: crates/modules/administration/host/api/build_audits.rs, web/admin/pages/builds/build-audits.js, web/admin/pages/builds/build-audits.browser.test.mjs
---

# One build's audits

The Auditors setting (`docs/build-audit.md`) decides for every build. On a build's card an administrator can decide otherwise for that build alone, see how each audit went, and hand the audit of a live release to an agent outside the app.

## The two switches

In the card's **Controls**, and in the chip's right-click panel, until the release is live. Each starts where the Auditors setting puts it.

- **Audit before release.** On, this build waits for the auditor's verdict before it goes live, also while the auditors are off or on Report only; findings, send-backs, disputes and questions work as under Blocking. Off, it goes live without one. A release that already waits or builds gets its audit at once (`Broker._audit_open_for`), and an audit that ran and was turned off is `skipped`; turning it on again starts a new one.
- **Audit after release.** On, the auditor reads the release once it is live and committed, as **Audit now** does (`docs/build-audit/late-audit.md`). Off, it gets no automatic late audit either. Not set, only the automatic late audit applies: under Blocking, a release that went live without a verdict.
- **When it is refused**, with the reason on the card: the release is live or going live (`audit_gate_closed` on the job), its broker part is installed already, it is being built together with others, or the build has no task.
- **Where it is kept.** `audit_choice` on the task: `{"pre" | "post": {on, by, at}}`. `audit_on`, `audit_agent` and `audit_known` in `build-service/host.py` ask it first and the setting second. Once the release is live and committed, `_audit_settle_choices` moves it to the job, so the task's next release starts from the setting again. A repeat after a failure or a send-back keeps it.
- **Who.** Administrators on the Builds page only (`v3_build_audit_switch`); `buildctl` cannot. Who changed a switch and when is shown there and never to the building agent.

The agent is the one the setting names in any mode, else `build_auditor`.

## What the card shows

One line per audit: on or off (for a finished release what held at its release, `audit_setting` on the job; older releases say it was not recorded), the result, how often an auditor ran, send-backs and faults (withdrawn ones are not counted). Resting the pointer on a line or pressing it shows who set the switch, who judged, the auditor's last message with a link to its chat, and each fault with its issue and whether that is open. `v3_build_audit_card` gives the switches and `AuditStore.release_audits`; the app adds the messages and the issue states (`GET /api/v3/admin/builds/{job_id}/audits`).

## Hand over audit

In the Controls of a live release. It copies one text for an agent outside the app, in this order:

1. The guidance of the auditor's `postbuild` mode as last saved on the agent; the shipped text when it has none.
2. The message the app's auditor would start with, from the same code as Audit now.
3. How to do it from outside: read-only git commands for this commit, and the command that records the result (`OUTSIDE_GUIDE` in `build-service/audit.py`).

The audit is marked `handed` and starts no auditor of the app; pressing again gives the same audit until its result came. The outside agent records it once with `buildctl audit AUDIT_ID --outside FILE --by "NAME"`, where FILE holds `verdict` and `findings`. It is checked like any verdict and holds nothing. The card says who did it, and each proven fault with a harm becomes an issue.

## The user's request

Every release keeps what it was made for, also while the auditors are off (`Broker._audit_kept_words`): a local task's stored requests (`user_requests` on the job), or the messages its finish cited with up to 12 other recent ones (`audit_request`). Audit now, the audit after release and the handover judge by them. Older releases without them are judged by the task's summary.

Tests: `PerBuildAuditTests` in `tests/test_build_audit_wiring.py`, `web/admin/pages/builds/build-audits.browser.test.mjs`.
