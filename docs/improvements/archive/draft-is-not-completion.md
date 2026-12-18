---
status: done
summary: Archived, done. A task was marked complete when its work was only a draft.
---

# Task marked complete when work is only a draft

## Status
done (d322772a)

## Category
workflow friction, correctness risk

## Symptom
An agent marks a session task/step as done after only drafting code/docs in a broker task, with no checks run and no release/build finished. A draft/unreleased file change is treated as completion. This makes work look finished when it is not verified and not published.

## Evidence
Session `4eb24b9d-0349-458f-8b7f-50cddbbe0b84` (2026-12-11).
- Task `s1` (“Remove model page warnings”) step `s1.2` was marked done with outcome “Removed... no checks run.” The broker task `remove-model-warnings` was only a draft; no `build_work check` and no `build_work finish` were run.
- Task `s3` (“proceed with edits”) step `s3.2` was marked done after writing specs in broker draft `improvement-specs-permission-interruption`; no check and no release were run. User asked: “Why did you decide to complete the task if you only completed a draft? do you consider drafts to be completed work?”
- User clarified completion/authorization: “I asked you to make the edits a couple times now. that counts as explicit authorization to build since edit=completed task. Making a chagne to a draft unreleased file is NOT considered editing or completion.”
- Earlier omission: agent did not run the relevant UI check for the changed browser test and did not request finish.

## Root cause
Guidance/behavior gap. The agent conflated “draft written in broker workspace” with “task complete”. Task Progress guidance says statuses are claims and to report what checks proved, but it does not explicitly forbid marking code/doc-change work done when only an unreleased draft exists, and it does not define “edit completed = build/release completed” for authorized edits.

## Code locations
- `abilities/Administrator/task_progress/tools/task_list_write/task_list_write.md` (step/status guidance)
- `abilities/Administrator/task_progress/skills/task_progress.md` (task completion/turn-end behavior)
- `abilities/Administrator/codebase_admin/codebase_admin.md` (release/check expectations; finish semantics)
- `abilities/Administrator/codebase_admin/tools/build_work/build_work.md` (finish/build/release meaning)

## Proposed fix
1. Guidance: a draft/unreleased broker change is **not** completion. Do not mark implementation steps/sections done until the requested change is verified and, when release is authorized/expected, released via `build_work finish`.
2. Guidance: when the user asks to make edits/fix/write changes repeatedly or clearly, treat that as explicit authorization to complete the change (including build/finish where applicable), unless they explicitly say “draft only/do not release”.
3. Guidance: if work is only a draft, mark step `blocked` or `in_progress` with outcome stating “draft only in broker task `<id>`; checks not run; not released; waiting for release/finish” (or similar exact state).
4. Add a turn-end/reminder check: if broker task has unreleased source/doc changes and session steps are marked done, warn/remind that draft is not completion.
5. For docs-only live-file tasks, still require the appropriate completion path; do not equate “file written in draft workspace” with published.

## Acceptance
- Agent does not mark a code/doc task done when only a broker draft exists and no finish/release has happened for an authorized edit.
- Agent treats repeated/clear “make the edits” requests as authorization to complete/build unless user says draft-only.
- Draft-only state is reported explicitly as not complete.
- A legitimately finished/released task can still be marked done with evidence.

## Release lane
Guidance/prompt change (ability markdown) first; optional runtime guard/reminder in normal code lane.

## Pitfalls
- Do not force release when user explicitly asked for draft-only.
- Preserve “never deploy for a task whose edits are not complete”.
- Avoid blocking genuine read-only/question tasks.

## Completion notes
Released 2026-12-11 in commit d322772a (broker job cb3cec53): codebase_admin and task_progress skills say an edit request authorises release unless draft-only, and an unreleased draft keeps its step `in_progress`. Optional runtime guard not built. Archived 2026-12-11.
