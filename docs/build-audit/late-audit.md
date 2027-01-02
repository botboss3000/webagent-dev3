---
status: living
summary: Audits of releases that are already live — the automatic late audit of a release nobody judged, and "Audit now" on a build's card
covers: web/admin/pages/builds/card-controls.js, web/admin/pages/builds/builds-chip-menu.browser.test.mjs, tests/test_build_audit_wiring.py
---

# Late audit

A release that goes live without a pre-build verdict is audited afterwards (`AuditStore.unaudited`: its newest pre-build verdict timed out, because the auditor crashed, was too slow, never started, audits were paused, or the user let a release go that waited for them). It never holds, reverts, moves or sends back anything.

- **When.** `_audit_released` asks `_late_audit_launch` for the brief and `mark_deployed(late=…)` stores the audit as `postbuilding` with `late_audit` `waiting` and one pending `postbuild` launch. The first try comes an hour after the release (`LATE_TRY_SECONDS`), or at once when any real pre-build verdict shows that audits work again (`late_due_now`); then hourly, each try a new launch row (the app keys the chat by launch id), until 24 hours after the release (`LATE_AUDIT_SECONDS`), when it becomes `never`. A crashed or slow try waits for the next one (`_late_next`); the short retries do not apply. A release whose pre-build stage is unassigned, or that has no pre-build verdict at all, gets none, nor does one whose card has its own switch for the audit after release.
- **Who.** The current pre-build auditor in its `postbuild` mode, with the same requests, decisions, later messages and settled findings, every changed path of the release, and the section "This release is already live" (`LATE_SECTION`). One late audit runs at a time, beside the three blocking auditors, and takes none of their places (`_late_audit_handout`, action `pending`); it never stops the automatic reruns (`open_launch_count`). A release whose draft is gone (no `baseline.tar`) is never audited; the artifact pruner keeps the draft while a late audit waits or runs, at most 26 hours. The brief reads the draft and its diff, so it is written in a short thread outside the broker lock (`_late_audit_brief`; every read of the audit store happens under the lock first); until then the launch holds a placeholder and is not handed out. A brief that fails ends the late audit as `never`; a placeholder older than 10 minutes (`LATE_BRIEF_STALE_SECONDS`, a broker restart or a lost thread) is written again once, then the late audit ends as `never`. A task the broker no longer knows, or whose draft is gone, ends as `never` at once (the broker's task table keeps closed tasks, so in practice only the draft can go).
- **Verdicts.** Only `pass` or `revise`; `ask` and `stop` are refused with "Not recorded: a late audit answers only pass or revise; nobody is waiting for it." Either ends it: `faults` when a finding is unmet, harmful and `proven`, else `passed` (a pass may hold `unclear` findings; the pages say "no proven fault", never "passed"). No card, send-back, fix round or message to the builder or the operator board.
- **Faults.** Each proven fault gets the audit's next finding number and becomes one bug entry in the issue tracker (`pending_feedback`, signature `late-audit:AUDIT#N`, priority high for security or data loss), filed once (`feedback_filed` with `AUDIT#N`). A builder who disagrees closes the entry as not a fault and names the code line or request that proves it. Administrators see the Steward problem "Late audit found a fault in a live release" (`late_audit_fault`, `_late_audit_incidents`) for 7 days or until cleared; it starts no Steward run.
- **The words** on the release job (`late_audit`, copied by `_late_audit_sync`): `waiting`, `running`, `passed`, `faults`, `never`, and `handed` for one given to an agent outside the app (`docs/build-audit/per-build.md`). A new release of the same task sets a waiting or running one to `never`. Report-only audits get none.
- **Known gap.** An install let through because the broker could not be reached has no pre-build verdict row, so it is not audited late and not listed.

Tests: `tests/test_build_audit_wiring.py` (`LateAuditTests`), `tests/test_artifact_prune.py` (`LateAuditDraftTests`), `tests/test_builds_dashboard.py`.

## Audit now

**Audit now** in the Controls of a finished release's card, and in its chip's right-click panel, starts the same kind of audit when an administrator asks for it
(`POST /api/v3/admin/builds/{job_id}/audit-now`, broker request `v3_build_audit_now`, `Broker._audit_now`). Differences from the automatic one:

- **Any release that has a commit**, also one an auditor already judged. A check, a failed job and a release without a commit are refused.
- **Also while the auditors are off.** It uses the agent the setting names as `prebuild`, `report` or `auditor` (the one the Builds page keeps while Off), in that order, else `build_auditor`.
- **It reads the release's commit** (`_commit_changes`), not the draft, so an old release works and newer work on the task does not show.
- **An audit of its own** (`AuditStore.open_asked`, column `asked_commit`): the task's own audits and its next release never meet it. It judges the
  requests the release was judged by, else the ones kept with the release or the task, else its summary.
- **Starts at once**, one at a time with the other late audits; a try that fails is repeated hourly for a day. While one waits or runs for
  a release, a second is refused; afterwards it can be asked for again. An
  automatic late audit that only waits ends (`never`) and makes room for it; one that runs does not.
- The job carries `late_audit_asked` beside `late_audit`, so the card says that the audit was asked for. The newest late audit of a release is shown.
  The Performance page counts asked audits neither as releases nor under "Late audits".

Tests: `AskedAuditTests` in `tests/test_build_audit_wiring.py`, `web/admin/pages/builds/card-controls.test.mjs`.
