---
status: planned
summary: Roadmap, partly shipped - tool and guidance fixes so small models stop failing on routine build work. Shipped - file_edit line ranges and match fallbacks, invalid tool.json or skill files named by tests and refused at preflight, assertion and panic messages in failure lines. Not built - run-all-checks; Part 2 guidance; Part 3 replaced by Auto-plus
---

# Small-model support and escalation (roadmap)

**Scheduled 2026-12-23** (roadmap build agreed with the user): item 2 (run all checks), items 3 and 4 (skill file
validation), then Part 2 as small-model guidance phase 1. Part 3 is replaced by Auto-plus. The later ideas are postponed
(`docs/roadmap-deferred/small-model-support.md`).

**Review 2026-12-20 (session "Roadmapper").** Packages: `work/roadmap-prs/build-run-all-checks/` in the control project (item 2), `skill-file-validation/` (items 3 and 4), `small-model-guidance/` (Part 2; the callers rule goes in the `build_edit` tool skill now that `build_work` is split), `model-escalation/` (Part 3). Item 2 as written says "apply rustfmt"; the broker never rewrites a draft, so the package reports format findings instead.

Category: agent tools, model assignment.
Related: `docs/model-assignment.md`, `docs/task-progress.md`, `docs/build-audit.md`.

Shipped so far: Part 1 item 1, and items 3 and 4 in part (marked below). Not built yet: item 2
and Part 2.

## Symptom

On 2026-12-16 the build agents ran on Haiku (the mode default). They spent hours on work a
stronger model finished in a few turns: seven failed attempts at one escaped-text edit, a
misplaced `hints` key that silently switched a tool off, four format round trips, missed
callers of a changed tool, and turns ended at every background check. About a third of the
failures were real test findings, a third model weakness, a third tooling gaps that made both
more expensive.

## Part 1: tool fixes (build first)

1. Shipped. `file_edit` selection without escaping: select by line range or by a short anchor; on zero
   matches, return the nearest matching line with the difference marked.
2. Not built yet. One "run all checks" `build_work` action: apply rustfmt to the task's changed files, then
   compile, clippy and tests in order, with one combined report on one inputs digest.
3. Shipped: a test fails naming an invalid shipped `tool.json`, and a test
   (`shipped_skill_files_all_valid`, broker task `skill-front-matter`) fails naming the file and key of a
   selectable skill or `skill.json` the catalog would skip. Release preflight refuses the same files in any
   lane, naming the file and key (`release.ability_file_problems`, broker task `broker-ability-files`; the
   rules it mirrors are listed in `build-service/README.md`). Loud validation: a `tool.json` or skill file that fails its schema fails the check naming
   the key, instead of the tool quietly becoming unavailable.
4. Shipped: a Rust failure line keeps both sides of an assertion, and a failing filtered check run with
   `--nocapture` keeps its panic lines in the job's failure excerpt (broker task `broker-ability-files`).

## Part 2: guidance (build second)

Phase 1 shipped as guidance (broker task `small-model-guidance`); phase 2 is planned.

5. Plan before editing: the task list records the files, the callers found and the checks to
   run; the turn-end check compares the work with that plan. Shipped: a `Plan:` line in the
   section notes (Task Progress skill, `task_list_write` skill), and the turn-end reminder text
   (`turn_end_nudge`) asks for the comparison (broker task `model-input-limit`). Planned:
   phase 2 (`crates/modules/chat` `left_at_turn_end`) quotes the line back.
6. A background check is not a reason to end the turn: keep working on independent steps;
   end only when nothing else is left. Shipped as guidance (`build_release` skill and hints,
   `build_work` hints, `build_edit` skill); the turn-end check still does not remind a run
   that waits on background work, by design.
7. Before changing a tool's arguments, search the whole published source (regex) for every
   caller and list them in the plan. Shipped: `build_edit` tool skill and a `file_search`
   skill row.

## Part 3: escalation

Replaced by Auto-plus (`docs/roadmap/auto-plus.md`), decided with the user on 2026-12-23.

## Where the code is

- Edits: `file_edit` in `abilities/Administrator/codebase_admin/tools/file_edit/`.
- Checks and jobs: `build_work` in `abilities/Administrator/host_admin/tools/build_work/`,
  broker side in `build-service/host.py`.
- Turn-end reminders: `crates/modules/engine/src/runtime/build_tasks.rs`.
- Model choice per run: `docs/model-assignment.md` names the owning code.
