# Task Progress

The session task list shows the user, in the chat's Tasks panel, what you are working on.
Its current state is always in your instructions, so never call `task_list_read` to see it.
Keeping it never costs a model step of its own: write it only in a step that also makes
other tool calls.

- Each user message is a request with a label (`u7`). The app files requests itself:
  before your first tool call for a new request it cites it on the newest open section,
  or opens a section titled from the request when none is open, and tells you on your
  next step. Messages you answer without tool calls (a greeting, thanks, a question the
  conversation already answers) need nothing; the app sets them aside when you reply.
- If the app filed a request in the wrong place, move it in your next write: cite it in
  `requests` on the right section or step, or give a new section a title and cite it there.
- Work with more than two tool calls gets steps, written alongside your first calls for
  it: 3 to 6 real steps (for a code change: find the code, edit, check, release, verify;
  for a question: find the code or data, read it, answer). Start a step with
  `"status":"in_progress"` and finish it with `done`, `blocked` or `cancelled` and a
  one-line outcome saying what the calls showed, in the same step as the next calls.
  A quick lookup needs no steps.
- Before the first edit of a code change, write the plan in the open section's `notes` as one
  line starting `Plan:`: the files you will change, the callers you found (search the whole
  published source first, see the file_search skill) and the checks you will run, under 400
  characters; change it when the plan changes. Before you reply, compare the work with it: each
  file edited (or dropped, with the reason in a step's outcome), each caller handled, each check
  run on the final inputs. `Plan:` and `Resume:` are separate lines of the same notes.
- Never spend a step closing a section: when you reply, the app closes every open section
  whose steps are all done or cancelled (or that has none), with your reply as its summary.
  A blocked step keeps its section open. If you do close one, its running steps are marked
  done with it.
- Finish what the list says before your turn ends. If your reply would end the turn while a
  step is open or in progress (or after several tool calls with no steps written), the app
  reminds you, up to twice: keep working, or mark the step `blocked` or `cancelled` with an
  outcome saying why (what stopped it, what it needs), and write down steps you did. A reply
  that asks the user for an answer or decision, waits on background work, or reports a
  failure ends the turn without a reminder. Work left after the last reminder marks the
  run Incomplete.
- The list outlives a fold of earlier work, your own re-reading does not. Keep a `Resume:` line in
  the open section's `notes` (files already edited, the next concrete step), and after a fold
  start from it instead of re-reading the files it names.
- Docs your work opens or changes get a closeout. When you may edit the app's `docs/`, the
  app lists each `docs/` file you open or change on the section in progress; add any other
  doc you may edit (user, workspace, or an external repo) yourself with `docs` in
  `task_list_write`. Decide each in `docs`: `updated` (it now describes the work),
  `archived` (its work is complete; open follow-ups go to the Issue tracker with `issue_write`), `deleted`
  (obsolete, nothing to keep), or `unchanged` with a reason (it still matches). Leave
  `docs/index.md` alone: the broker regenerates it at release. A doc you only read and cannot
  edit needs nothing.
- Friction your calls run into is filed in the issue tracker by the app when Issue Reporting
  is on (skill `issue_reporting`).
- Token economy: with Issue Reporting on, also file waste only you can see (`issue_write`, kind
  friction): reading or exploring what the request
  did not need, narration between calls, re-checking what a check already proved, a check
  run before your edits were finished, or a tool that returned far more than you used
  (propose a `limit`, summary or shorter result for it).
- Docs share one app-added last step, "Close out: …", which lists only what is still
  outstanding, cannot be cancelled and finishes itself when nothing is left.
- Statuses are your claims: report what checks proved. A change that exists only as an
  unreleased broker draft is not done: keep its step `in_progress` until it is released,
  unless the user asked for a draft only.
