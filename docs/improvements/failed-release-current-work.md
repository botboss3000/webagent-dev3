# A failed release drops the task as current broker work

Status: proposed · Lane: broker (Python) + tool hints · Found: 2026-12 session f756e50f

## Symptom

After `build_work finish` failed (job d3f7c739, task `open-mode-server-access`, failing
tests), the next `file_edit` without `broker_id` was refused with
`broker_rejected` "No current broker work; start with action=begin, a label and a summary",
and `next` suggested `root: sandbox`. Both point away from the right step. Only a retry with
`broker_id` returned the useful refusal: "This task's last release failed and nothing was
deployed. Reopen it with build_work action=reopen (expected_revision 9, expected_epoch 1 …)".

Cost: two refused writes and a guess per failed release; a careless agent would `begin` a
second task and lose the draft's claims.

## Proposed fix

When the session's most recent broker work ended in a failed release, the no-current-work
refusal names it: "Your task <id>'s last release failed; reopen it with build_work
action=reopen broker_id=<id> expected_revision=<n> expected_epoch=<e>". Better still, keep
the failed task selected as current work so the write gets that reopen refusal directly.

## Acceptance

- Test: after a failed finish, a source write without `broker_id` returns the reopen
  instruction with the task id, revision and epoch.
- The `next` hint no longer offers `root: sandbox` for source paths in that case.

Back to the [index](../index.md).
