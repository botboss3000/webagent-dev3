# Improvement specs

Handoff specs for known improvements that have no release yet, written so a
fresh session can pick one up without the conversation that found it. Agents
add them here with the `improvement_finder` skill of the Improvement Reports
ability (docs/improvement-reports.md), which also records friction as reports.

## Layout

One file per topic: `docs/improvements/<topic>.md`. A topic file holds one
item or several related ones (numbered, when they share code); split unrelated
items into their own topic files. Extend an existing topic rather than
duplicating it. Each item's detailed status lives in its topic file, not here.

## Spec template

Every item uses these headings: Status, Category, Symptom, Evidence, Root cause
(or Unknowns), Code locations, Proposed fix (with alternatives), Acceptance,
Release lane, Pitfalls.

## Picking up a spec

1. Re-verify the Evidence against current source: line numbers drift.
2. Follow Proposed fix and Acceptance; release by the Release lane.

## Closing a topic

1. When an item's fix is released, set its **Status** to
   `done (<job id or commit>)` in the topic file.
2. Once every item in a topic is done, move the file to `archive/<topic>.md`
   with completion notes (dates, jobs, commits) and drop its table row. Do not
   list archived topics here. Leave no old file or empty folder behind.

## Topics

Keep each row short: a phrase per topic and a one-word status.

| Topic | Items | Category | Status |
| --- | --- | --- | --- |
| [deferred-features](deferred-features.md) | Per-tool publish hints; unused web module finder | feature | deferred |
| [config-port-roadmap](config-port-roadmap.md) | Legacy `ui/` settings still read by `web/` | migration tracking | open |
| [shell-edge-swipe-test](shell-edge-swipe-test.md) | Phone edge-swipe browser test fails though feature works | failing test | open |
| [context-panel-follow-ups](context-panel-follow-ups.md) | Context panel totals, fades and test gaps | bug, accessibility, test coverage | partly done |
| [session-context-rings](session-context-rings.md) | Per-session context usage in session rows | feature, performance | design |
| [roadmap/advanced-widget](roadmap/advanced-widget.md) | Widget acting on the host site via named actions | feature, security | roadmap |
| [friction-review-follow-ups](friction-review-follow-ups.md) | Friction review for non-admins and related gaps | feature, bug | partly done |
| [loop-gate-stall](loop-gate-stall.md) | Loop hangs on its process-wide gate until the watchdog restarts it | bug, availability | partly done |
| [notice-delivery-stall](notice-delivery-stall.md) | Background notice stalled the loop dispatcher | bug, availability | open |
| [agent-follow-through](agent-follow-through.md) | Investigating refusals; dropped specs; unchecked "unavailable"; UI bugs diagnosed without the focus trace; new tests not run on published source | guidance gap | partly done |
| [session-4eb24b9d-tool-friction](session-4eb24b9d-tool-friction.md) | Bridge grep, digest races, broker refusals and closeout | workflow friction, bug | partly done |
| [file-edit-diff-echo](file-edit-diff-echo.md) | A multi-replacement `file_edit` echoes its whole diff (14 KB for 6 small edits), so the result is cut and the next digest can fall past the cut | token cost, workflow friction | open |
| [bridge-client-prompts](bridge-client-prompts.md) | One system prompt per bridge client | feature | partly done |
| [tool-failure-visibility](tool-failure-visibility.md) | Hidden native tool errors; `check=crate` for ability crates | diagnosability | open |
| [broker-reservation-awareness](broker-reservation-awareness.md) | Claim awareness; adopted tasks keep claims; release friction; note-driven release of unreachable owners' claims; dropped queued edits; reservations/status output; a completed release's closed task keeps its claims forever | workflow friction | partly done |
| [session-a3317c77-tool-friction](session-a3317c77-tool-friction.md) | Root regex search timeout; empty searches; README size; broker sync/notice gaps; file-tool `new` and sandbox guidance; file_edit result size; browser right-click/long-press; ui_test load errors and notice outcomes; browser-test scope guidance | workflow friction, token cost | open |
| [web-asset-stamp-bump](web-asset-stamp-bump.md) | Bumping one `?v=` stamp fails; stamp must move everywhere at once | workflow friction | open |
| [broker-queue-visibility](broker-queue-visibility.md) | Queued check names no gate; 97 KB `resources`; stale `docs/index.md` hold | diagnosability, token cost | open |
| [chained-release-finish](chained-release-finish.md) | Check-to-release chain (`finish --if-checked`); monitor silent while only a check runs | workflow friction, release safety | proposed |
| [broker-restart-repeat-guard](broker-restart-repeat-guard.md) | `outcome_unknown` during broker install; repeat guard holds refused or never-run calls | diagnosability, workflow friction | open |
| [session-f756e50f-tool-friction](session-f756e50f-tool-friction.md) | Playwright selectors in browser_input; task_list_write after restart; 142 KB build status; stale test sign-in | workflow friction, token cost | open |
| [session-18730e5f-tool-friction](session-18730e5f-tool-friction.md) | Ambiguous publish refusal; wrong write hints; 20 KB `load_skill`; no search over a stored result | workflow friction, token cost | open |
| [session-9b12309b-tool-friction](session-9b12309b-tool-friction.md) | `not_run` for a call that ran; edits staling running checks; digest-less refusal; empty filtered search; clipped match lines; paged reads; models catalog fixture | workflow friction, token cost | open |
| [roadmap/improvement-reports](roadmap/improvement-reports.md) | Final Improvement Reports design | feature | proposed |
| [roadmap/schema-aware-repeat-normalization](roadmap/schema-aware-repeat-normalization.md) | Schema-aware repeat-guard identity | correctness risk | proposed |

Back to the [documentation index](../index.md).
