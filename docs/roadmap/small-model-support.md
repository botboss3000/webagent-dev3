---
status: wip
summary: Roadmap, partly shipped - tool and guidance fixes so small models stop failing on routine build work, and automatic escalation to a stronger model after a failure streak. Shipped so far - file_edit line ranges and match fallbacks, a test that names an invalid shipped tool.json, and assertion messages kept in failure lines. Not built yet - the run-all-checks action, Part 2 and Part 3.
---

# Small-model support and escalation (roadmap)

**Review 2026-12-20 (session "Roadmapper").** Packages: `work/roadmap-prs/build-run-all-checks/` in the control project (item 2), `skill-file-validation/` (items 3 and 4), `small-model-guidance/` (Part 2; the callers rule goes in the `build_edit` tool skill now that `build_work` is split), `model-escalation/` (Part 3). Item 2 as written says "apply rustfmt"; the broker never rewrites a draft, so the package reports format findings instead.

Category: agent tools, model assignment.
Related: `docs/model-assignment.md`, `docs/task-progress.md`, `docs/build-audit.md`.

Shipped so far: Part 1 item 1, and items 3 and 4 in part (marked below). Not built yet: item 2,
Part 2 and Part 3.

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
3. Partly shipped: a test fails naming an invalid shipped `tool.json`; skill files are not
   checked yet. Loud validation: a `tool.json` or skill file that fails its schema fails the check naming
   the key, instead of the tool quietly becoming unavailable.
4. Partly shipped: a Rust failure line keeps both sides of an assertion. Test failures carry
   their panic or assertion messages in the job result, not only the
   test names (the full log is in the job receipt today).

## Part 2: guidance (build second)

Not built yet.

5. Plan before editing: the task list records the files, the callers found and the checks to
   run; the turn-end check compares the work with that plan.
6. A background check is not a reason to end the turn: keep working on independent steps;
   end only when nothing else is left.
7. Before changing a tool's arguments, search the whole published source (regex) for every
   caller and list them in the plan. (Agreed 2026-12-16; goes in the `build_work` tool skill.)

Later, from the same list: pattern search in task drafts and a find-callers helper; verdict
tools whose schema enforces their own rules; every error names the next step.

## Part 3: escalation after a failure streak

Not built yet.

- Trigger: the same step fails three times, or the same tool error repeats twice, within one
  task.
- Effect: the next turn runs on the mode's configured stronger model, then the session
  returns to its own model. The chat shows a notice naming both models and the reason.
- Limits: a per-task escalation budget set per mode; when it is spent, the agent stops and
  reports instead of escalating again.
- Record: each escalation is logged in the run record and shown in the Performance tracker,
  so its cost and success rate can be judged.
- Builds on the model-backup policy (`docs/model-assignment.md`).

Next after that: let an agent hand one bounded step to a stronger sub-agent. This needs
sub-agents to use the parent's broker task, limited to named files; today a sub-agent cannot
see its parent's broker task.

## Where the code is

- Edits: `file_edit` in `abilities/Administrator/codebase_admin/tools/file_edit/`.
- Checks and jobs: `build_work` in `abilities/Administrator/host_admin/tools/build_work/`,
  broker side in `build-service/host.py`.
- Turn-end reminders: `crates/modules/engine/src/runtime/build_tasks.rs`.
- Model choice per run: `docs/model-assignment.md` names the owning code.
