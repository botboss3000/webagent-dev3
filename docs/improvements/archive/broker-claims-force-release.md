---
status: done
summary: Archived, resolved. An orphaned broker task kept its claims; take_over and admin abandon fixed it.
---

# Broker Claims Force Release

## Status

Resolved (2026-12-09, broker task `takeover-anytime`)

## Resolution

- `build-service/ownership.py`: added `reclaim()` (atomic owner/heartbeat reclaim preserving draft, scopes, revision, epoch; bumps epoch and audits).
- `build-service/host.py`: `abandon` accepts admin `task_id + reason` without `task_key` (resolves unique label/key); refuses with structured blocker when active/live-effect jobs prevent settlement; releases claims and reports released scopes. Added `take_over` action for same-owner/admin: reclaims orphaned settled task, preserves draft/claims, renews heartbeat, reconciles base against current source, reports promotion conflicts before check/finish. `_owned()` allows same authenticated principal/admin to remove session-friction.
- `abilities/Administrator/host_admin/tools/build_work/build_work.tool.json` and `build_work.skill.md`: expose `take_over`, simplify admin abandon/recovery guidance.
- 2026-12-09 (`takeover-anytime`): the owner or an administrator may `take_over` at any time with no
  stall wait; the reply carries `warning` when the task had a heartbeat in the last two minutes. The
  two-hour automatic claim release (`orphan_release_seconds`) was removed: stalled tasks keep their claims
  until taken over or abandoned. A waiting task's `reservations` row lists `blocked_by` (holder, session,
  state, `idle_seconds`, `clear_with`). Administrator `take_over` through `build_work` was always refused
  (argument-set mismatch); fixed.
- Queued-edit reapply after release was already covered by queue-rebase (`apply --wait`); verified
  2026-12-09 with a deliberately stalled task: abandoning it applied the waiting task's edit, rebased.

## Category

Broker recovery / claim ownership / workflow friction

## Symptom

An orphaned broker task retains file claims after its heartbeat lapses. A replacement task cannot reserve those files, and the caller has no direct, identity-safe way to force-release or recover the orphaned task.

## Evidence

- Task `composer-corner-safe-inset` (`403a57a492b6def199df4cd6d869bdb376c9a82e36ec18c35ed525b1f393c850`) became orphaned while implementing the explicit rounded composer clip.
- The orphaned task retained claims on:
  - `web/chat/composer/composer.css`
  - `web/chat/chat-config.browser.test.mjs`
- `build_work finish` returned: `Active matching ownership required: task is orphaned, its heartbeat lapsed and the broker dropped its claims; begin a new task.`
- Replacement task `publish-composer-rounded-clip` (`daa5fa5d3c45ef817804febc64442fd8deb4fc4fc84063ccbd8689449f43d357`) could not reserve either path.
- The replacement task was queued with `build_work wait`, but it could not proceed until the orphaned task's claims were released or the task was recovered/abandoned safely.
- An administrator-style abandon attempt required exact task ID, exact task key, and reason. The visible caller context did not expose a caller-safe operation that could perform the equivalent cleanup for the caller's own orphaned task.

## Why the Claims Are Needed

- Broker claims prevent two tasks from editing or releasing the same source paths concurrently.
- They preserve the ownership boundary between an isolated draft and the live checkout.
- Releasing them blindly could discard an unreconciled draft or allow a replacement task to overwrite another session's work.

## Why the Claims Could Not Be Released Safely

- `finish` requires active task ownership and refused to operate on the orphaned task.
- Beginning a replacement task did not transfer or release the orphaned task's draft or claims.
- `wait` queued work behind the claims but could not confirm when or why the claims would expire.
- `abandon` is administrator-only for the visible task state and requires exact task identity fields that ordinary recovery did not present to the caller in a usable form.
- A global or blind claim purge would be unsafe: it could lose the verified draft or affect another owner's work.

## Root Cause

Unknown. The broker heartbeat/claim-recovery path lapsed without a completed handoff or recoverable ownership action. The broker exposed orphan state and exact claims, but no caller-safe, identity-complete recover-or-abandon path for the task.

## Code Locations

- Broker task lifecycle and claim ownership in `build-service/`
- `build_work` actions `finish`, `wait`, `reservations`, `reserve`, `recover`, and `abandon`
- Orphaned task state reporting and task heartbeat handling
- Blocker-board and claim-grant notices

## Proposed Fix

Add a safe orphan recovery path:

1. When an owned task becomes orphaned, retain a caller-recoverable task key and provide exact `recover` arguments from `reservations`. The recovery action must support same-owner takeover of the orphaned task in the same session or by another session for the same authenticated owner.
2. Let an owner abandon their own orphaned task through a normal `abandon` action without requiring guessed administrator task-key fields.
3. When `reservations` is blocked by an orphan, name the orphaned task, blocked paths, and the safe action available to the caller or administrator.
4. Make `wait` distinguish an active lease, an orphan awaiting recovery, and a claim that requires administrator abandonment.
5. On safe claim release, requeue or reapply the replacement task's exact draft edit instead of asking the caller to manually reimplement it.

The takeover operation must preserve the orphaned task, its draft, revision, epoch, and file claims. It must acquire a fresh heartbeat, reconcile the task base against current source, report any promotion conflict, and only then allow `check` or `finish`. Cross-owner or cross-team takeover requires explicit administrator authorization; it must be separate from same-owner recovery and must never silently adopt another owner's draft.

Do not provide a blind global purge or permit another session to abandon or adopt a writer's task.

## Acceptance

- A caller can recover or take over their own orphaned task without guessing exact broker fields.
- Same-owner takeover preserves the draft and renews ownership with a fresh heartbeat.
- Another owner can take over only when the broker is given explicit administrator authorization.
- A replacement task receives the orphan task identity and blocked paths.
- Claim release either requeues the replacement edit or reports a preservable conflict explicitly.
- Administrator-only cross-owner takeover and abandonment are stated as authorization requirements, not as automatic claim expiry.
- No cross-session draft or claim can be released or adopted without matching ownership and explicit same-owner recovery or administrator-authorized takeover semantics.

## Release Lane

Broker recovery and claim lifecycle changes in `build-service/`, followed by host broker installation and a broker release. The live `build_work` skill text may also need to match the new recovery/abandon behavior.

## Pitfalls

- Do not clear claims that still own an unreconciled source draft.
- Do not conflate claim expiry with successful source recovery or publication.
- Preserve queued replacement edits and reconcile them against current source.
- Do not expose or reuse session IDs as broker task identity fields.
- Do not treat session transfer as cross-owner authorization; sessions are handoff carriers, while ownership remains the authenticated owner or an explicitly delegated team/account.

## Completion

Completed 2026-12-09 (broker task `takeover-anytime`); archived 2026-12-10.

Back to [improvements](../README.md) · [documentation index](../../index.md).
