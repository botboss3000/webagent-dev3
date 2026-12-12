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
| [config-port-roadmap](config-port-roadmap.md) | Which legacy `ui/` settings in `config/` the `web/` code reads: `app-settings.json` audited (chat width moved, full height removed, pull-to-refresh wired, feedback verified, `live_ui_editing` to review); other files not yet audited | migration tracking | open |
| [shell-edge-swipe-test](shell-edge-swipe-test.md) | Phone edge-swipe shell browser test fails alone and in the suite while the feature works on device; published probe cannot run an unchanged test | failing test | open |
| [context-panel-follow-ups](context-panel-follow-ups.md) | Header total and aria-label disagree with the used-only bar; scroll fades and chevrons untested; note composer and Compact now moved to shared components with no panel test, shelf swipe unconfirmed on a phone | bug, accessibility, test coverage, verification gap | open (2 of 3 done, 3 partly) |
| [session-context-rings](session-context-rings.md) | Session rows show activity only, not each session's context usage; design projects two integers into `run_index` at run settle and adds an optional client paint cache | feature, performance, data design | open (design only) |
| [roadmap/advanced-widget](roadmap/advanced-widget.md) | Embedded widget acting on the host site through owner-enabled named actions in the loader script | feature, security | roadmap |
| [friction-review-follow-ups](friction-review-follow-ups.md) | Non-admin agents submit friction for admin review (deferred); a call reported "not run" that ran; credential guard false positive (done); reminder shows friction, docs and improvement instructions (done); friction detection as its own process; blocked step records its friction | feature, bug | open |
| [notice-delivery-stall](notice-delivery-stall.md) | A staged background notice held the account's loop dispatcher in `followup_tick` for minutes and caused a watchdog restart; mitigated, and a write transaction left open on the account database (found on the tester) is now logged and rolled back while its code is traced | bug, availability | open |
| [agent-follow-through](agent-follow-through.md) | Investigate a refusal in `/code` before reporting "blocked"; real friction settled `expected` and promised specs dropped; telling the user a tool is unavailable without calling it | guidance gap, workflow friction | open (1, 2 guidance done in `cb3cec53`; 3 open) |
| [session-4eb24b9d-tool-friction](session-4eb24b9d-tool-friction.md) | Native `grep` refused in bridge runs; parallel `file_edit` digest race; broker refusal and notice gaps; failed-release diagnosis; promotion-conflict resolution; empty search and missing-file errors; Host Admin requests with no notice; a failed release closeout that held 16 claims (pathspec, verification, request replay, pruned artifacts, repeated automatic notes) | workflow friction, bug | open (1 prompt fix `73e91fa1`, 2 done, 4a done, 6d partly, 9a-d done in `61ec2ed6`, `35081ce3`, `d38c470f`, `72444f9b`, `bc71db58`; 9e with the operator) |
| [session-42594818-tool-friction](session-42594818-tool-friction.md) | Oversized/cut file_search; browser read-before-input and script `steps` refusals lack the working call; many browser round trips; build_work finish offers fields it refuses; improvements README over the read budget | workflow friction, guidance gap, token cost | open |
| [bridge-client-prompts](bridge-client-prompts.md) | One system prompt per bridge client naming its own tools and the WebAgent tools to use instead, kept beside each client's tool switches, with a bridge test | feature, workflow friction | partly done (OpenCode prompt `73e91fa1`) |
| [tool-failure-visibility](tool-failure-visibility.md) | A failing native tool hides its error text behind `read_failed`; `check=crate` fails for ability crates excluded from the workspace | workflow friction, diagnosability | open |
| [reservation-awareness](reservation-awareness.md) | Sessions learn another holds their file only on a refused write; closed or adopted tasks keep claims; release friction (`proceed` lease, fresh sync digest, unnamed uncertain blocker, starved adopt, false "queued" on read, no way to tell a finished waiter it is unblocked) | feature, workflow friction | open (2 partly done in `4a933ec5`) |
| [session-a3317c77-tool-friction](session-a3317c77-tool-friction.md) | Root regex file_search times out in `.git`; broad `web/` search over 8 KB; repeated empty searches finding a route's UI caller; this README over one read page | workflow friction, token cost | open |
| [roadmap/improvement-reports](roadmap/improvement-reports.md) | Final Improvement Reports design: server-written intake with sinks (file, admin inbox, GitHub issues), cross-session merging by event key, non-admin users, section-end enforcement, UI | feature | proposed |
| [roadmap/schema-aware-repeat-normalization](roadmap/schema-aware-repeat-normalization.md) | Repeat-guard identity: schema-free canonicalization (`3`/`3.0`, `null`/omitted, negative zero kept) is in; schema-aware step 2 (declared types, defaults, nullable `null`) is planned | correctness risk, workflow friction | proposed |

## Archive

- [session-review-reading](archive/session-review-reading.md): `read_session` `detail: "messages"` with user messages in every view, `search_sessions` `session_id` and `role` filters; releases `dbe578b0`, `80e5edd3`, hotfix `5bf42a2f`; verified live, done 2026-12-12.
- [draft-is-not-completion](archive/draft-is-not-completion.md): codebase_admin and task_progress skills say an edit request authorises release unless draft-only, and an unreleased draft keeps its step `in_progress`, done 2026-12-11 (d322772a).
- [chat-mode-approval-prompt](archive/chat-mode-approval-prompt.md): the base skill says Ask mode never stops requested work: make the call and let its approval card ask, done 2026-12-11 (d322772a).
- [interrupted-tool-call-resume](archive/interrupted-tool-call-resume.md): the base skill tells the agent a `not_run` interruption is not a stop and to re-issue the call (fresh request ID/digest; read state first for uncertain writes); the runtime's `not_run` text says the same, done 2026-12-11 (d322772a).
- [request-site-action-argument](archive/request-site-action-argument.md): protected tools accept the `_action` their published schema offers; the argument check leaves it to the action ledger, done 2026-12-11.
- [broker-finish-and-review](archive/broker-finish-and-review.md): `build_work` `finish` refuses `summary` with the working call shape; `review` leads with the digest and per-file counts and bounds its diff, done 2026-12-11.
- [file-search-budget](archive/file-search-budget.md): a cut-short `file_search` names its budget, the unsearched entries and a `Next:` call, done 2026-12-11.
- [browser-save-site](archive/browser-save-site.md): save_site and request_site remember options in 8aabd1a; the Allow site answer sent as the user's message in 0554387 (after 7dd338a's notice was replaced); verified live, done 2026-12-11.
- [tool-refusals-read-as-unknown](archive/tool-refusals-read-as-unknown.md): b0fa652: argument refusals of native tools are reported as rejected with the reason; verified live in test chat 1fa37026, done 2026-12-11.
- [hidden-ability-settings](archive/hidden-ability-settings.md): 45a7bee: every ability's manifest settings are shown; 22 unused settings removed; checked at phone and desktop width, done 2026-12-11.
- [stale-base-and-closed-gallery](archive/stale-base-and-closed-gallery.md): Item 1 (base_behind in preflight) 2026-12-08; item 2 (Components page for agent browsers) in a7dec94, verified live in test chat 7e17d44f, done 2026-12-11.
- [browser-control-friction](archive/browser-control-friction.md): Items 1-11 done (item 5 by the same-step test sign-in wait). Releases: 1818efb, 58711b2, 5a3ed6b, a286c41, 9ebd212, 8aae4f9, eb03d2e, 8aabd1a, 1921aa5; verified live in test chats aa9c662a, f032f581, 7e17d44f and 2e4596e5, done 2026-12-11.
- [file-read-result-budget](archive/file-read-result-budget.md): a `file_read` without `limit` pages at 6000 bytes with a continue hint, done 2026-12-11.
- [task-list-empty-field](archive/task-list-empty-field.md): empty `section.summary` on `task_list_write` means unchanged, done 2026-12-11.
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
