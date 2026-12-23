---
status: wip
summary: Roadmap, nearly all shipped. Drafts instead of claim locks, docs that never block, three-way merge on the stored base, re-merge after each release, scoped re-checks, Cargo.lock merged as text and one ordered queue are current and described in build-service/README.md. Still open - the overlap notice listing the other change's hunks.
---

# Drafts instead of claim locks (roadmap)

**Scheduled 2026-12-23** (roadmap build agreed with the user). The overlap notice listing the other change's hunks is grouped with the small broker fixes.

**Review 2026-12-20 (session "Roadmapper").** Package for the open item: `work/roadmap-prs/draft-overlap-notice-hunks/` in the control project.

Category: broker, reliability.

## Shipped so far

Concurrent tasks no longer stall each other on file claims. What shipped is described in
`build-service/README.md`, which is the living doc for it:

- "Code claims are advisory": ordinary code claims are shown but never block; only the build
  slot, the execution tokens, `module:workspace` and unrecognised claim tokens stay
  exclusive. Drafts merge three-way on the task's stored base at release. `Cargo.toml` and
  `Cargo.lock` keep their exclusive claim but merge as text like any other file. One
  ordered queue grants the exclusive scopes, so no wait cycle can form and nothing needs to
  break one.
- "Re-merge after each release": open drafts are re-merged after each release, a same-line
  conflict posts a notice, drafts that change the same file get an overlap notice, and only
  the checks the released paths can reach are dropped.
- "Docs never claim or block": Markdown under `docs/` and ability skills hold only an
  advisory claim and merge as text; `docs/index.md` is regenerated, never merged.

The planned automatic loop breaking (a task in a wait cycle yields its exclusive holds) was
never built; the ordered queue replaced it.

## Still open

**Overlap notice with hunks.** After each release, every pair of open drafts that change the
same file each get one notice naming the other task and the shared files. The plan was for
the notice to also list the other change's hunks, so the agent can review the effect of the
other change while editing or while its own build runs, and cancel or revise before deploy.
The notice does not list hunks yet. Like today's notice, it would be information only and
never pause a build.

## Where the code is

- `build-service/host.py`: `_remerge_open_drafts`, `_draft_notice`, `_rebuild_closeout`
