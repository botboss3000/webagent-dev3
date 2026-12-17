---
status: planned
summary: Roadmap (Phase 1 in progress (parallel test); shipped tool.json definitions are now checked by a test) - tool and guidance fixes so small models stop failing on routine build work, and automatic escalation to a stronger model after a failure streak; docs enforcement spec linked.
---

# Small-model support and escalation (roadmap)

Status: roadmap, scheduled after the queue redesign (`docs/roadmap/draft-merging-queue.md`).
Decided with the user on 2026-12-16.
Category: agent tools, model assignment.
Related: `docs/model-assignment.md`, `docs/taskprogress.md`, `docs/build-audit.md`.

## Symptom

On 2026-12-16 the build agents ran on Haiku (the mode default). They spent hours on work a
stronger model finished in a few turns: seven failed attempts at one escaped-text edit, a
misplaced `hints` key that silently switched a tool off, four format round trips, missed
callers of a changed tool, and turns ended at every background check. About a third of the
failures were real test findings, a third model weakness, a third tooling gaps that made both
more expensive.

## Part 1: tool fixes (build first)

1. `file_edit` selection without escaping: select by line range or by a short anchor; on zero
   matches, return the nearest matching line with the difference marked.
2. One "run all checks" `build_work` action: apply rustfmt to the task's changed files, then
   compile, clippy and tests in order, with one combined report on one inputs digest.
3. Loud validation: a `tool.json` or skill file that fails its schema fails the check naming
   the key, instead of the tool quietly becoming unavailable.
4. Test failures carry their panic or assertion messages in the job result, not only the
   test names (the full log is in the job receipt today).

## Part 2: guidance (build second)

5. Plan before editing: the task list records the files, the callers found and the checks to
   run; the turn-end check compares the work with that plan.
6. A background check is not a reason to end the turn: keep working on independent steps;
   end only when nothing else is left.
7. Before changing a tool's arguments, search the whole published source (regex) for every
   caller and list them in the plan. (Agreed 2026-12-16; goes in the `build_work` tool skill.)

Later, from the same list: pattern search in task drafts and a find-callers helper; verdict
tools whose schema enforces their own rules; every error names the next step.

## Part 3: escalation after a failure streak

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
