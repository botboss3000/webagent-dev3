# Write the session task list

`task_list_write` adds or updates one section of this session's task list. A section is
one piece of work: a user's request (`"origin":"user"`) or your own investigation
(`"origin":"agent"`, the default). Make it in a model step that also makes other tool
calls, never on its own. A write changes only what it names and applies to the current
list, so `expected_revision` is optional and never refused.

- New section: `{"section":{"title":"Fix login redirect","origin":"user","requests":["u3"]},
  "steps":[{"label":"Reproduce on phone","status":"in_progress"},{"label":"Patch cookie path"}]}`.
  Leave out `id`: the result gives the section and step ids (`s3`, `s3.1`) and the revision.
- Update: give the section's `id`, and each step to change by its `id`; steps left out
  are untouched, and steps without an `id` (or with an id the section does not have) are
  added. Start a step with
  `"status":"in_progress"` and finish it with `done`, `blocked` or `cancelled` (to drop
  it); add a one-line `outcome` when it finishes. `blocked` and `cancelled` need an
  `outcome` saying why (what stopped it, what it needs), or the write is refused. Tool calls made while a step is in
  progress count as its evidence; `evidence` may narrow that to the result ids that matter.
- `requests` on a section or step cites the user requests (`u7`) it answers; citations
  only add. The app already cites each new request on the newest open section (or a new
  one) before your first tool call for it, so cite only to move a request somewhere else.
  `set_aside` (a list of `{"request","reason"}`, no section needed) is rarely needed: the
  app sets aside requests you answered without tool calls when you reply.
- `notes` keeps the section's decisions and constraints, plus a `Resume:` line: the files already
  edited and the next concrete step. Rewrite it in the writes that finish a step, so a fold
  (yours or an automatic one) never leaves you re-reading files you already changed.
- Fold earlier work when a new task begins: on the write that starts a section's first
  step, set `"fold_earlier":true` if this task does not need the details of the work before
  it (a separate request, not a follow-up or the next step of the same work). Everything
  before the task folds into a summary in the background and this task's messages stay word
  for word; `fold_focus` names what the summary must keep (decisions, file paths, open
  questions). Folded messages stay recallable with `recall_compacted`. Leave it out to keep
  everything; automatic compaction still folds old work when the conversation grows. The
  result's `fold` says whether a fold was requested or why not; never retry it.
- You rarely close a section yourself: when you reply, the app closes every open section
  whose steps are all done or cancelled, with your reply as its summary; a blocked step keeps
  it open. A reply that leaves steps open or in progress gets a turn-end reminder (see the
  Task Progress skill). To close one earlier, give
  `"status":"done"` and a `summary` of what was done, decisions and where results live;
  every step must be done, blocked or cancelled first.
  `cancelled` drops the whole section, except while a doc still needs a decision. A
  section's status is only `open`, `done` or `cancelled` (steps take `in_progress`).
  Reopen a closed section with `"status":"open"` when a follow-up needs it.
- Docs: `"docs":[{"path":"README.md","scope":"external"}]` adds a doc (`scope` is `app`,
  the default, `user`, `workspace` or `external`); the app adds `docs/` files itself.
  Decide one with `{"path":…,"decision":"updated|archived|deleted|unchanged","reason":…}`
  (`unchanged` needs a reason).
- Friction (administrators' sessions): settle each key the "Close out" step lists with
  `"friction":[{"key":"file_search: invalid_arguments","settle":"proposed","note":"docs/improvements/x.md"}]`
  (`settle` is `proposed`, `expected` or `recorded`; `note` says where or why). The app's
  "Close out: …" step lists only undecided docs and unsettled friction, finishes when none
  are left, reopens when more appear, and refuses `cancelled`.

When to keep the list and how is in the Task Progress skill. A plan the user approved
already has its section, and that section's progress also updates the plan's checklist. The user can tick, add and remove steps in the chat's task panel; each change reaches
you as a `task_list_read` result from the user, and the list's revision moves with it.
Statuses are your claims, not verified evidence: report what checks proved.
Anything another session or a later day needs also goes in Main Notes.
