# Improvement specs (legacy backlog)

The Issue tracker has replaced this folder. File every new bug, improvement or
friction with `issue_write` (Issue Reporting ability, `docs/issue-reporting.md`);
do not add topic files here. While Issue Reporting is on, the engine also files
friction it detects in administrator sessions into the tracker on its own. The
Improvement Reports ability and its `improvement_finder` skill are retired.

The topic files below are the backlog that has not moved into the tracker yet.
Each is a handoff spec written so a fresh session can pick it up without the
conversation that found it. Moving them into the tracker (one `issue_write` per
open item, then deleting the file) is planned; until then they stay readable here.

## Spec template

The existing items use these headings: Status, Category, Symptom, Evidence, Root
cause (or Unknowns), Code locations, Proposed fix (with alternatives), Acceptance,
Release lane, Pitfalls.

## Picking up a spec

1. Re-verify the Evidence against current source: line numbers drift.
2. Follow Proposed fix and Acceptance; release by the Release lane.

## Closing a topic

1. When an item's fix is released, set its **Status** to
   `done (<job id or commit>)` in the topic file.
2. Once every item in a topic is done, delete the file and its table row; Git
   history keeps it. Do not move it to `archive/` (that folder is frozen and will
   be removed). If something is still open, file it with `issue_write` first.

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
| [bridge-client-prompts](bridge-client-prompts.md) | One system prompt per bridge client | feature | partly done |
| [tool-failure-visibility](tool-failure-visibility.md) | Hidden native tool errors; `check=crate` for ability crates | diagnosability | open |
| [session-a3317c77-tool-friction](session-a3317c77-tool-friction.md) | Root regex search timeout; empty searches; README size; broker sync/notice gaps; file-tool `new` and sandbox guidance; file_edit result size; browser right-click/long-press; ui_test load errors and notice outcomes; browser-test scope guidance | workflow friction, token cost | open |
| [web-asset-stamp-bump](web-asset-stamp-bump.md) | Bumping one `?v=` stamp fails; stamp must move everywhere at once | workflow friction | open |
| [session-f756e50f-tool-friction](session-f756e50f-tool-friction.md) | Playwright selectors in browser_input; task_list_write after restart; 142 KB build status; stale test sign-in | workflow friction, token cost | open |
| [session-18730e5f-tool-friction](session-18730e5f-tool-friction.md) | Ambiguous publish refusal; wrong write hints; 20 KB `load_skill`; no search over a stored result | workflow friction, token cost | open |
| [session-9b12309b-tool-friction](session-9b12309b-tool-friction.md) | `not_run` for a call that ran; edits staling running checks; digest-less refusal; empty filtered search; clipped match lines; paged reads; models catalog fixture | workflow friction, token cost | open |
| [ui-test-cjs-coverage](ui-test-cjs-coverage.md) | Targeted `ui_test` checks miss a changed module's `.test.cjs` and dependent tests | test coverage | proposed |
| [ui-test-redacted-assertion](ui-test-redacted-assertion.md) | `ui_test` failure notice redacts assertion values | diagnosability | open |
| [unfiltered-check-timeout](unfiltered-check-timeout.md) | An unfiltered check test times out before any test runs | workflow friction | proposed |
| [roadmap/schema-aware-repeat-normalization](roadmap/schema-aware-repeat-normalization.md) | Schema-aware repeat-guard identity | correctness risk | proposed |

Back to the [documentation index](../index.md).
