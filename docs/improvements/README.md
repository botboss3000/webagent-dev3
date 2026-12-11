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
| [browser-control-friction](browser-control-friction.md) | App address missing from guidance; `emulate`/`viewport` confusion; admin after `test_login` (done: owner field, not admin); signed-in navigate address form (explained, guidance open); `test_login` and browser calls in one step race (guidance done); guessed selectors vs "Open <name>" labels (done); restart fails to start on an open browser (fix unverified); browser opens addresses neither allow-listed nor approved via `request_site` (security); chat cannot be checked at phone width | security, guidance gap, bug, verification gap | open (2 of 9 done) |
| [browser-save-site](browser-save-site.md) | Owner-only `save_site` and per-user `request_site` with remember option, both on the protected credential-style form; 5 open questions | feature, security | open |
| [broker-and-ui-test-friction](broker-and-ui-test-friction.md) | `finish` refuses `summary` (done); brittle scroll-anchor test stand-in (done); `check`/`finish` argument refusals (done); stale check on edit (done); draft regex refused (done); cut write hides digest (done); `broker_id:"new"` write refused (done); full-suite timeouts name no test (done); dependency-bases message names no action (done); bridge `flag:`/`note:` lines leak (done); `finish` on closed task returns old job (done); `reopen` refusal hides bad argument (done); interrupted release holds claims (done); `wait` never woke queued tasks (done); unrelated UI timeout (done); stale checks (done); real-overflow fade test coverage (done); phone drawer closes only after page render (done); fresh-task first write demands a digest (declined: guidance); duplicate guard holds a known-failed call (declined: guidance); release status buries commit, stages and closeout past the cut (done); waiver refusal hides closed task (done); reopen values missing from failure notice (done); duplicate guard seen again (declined); known failures re-waived per task (done); UI tests first run at release (done); a subpage back press dropped during its 220 ms transition (done); `note` takes different argument names from other actions (done) | workflow friction, flaky, token waste, misleading results, oversized result, test coverage | done (25 of 27 done, 2 declined) |
| [config-port-roadmap](config-port-roadmap.md) | Which legacy `ui/` settings in `config/` the `web/` code reads: `app-settings.json` audited (chat width moved, full height removed, pull-to-refresh wired, feedback verified, `live_ui_editing` to review); other files not yet audited | migration tracking | open |
| [stale-base-and-closed-gallery](stale-base-and-closed-gallery.md) | Broker task base behind a release without warning (done 2026-12-08: `base_behind` in preflight); agent browser cannot open the Components page | workflow friction, verification gap | open (1 of 2 done) |
| [install-and-refusal-hints](install-and-refusal-hints.md) | Installed-but-uncommitted release blocks every later install; truncated install error; `tree_hash` returned by no action; `take_over`/`reserve`/`recover` refusal gaps; install → finish lifecycle missing from the skill; no Python test stage; read-only duplicate guard; "approved and running" reads as success; `/code` path form; one message for two host-source refusals | workflow friction, misleading results, guidance gap, test coverage | open |
| [shell-edge-swipe-test](shell-edge-swipe-test.md) | Phone edge-swipe shell browser test fails alone and in the suite while the feature works on device; published probe cannot run an unchanged test | failing test | open |
| [context-panel-follow-ups](context-panel-follow-ups.md) | Header total and aria-label disagree with the used-only bar; scroll fades and chevrons untested; note composer and Compact now moved to shared components with no panel test, shelf swipe unconfirmed on a phone | bug, accessibility, test coverage, verification gap | open |
| [session-context-rings](session-context-rings.md) | Session rows show activity only, not each session's context usage; design projects two integers into `run_index` at run settle and adds an optional client paint cache | feature, performance, data design | open (design only) |
| [hidden-ability-settings](hidden-ability-settings.md) | Manifest settings of 8 abilities never shown on the Abilities page (allow-list renderer) | bug | open |
| [file-search-budget](file-search-budget.md) | Literal/regex `file_search` stops at its budget on `abilities/` and the whole checkout, and the result reads like "no matches" | workflow friction, correctness risk | open |
| [friction-review-follow-ups](friction-review-follow-ups.md) | Non-admin agents submit friction for admin review (deferred); a call reported "not run" that ran; credential guard false positive; reminder shows friction, docs and improvement instructions (done); friction detection as its own process; blocked step records its friction | feature, bug | open |
| [roadmap/improvement-reports](roadmap/improvement-reports.md) | Final Improvement Reports design: server-written intake with sinks (file, admin inbox, GitHub issues), cross-session merging by event key, non-admin users, section-end enforcement, UI | feature | proposed |
| [roadmap/schema-aware-repeat-normalization](roadmap/schema-aware-repeat-normalization.md) | Repeat-guard identity: schema-free canonicalization (`3`/`3.0`, `null`/omitted, negative zero kept) is in; schema-aware step 2 (declared types, defaults, nullable `null`) is planned | correctness risk, workflow friction | proposed |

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

Back to the [documentation index](../index.md).
