---
status: done
summary: Archived, resolved. An open task's promotion conflict had no working reconciliation.
---

# Broker: an open task's promotion conflict has no working reconciliation

Found 2026-12-08 in session "Chat Options Context Control Move" (broker task
`composer-context-ring-options`, id `7f43df61…`). The task held 18 scopes
(`config/web/chat/chat-footer.json`, `web/chat/composer/*`,
`web/chat/controls/{chat-options,context-summary,registry.js}`,
`web/chat/header/header.js`, four docs). All edits were in the draft, a full
`ui_test` passed on digest `bbaccbf2…`, and then one promotion conflict blocked
the release for the rest of the session. Suggested order: 1, 2.

## 1. A promotion conflict on an open task cannot be resolved

- **Status:** resolved 2026-12-09 (broker task `promotion-merge`): non-overlapping line changes merge (`git merge-file`; rollback stays strict); an open task's conflict reports `unblock: edit_draft` and `can.reopen: false`; reopen/synchronize redesign not needed
- **Category:** broker lifecycle, workflow friction (cost: one complete release plus a re-apply of every edit)
- **Symptom:** `finish` returns `status: "conflict"`, `promoted: false`, one
  `synchronization.conflicts` entry, `unblock: "reopen"` and
  `can: {abandon: true, reopen: true, proceed: false, synchronize: false, cancel: false}`.
  `reopen` then refuses because the task is open. `recover` renews the heartbeat
  but does not rebase the base, so the same conflict is returned by every later
  `finish`. Nothing in the skill's recovery list applies: `reconcile` is only for
  an uncertain effect (none occurred), `rebuild_checkout` needs a `preflight`
  digest (and preflight crashes, item 2), and `abandon` throws the draft away
  and requires re-applying all 18 scoped files on a new task.
- **Evidence:** finish on inputs
  `bbaccbf27e77b67d5efc60326c8c3cca89a2cb5371738ef4f4fa1d0ea0ecc0db`;
  releases `4adf6d68-e8f2-4bfc-85bc-4ce6c8130b42` (failed fixture) and
  `d9933aae…`/`3f829acf…` (completed checks) all `effects_started: false`.
  Conflict entry: path `web/chat/composer/composer.js`, `kind: "modified"`,
  `base_sha256: 183dcabf…`, `live_sha256: 81c31f7e…`,
  `task_sha256: 80572343…`; `synchronization.digest: d416a194…`.
  `reopen` with revision 33, epoch 1, request_id
  `reopen-composer-conflict-1208` returned: "Cannot reopen: task is open,
  latest job None is None; reopen needs a closed task whose release failed or
  was cancelled before any deployment effect, otherwise begin a new task" —
  even though `finish` had just reported three terminal release attempts.
  `recover` (revision 35 → 36) returned `workflow: "recovered"`,
  heartbeat renewed, `inputs_sha256` unchanged; a later `finish` on
  `bbaccbf2…` returned the identical conflict with the same digest.
- **Impact:** the task's draft already contains the live file plus its own edit
  (the live change was adapted into the draft), so a three-way merge would be
  clean; the broker refuses on base mismatch without attempting one. The only
  path left is abandon + begin + re-apply, and it discards a task whose checks
  already passed.
- **Root cause (assumed):** `finish` compares the draft's recorded base with
  live source and refuses when they differ, even when the draft is a descendant
  of live. The `synchronize`/`proceed` decisions exist only for a paused job,
  not for this conflict, and `reopen`'s handler requires `state != open` while
  the reply's `can.reopen` ignores that.
- **Code locations:** `build-service/host.py` finish/promotion-conflict path and
  `reopen` handler; `build-service/ownership.py` recovery (unchanged base).
- **Proposed fix:** attempt a real per-path three-way merge on conflict: patch
  from `base_sha256`→`task_sha256` applied to `live_sha256`; promote when clean,
  report the conflicting hunks when not. If the merge is not attempted, then:
  (a) let `reopen` accept an open task whose last release job ended in a
  promotion conflict (preserves draft, claims, revision), which is exactly what
  `can.reopen: true` advertises; and (b) accept `sync_decision: "synchronize"`
  on the conflict to rebase the draft onto live while keeping its edits.
  Never report `can.reopen: true` while `reopen` refuses.
- **Acceptance:** begin task B editing path P; while B is open, release A that
  also edits P; make B's draft contain A's result plus B's edit; `finish` B
  either promotes or returns a working synchronize/reopen that keeps B's draft.
  A refusal never says "begin a new task" while `can.reopen` is true.
- **Release lane:** broker (`build-service/`) → broker task + `host_admin
  broker_install` + `finish`. Update the `build_work` skill's recovery list too.
- **Pitfalls:** a merge must not drop A's change or overwrite live source when
  hunks genuinely overlap; keep the draft and claims on any failure.

## 2. `preflight` crashes on an unbound local, disabling `rebuild_checkout`

- **Status:** resolved 2026-12-09 (broker task `promotion-merge`): `changed` is computed before the merge
- **Category:** broker bug, misleading result
- **Symptom:** `build_work action=preflight` returns
  `{"error_kind":"broker_rejected","output":"cannot access local variable 'changed'
  where it is not associated with a value"}` for an open task with no pending
  edits. Because `rebuild_checkout` requires `expected_sync_digest` =
  preflight's `checkout_drift.digest`, the documented repair for a drifted
  checkout is unreachable whenever preflight crashes.
- **Evidence:** two preflight calls in the same session (before and after
  `recover`) both returned the same text; `rebuild_checkout` was therefore never
  callable. Task revision 36, epoch 1.
- **Root cause:** the handler reads `changed` on a branch where it was never
  assigned (probably the no-drift/no-pending branch).
- **Code locations:** `build-service/host.py` preflight handler (verify).
- **Proposed fix:** initialise `changed` (empty list/False) before the branches
  and return the normal payload when nothing changed; add tests for preflight on
  a clean checkout and on an open task with no upstream release.
- **Acceptance:** preflight on a clean, open task returns `status: "success"`
  with `synchronization` (and `checkout_drift` only when real).
- **Release lane:** broker.
- **Pitfalls:** a crash must never be presented as "no drift"; do not omit the
  drift digest when drift exists.

## Related

- `take_over` still rejects the argument shape its refusal names; the same three
  refusals reproduced here on 2026-12-08. Already recorded in
  [install-and-refusal-hints](install-and-refusal-hints.md) item 4 — not
  duplicated.
- Preflight's stale-base warning (`base_behind`, done 2026-12-08) does not cover
  this case: it warns before a release lands, not after live source diverges
  from an open draft.

## Completion

Both items completed 2026-12-09 (broker task `promotion-merge`); archived 2026-12-10.

Back to [improvements](../README.md) · [documentation index](../../index.md).
