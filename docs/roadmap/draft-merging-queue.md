---
status: wip
summary: Roadmap - refinement 1 (docs never block), item 1 (drafts instead of locks), refinement 2 (three-way merge on the stored base) and refinements 3-5 (re-merge open drafts after each release, conflict and overlap notices, scoped re-checks) and 7 (one ordered queue) are done; refinement 6 is decided (B: Cargo.lock merges as text). Replace file claim locks with mergeable task drafts, let docs never block, and have the broker break wait cycles itself, so concurrent tasks cannot stall each other. Refined 2026-12-16 - docs-never-block first, three-way merge on the stored base, re-merge after each release with overlap notices, scoped re-checks, Cargo.lock merged as text, and one ordered queue instead of loop breaking.
---

# Drafts instead of claim locks (roadmap)

Status: roadmap, scheduled after the 2026-12-16 releases (the "Open auditor chat" link on
audit cards, release parking, docs reviewer, issue filing nudge, auditor loop fix). Nesting
auditor chats under the builder and per-stage verdict rows are Planned: commit 8b8d68d4 named
them but shipped only the link (`docs/build-audit.md` section 8.3). Decided with the user on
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

Done (broker task `drafts-instead-of-locks`): ordinary code claims are advisory
(`ADVISORY_PREFIXES`, `advisory`, `blocking_overlap` in `build-service/ownership.py`; `blockers`
ignores them, so `wait_cycles` no longer forms between code tasks). Exclusive: the build slot,
`execution:*`, `module:workspace` and unrecognised claim tokens. Release merges three-way via
`release.candidate` (refinement 2). A merged draft whose base moved is built and tested as the
merged candidate; no separate pre-build re-check was added. See `build-service/README.md`
"Code claims are advisory".

- Any number of tasks may edit the same files at once, each in its own draft. Editing never
  waits on another task.
- What stays exclusive: the build slot, the Rust compile token (`execution:rust-build`) and
  shared build files that cannot be merged as text (`module:workspace`: `WORKSPACE_FILES` in
  `build-service/ownership.py` — `Cargo.toml`, `Cargo.lock`, `build.rs`, `Dockerfile`,
  `Dockerfile.dockerignore`, `compose.yaml`, `deploy.sh` — plus binary files).
  Done (broker task `advisory-claims-mergeable-paths-v3`): every other path, including new
  `tests/` files, root docs, scripts, config, plugins and services, now holds the advisory
  `module:asset:<path>` claim instead of falling back to `module:workspace`.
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

## Refinements (agreed 2026-12-16)

These refine items 1, 2 and 4 above. Build them in the order listed.

1. **Docs never block ships first, as its own release.** Done (broker task
   `docs-never-block`). Markdown under `docs/` and `abilities/**/*.md` claims no path; it holds
   only the advisory claim `module:advisory:docs`, which never conflicts with any task, itself
   or another docs task included (`mergeable_doc`, `ADVISORY_DOCS` in
   `build-service/ownership.py`; the ownership store requires every editing task to hold a claim) and is merged three-way on the task's
   stored base at release (`merge_lines` in `release.candidate`). `docs/index.md` keeps its
   claim, is never merged (live wins) and the broker regenerates it. A same-line conflict
   returns `SourceConflict` with the overlapping base line ranges in each row's
   `base_lines`; the rest of the draft is kept.
2. **Three-way merge on the stored base.** Done: R1's `merge_lines` already applied to every
   non-live file in `release.candidate`; `drafts-instead-of-locks` added code-file tests (different
   functions both land, shifted lines merge, same-line conflict names `base_lines`). Every draft already keeps the base it started
   from. Merge with base, draft and current source (as `git merge-file` does) instead of
   matching a patch's context lines. A change whose neighbouring lines moved or shifted (an
   edit meant for line 50 that is now at line 53) merges cleanly; only overlapping edits
   conflict. This removes most false conflicts from edits within a few lines of each other.
3. **Re-merge open drafts after every release.** Done (broker task `remerge-open-drafts`):
   `_remerge_open_drafts` in `build-service/host.py`, run by `_rebuild_closeout` after the commit;
   a clean merge updates the draft and its `baseline.tar` silently, a same-line conflict leaves
   the draft and posts one notice naming path and lines; a draft whose release is queued or
   running is not rewritten. See `build-service/README.md` "Re-merge after each release".
   When a release lands, the broker merges it
   into every open draft in the background. Drafts stay close to current source, so agents
   read current files, and a conflict is reported within minutes while its agent is still
   working, not at that task's release.
4. **Overlap notice.** Done in a narrower form (same task): after each release, every pair of
   open drafts that change the same file each get one notice naming the other task and the
   shared files. The notice does not yet list the other change's hunks. Original plan:
   When a landed release changed a file that an open draft also changes
   (different lines, so it merged), the broker sends that task's chat a notice naming the
   file, the other task and its changed hunks. This applies while the task is editing and
   while its own build is queued or running: the agent reviews the effect of the other
   change during the build and, if it finds a problem, cancels or revises before deploy.
   The notice is information only; it never pauses the build.
5. **Re-check only what can be affected.** Done (tasks `scoped-rechecks-after-remerge` and
   `scoped-recheck-by-inputs`; `_carry_checks`, `remerge_affected`, `checked_digests`): a re-merge
   drops only the check kinds the landed paths can reach. Crate changes drop the Rust checks of
   dependent crates and keep `ui_test`; `web/`/`ui/` changes drop only `ui_test`; `config/`,
   `abilities/`, plugins, broker files, tests and docs drop nothing; only shared build files
   (`Cargo.toml`, `Cargo.lock`, `build.rs`, `Dockerfile`, `.cargo/`) drop every check. Kept kinds
   are stored in `checks_carried.kinds`; a notice asks for `check=crate` or `check=ui_test`. The
   broker does not run that check itself (checks need a caller's credentials). Original plan: After a re-merge, if the landed changes are in
   crates the draft's crates do not depend on (and vice versa), the draft's earlier checks
   still count. Otherwise run a quick `cargo check` of the affected crates first, then the
   full test suite at build. Changes that merge cleanly but break together (a renamed function
   and a new caller of the old name) fail in about a minute instead of after a full build.
6. **Merge `Cargo.lock` as text.** Decided 2026-12-17: option B. `Cargo.toml` and `Cargo.lock`
   merge with the same three-way line merge as other files (`release.candidate` /
   `merge_lines`); nothing regenerates the lock. Overlapping lines raise `SourceConflict` like
   any file; `new_cargo_crates` blocks unpinned crates at edit time and the build's own
   `--locked` compile refuses a broken lock. Test:
   `LineMergeTests.test_cargo_lock_merges_as_text_and_overlaps_conflict`. Rejected option A:
   regenerate in the release job (would relax `--locked`). Original plan:
   `Cargo.toml` dependency sections merge as text; the
   broker then regenerates `Cargo.lock` offline from the merged manifests. Shared build files
   that still cannot merge (`build.rs`, `Dockerfile`) stay exclusive.
7. **One ordered queue instead of loop breaking.** Done, narrowed (task `ordered-exclusive-queue`;
   `Scheduler.queue_eligible`, used by `_start_next`): a queued job that cannot start reserves its
   exclusive scopes so no later job takes them. Hot releases keep their lane ahead of builds;
   enforce scheduler mode only; per-phase resource admission (`resources.enter`) is unchanged.
   Item 4's yield logic was never built, so nothing was removed. Original plan:
   With file claims advisory, the only
   exclusive resources left are the build slot, the Rust compile token and the few files in
   refinement 6. Granting them in a single queue order (oldest ready task first) cannot form
   a wait cycle, so item 4's cycle-breaking logic is replaced by that order; `wait_cycles`
   stays as a diagnostic only.

These resolve both open questions: generated files (`docs/index.md`) are regenerated, never
merged, and `Cargo.lock` merges as text (refinement 6, option B).

## Open questions

- Granularity of same-line conflict reporting for generated files: resolved by refinement 1;
  `docs/index.md` is regenerated, never merged.
- Whether `Cargo.lock` can be regenerated on merge instead of staying exclusive: resolved by
  refinement 6; it is not regenerated but merged as text, and `--locked` builds refuse a
  broken result.

## Where the code is

- Claims and scopes: `Components.scopes` in `build-service/ownership.py`;
  `build-service/scheduler.py` (`job_scopes`, `failure_grace_seconds`,
  `orphan_after_seconds`).
- Queued patches and rebasing: `queued_patch_fit`, `queued_patch_fits` in
  `build-service/host.py`.
- Wait-cycle detection: `wait_cycles`, `_wait_cycle` in `build-service/host.py`; board notes in
  `build-service/buildctl.py`.
