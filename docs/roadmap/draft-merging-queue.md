---
status: planned
summary: Roadmap - replace file claim locks with mergeable task drafts, let docs never block, and have the broker break wait cycles itself, so concurrent tasks cannot stall each other.
---

# Drafts instead of claim locks (roadmap)

Status: roadmap, scheduled after the 2026-12-16 releases (nested auditor chats, release
parking, docs reviewer, issue filing nudge, auditor loop fix). Decided with the user on
2026-12-16.
Category: broker, reliability.
Related: `docs/build-audit.md` (release parking), `build-service/README.md` (claims, queued
patches, blocker board).

## Symptom

Several tasks that touch nearby files stall each other. On 2026-12-16 four tasks formed a
loop: one held the root source claims while its audit waited, a second waited for those
claims, a third waited for a module claim held by the second, and the fourth (which held the
fix the first needed) waited for a docs file held by the third. Nothing moved until an
operator changed one audit by hand.

## Causes

1. A task claims files on its first edit and keeps them until it releases, including while it
   waits for an auditor, a user, a failed check or an agent that stopped responding.
2. Claims are coarse: a whole module or a whole doc, even when the other task needed one
   paragraph.
3. Wait cycles are detected (`wait_cycles` in `build-service/host.py`) and posted to the
   blocker board, but nothing resolves them.

## Design

The end state is items 1, 2 and 4. Release parking frees the build slot independently.
The interim step "parked tasks release their claims" is not built; until item 1 lands, an
operator resolves loops by hand.

### 1. Drafts instead of locks

- Any number of tasks may edit the same files at once, each in its own draft. Editing never
  waits on another task.
- What stays exclusive: the build slot, the Rust compile token (`execution:rust-build`) and
  shared build files that cannot be merged as text (`module:workspace`: `Cargo.toml`,
  `Cargo.lock`, `build.rs`, `Dockerfile`).
- At its turn, a release is applied onto current source, the same way queued patches are
  today (`queued_patch_fit`, `queued_patch_fits` in `build-service/host.py`). Edits in
  different places merge; a same-line conflict returns the task to its agent with the
  conflicting lines named, keeping the rest of its draft.
- A merged draft whose base moved is re-checked before it builds (tests, and the pre-build
  auditor when inputs changed), as queued-rebase releases are now.
- File claims become advisory: the broker still shows who is editing a path (so agents can
  coordinate on the board) but never blocks on it.

### 2. Docs never block

Markdown under `docs/` and ability skills are merged as text and never claimed. Two tasks
adding different sections to `docs/build-audit.md` both land. This comes with item 1 and can
ship first on its own.

### 4. Automatic loop breaking

For the resources that stay exclusive, the broker resolves a detected wait cycle itself
instead of only posting a note:

- It picks one task in the cycle to yield, in this order: a parked task, then the task
  furthest from release (no passing checks yet), then the newest task. Older work keeps
  priority so the same pair cannot trade places forever.
- The yielding task releases its exclusive holds and keeps its draft; its chat gets a notice
  naming the cycle and the task it yielded to. It is re-queued and re-applied later.
- Every resolution is recorded on the blocker board and in the job history.

## Open questions

- Granularity of same-line conflict reporting for generated files.
- Whether `Cargo.lock` can be regenerated on merge instead of staying exclusive.

## Where the code is

- Claims and scopes: `build-service/scheduler.py` (scope derivation, `failure_grace_seconds`,
  `orphan_after_seconds`).
- Queued patches and rebasing: `queued_patch_fit`, `queued_patch_fits` in
  `build-service/host.py`.
- Wait-cycle detection: `wait_cycles`, `_wait_cycle` in `build-service/host.py`; board notes in
  `build-service/buildctl.py`.
