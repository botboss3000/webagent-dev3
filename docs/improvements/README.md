# Improvement specs

Handoff specs for known improvements that have no release yet, written so a
fresh session can pick one up without the conversation that found it. Agents
add them here with the `improvement_finder` skill of the Improvement Reports
ability (docs/improvement-reports.md), which also records friction as reports.

## Layout

One file per topic: `docs/improvements/<topic>.md`. A topic file holds one
item or several related ones (numbered, when they share code); split unrelated
items into their own topic files. Extend an existing topic rather than
duplicating it.

## Spec template

Every item uses these headings: Status, Category, Symptom, Evidence, Root cause
(or Unknowns), Code locations, Proposed fix (with alternatives), Acceptance,
Release lane, Pitfalls.

## Picking up a spec

1. Re-verify the Evidence against current source: line numbers drift.
2. Follow Proposed fix and Acceptance; release by the Release lane.

## Closing a topic

1. When an item's fix is released, set its **Status** to
   `done (<job id or commit>)` and update the table below in the same patch.
2. Once every item in a topic is done, move the file to `archive/<topic>.md`,
   add completion notes (dates, jobs, commits), drop its table row and add an
   Archive line. Leave nothing else behind: no old file and no empty folder (Git
   does not track empty folders, so `rmdir` one in the live checkout if it
   remains after the release).

## Topics

| Topic | Items | Category | Status |
| --- | --- | --- | --- |
| [deferred-features](deferred-features.md) | Per-tool `tool.json` publish hints; unused web module finder | feature | deferred |
| [browser-control-friction](browser-control-friction.md) | App address missing from guidance (done: refusals list sites, `allowed_sites` read); `emulate`/`viewport` confusion (done: renamed `display_preferences`/`screen_size`); admin after `test_login` (done: owner field, not admin); signed-in navigate address form (explained, guidance open); `test_login` and browser calls in one step race (guidance done, host wait parked); guessed selectors vs "Open <name>" labels (done); restart fails to start on an open browser (done); browser opens addresses neither allow-listed nor approved via `request_site` (security); chat cannot be checked at phone width (done; `#` route page check added) | security, guidance gap, bug, verification gap | done |
| [config-port-roadmap](config-port-roadmap.md) | Which legacy `ui/` settings in `config/` the `web/` code reads: `app-settings.json` audited (chat width moved, full height removed, pull-to-refresh wired, feedback verified, `live_ui_editing` to review); other files not yet audited | migration tracking | open |
| [stale-base-and-closed-gallery](stale-base-and-closed-gallery.md) | Broker task base behind a release without warning (done 2026-12-08: `base_behind` in preflight); agent browser cannot open the Components page (done) | workflow friction, verification gap | done |
| [chat-mode-approval-prompt](chat-mode-approval-prompt.md) | In Ask mode, attempt requested edit/write calls so the approval prompt is shown instead of stopping early | workflow friction, guidance gap | open |
| [interrupted-tool-call-resume](interrupted-tool-call-resume.md) | Tool calls interrupted as not_run by a user message should be resumed/re-issued unless user cancels or redirects | workflow friction, guidance gap | open |
| [draft-is-not-completion](draft-is-not-completion.md) | Draft/unreleased broker edits marked done; repeated edit requests authorize release, draft is not completion | workflow friction, correctness risk | open |
| [shell-edge-swipe-test](shell-edge-swipe-test.md) | Phone edge-swipe shell browser test fails alone and in the suite while the feature works on device; published probe cannot run an unchanged test | failing test | open |
| [context-panel-follow-ups](context-panel-follow-ups.md) | Header total and aria-label disagree with the used-only bar; scroll fades and chevrons untested; note composer and Compact now moved to shared components with no panel test, shelf swipe unconfirmed on a phone | bug, accessibility, test coverage, verification gap | open (2 of 3 done, 3 partly) |
| [session-context-rings](session-context-rings.md) | Session rows show activity only, not each session's context usage; design projects two integers into `run_index` at run settle and adds an optional client paint cache | feature, performance, data design | open (design only) |
| [roadmap/advanced-widget](roadmap/advanced-widget.md) | Embedded widget acting on the host site through owner-enabled named actions in the loader script | feature, security | roadmap |
| [hidden-ability-settings](hidden-ability-settings.md) | Manifest settings of 8 abilities never shown on the Abilities page (allow-list renderer) | bug | done |
| [file-search-budget](file-search-budget.md) | Literal/regex `file_search` stops at its budget on `abilities/` and the whole checkout, and the result reads like "no matches" (done 2026-12-11); a cut-short result still gives no continuation or unsearched list | workflow friction, correctness risk | open (1 of 2 done) |
| [friction-review-follow-ups](friction-review-follow-ups.md) | Non-admin agents submit friction for admin review (deferred); a call reported "not run" that ran; credential guard false positive (done); reminder shows friction, docs and improvement instructions (done); friction detection as its own process; blocked step records its friction | feature, bug | open |
| [tool-refusals-read-as-unknown](tool-refusals-read-as-unknown.md) | `improvement_write` argument mistakes reach the agent as "may or may not have taken effect", and the retry is held as a possible duplicate; cause found, fix awaiting go-ahead | bug, workflow friction | done |
| [notice-delivery-stall](notice-delivery-stall.md) | A staged background notice held the account's loop dispatcher in `followup_tick` for minutes and caused a watchdog restart; cause not found | bug, availability | open |
| [request-site-action-argument](request-site-action-argument.md) | `request_site` refuses the `_action` its published schema lists (reproduced 2026-12-11, closing the "not reproduced" note in the archive) | bug, guidance gap | open |
| [file-read-result-budget](file-read-result-budget.md) | `file_read` returns short docs whole, above the 8 KB result budget, with no byte ceiling on the default page | workflow friction, token economy | open |
| [task-list-empty-field](task-list-empty-field.md) | `task_list_write` refuses a whole step update over an empty optional `section.summary` | workflow friction | open |
| [broker-finish-and-review](broker-finish-and-review.md) | `build_work` `finish` advertises `summary` that it then ignores, and `review` returns the whole 19 KB diff with the digest `finish` needs outside the truncated preview | guidance gap, workflow friction | open |
| [roadmap/improvement-reports](roadmap/improvement-reports.md) | Final Improvement Reports design: server-written intake with sinks (file, admin inbox, GitHub issues), cross-session merging by event key, non-admin users, section-end enforcement, UI | feature | proposed |
| [roadmap/schema-aware-repeat-normalization](roadmap/schema-aware-repeat-normalization.md) | Repeat-guard identity: schema-free canonicalization (`3`/`3.0`, `null`/omitted, negative zero kept) is in; schema-aware step 2 (declared types, defaults, nullable `null`) is planned | correctness risk, workflow friction | proposed |
| [roadmap/browser-save-site](roadmap/browser-save-site.md) | `save_site` (approval for operators, off for members and visitors by default) and `request_site` remember options (this chat or all chats, up to 24 hours); both critical | feature, security | done |

## Archive

- [broker-release-reporting](archive/broker-release-reporting.md): end notice/status commit+stages, failing-test parsing, reused-test labeling, test-selection guidance, and `source="published"` ui_test probe, done 2026-12-06/07.

- [agent-tool-gaps](archive/agent-tool-gaps.md): wrong-draft publish guard, focus trace, `checkout_edit` guidance; `_action` not reproduced, done 2026-12-06.
- [broker-workflow](archive/broker-workflow.md): 6 broker gaps, all done 2026-12-06.
- [build-warnings](archive/build-warnings.md): authority, storage and 112 `Json` sites, done 2026-12-06.
- [compiler-warnings](archive/compiler-warnings.md): all remaining warnings in test, release and default builds, done 2026-12-06.
- [phone-view-swipe](archive/phone-view-swipe.md): swipe test, follow-finger switch, 800 px breakpoint, main page kept across resize and sidebar links, plus a reload regression, done 2026-12-07 (`b74f81be`).
- [run-status-reset](archive/run-status-reset.md): false `waiting`/`failed` status skipped the turn-end task reminder; now checked against running work and failed calls, done 2026-12-07 (`b74fb407`).
- [flaky-press-browser-test](archive/flaky-press-browser-test.md): Chromium back swipe and fixed waits in the press fixture, done 2026-12-06.
- [broker-claim-contention](archive/broker-claim-contention.md): checks blocked by shared claims, refusal and orphan wording, blocker board, queued-claim blockers in `reservations`, claim wait waking late, done 2026-12-10.
- [broker-claims-force-release](archive/broker-claims-force-release.md): owner/admin `take_over` and abandon for orphaned tasks, done 2026-12-09.
- [broker-promotion-conflict](archive/broker-promotion-conflict.md): three-way merge on promotion conflict, preflight crash, done 2026-12-09.
- [broker-and-ui-test-friction](archive/broker-and-ui-test-friction.md): 27 broker and UI-test friction items: 25 done (refusals, notices, queued tasks, paused UI failures with agent acceptance), 2 declined (repeat guard kept), done 2026-12-10.
- [install-and-refusal-hints](archive/install-and-refusal-hints.md): install lineage for never-committed broker installs, truncated install errors, `tree_hash` in results, takeover/reserve/recover refusals, Python test check, done 2026-12-10.

Back to the [documentation index](../index.md).
