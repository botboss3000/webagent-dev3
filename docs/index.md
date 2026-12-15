# Documentation index

Generated at release time from the Markdown documents under `docs/`. Do not edit
this file by hand: set `status` and `summary` in a document's front matter
instead; the title is its front-matter title or first heading. `README.md`,
`_`-prefixed files, and files marked `index: false` are not listed.

## Documents

| Document | Summary | Status |
| --- | --- | --- |
| [V3 ability migration inventory](ability-migration.md) |  | current |
| [V3 Administrator coding contracts](administrator-coding.md) |  | current |
| [Event-driven boot supervision](boot-supervisor.md) |  | current |
| [Build protocol: what any new work must agree to (2026-12-01)](build-protocol.md) |  | current |
| [Capacity: how the server's processors, memory and run limits are shared](capacity.md) |  | current |
| [Chat transcript scrolling](chat-scrolling.md) |  | current |
| [V3 chat widget](chat-widget.md) |  | current |
| [A plain-language tour of WebAgent v3](code-tour.md) |  | current |
| [Compaction and model limits](compaction.md) |  | current |
| [Live model-call context](context-assembly.md) |  | current |
| [Controlled V3 builds and source ownership](controlled-build-scheduler.md) |  | current |
| [Desktop and Android app](desktop-app.md) |  | current |
| [Background issue diagnostics and toast recovery](diagnostics-background-issues.md) |  | current |
| [Native Diagnostics package](diagnostics-package.md) |  | current |
| [V3 diagnostics parity with V2](diagnostics-parity.md) |  | current |
| [Single-call first-message API](direct-messages.md) |  | current |
| [Drop-in abilities and live publication](drop-in-abilities.md) |  | current |
| [Engine modularization plan and ledger](engine-modularization.md) |  | the catalog foundation and first context extraction pilot are implemented, depl… |
| [Send feedback: specification](feedback.md) |  | built by broker task `feedback-relay` |
| [Guest accounts](guest-accounts.md) |  | current |
| [Host administrator specification](host-administrator.md) |  | current |
| [Issue Reporting](issue-reporting.md) |  | living |
| [Live session activity](live-activity.md) |  | current |
| [Logging](logging.md) |  | current |
| [Main Chat and Main Notes](main-chat-main-notes.md) |  | current |
| [V3 session manager — incoming-message gate](manager.md) |  | current |
| [Message policy: sending, stopping, undoing and forking](message-policy.md) |  | current |
| [Model assignment](model-assignment.md) |  | current |
| [V3 orchestration API](orchestration-api.md) |  | implemented in the v3 development release |
| [Dev 3 outbound notifications — Phase 1](outbound-notifications.md) |  | current |
| [Parallel source work and serial V3 releases](parallel-release.md) |  | current |
| [Per-person message limits with an agent](person-limits.md) |  | current |
| [Public pages: landing page and search tags](public-pages.md) |  | current |
| [Recovery policy](recovery-policy.md) |  | current |
| [Optional service modules](removable-modules.md) |  | current |
| [Recreate the development installation from Git](restore-development.md) |  | current |
| [Independent V3 development root](root-migration.md) |  | current |
| [WebAgent v3 security specification](security-spec.md) |  | living document, started 2026-11-20 from the app security audit |
| [Session creation and retry recovery](session-creation.md) |  | current |
| [Native session messaging](session-messaging.md) |  | current |
| [SSD swap: broker host support snapshot](ssd-restore.md) |  | current |
| [Task progress](task-progress.md) |  | current |
| [Tool guidance conversion roadmap](tool-guidance-roadmap.md) |  | current |
| [Tool policy: how a tool call is decided](tool-policy.md) |  | current |
| [WebAgent v3 UI journeys](ui-journeys.md) |  | current |
| [Main-panel pages — authoring conventions](ui-pages.md) |  | current |
| [V3 Build runbook (operator material)](v3-build-runbook.md) |  | never reveals other callers' jobs; administrator Builds views may compare |
| [Web chat appearance and configuration](web-chat-config.md) |  | the surface layer is implemented and released |
| [Widget page triggers](widget-triggers.md) |  | current |
| [V3 workflow and storage decision (Phase 0)](workflow-foundation.md) |  | accepted for the in-process v3 foundation |

## handoffs/

| Document | Summary | Status |
| --- | --- | --- |
| [Handoff: per-session callbacks (stage 1)](handoffs/session-callbacks-stage1.md) |  | current |

## improvements/

| Document | Summary | Status |
| --- | --- | --- |
| [Agent follow-through: investigate before "blocked", record before "expected"](improvements/agent-follow-through.md) |  | guidance done |
| [A system prompt in the bridge tailored to each client](improvements/bridge-client-prompts.md) |  | current |
| [Config port roadmap: legacy `ui/` settings → `web/`](improvements/config-port-roadmap.md) |  | open |
| [Context panel follow-ups](improvements/context-panel-follow-ups.md) |  | done |
| [Deferred features](improvements/deferred-features.md) |  | deferred |
| [file_edit echoes the whole patch back](improvements/file-edit-diff-echo.md) |  | open |
| [Friction review follow-ups](improvements/friction-review-follow-ups.md) |  | open |
| [Loop process hangs on its process-wide gate](improvements/loop-gate-stall.md) |  | open |
| [Background notice delivery held the loop dispatcher](improvements/notice-delivery-stall.md) |  | mitigated, root cause not yet named |
| [Session 18730e5f tool friction](improvements/session-18730e5f-tool-friction.md) |  | proposed |
| [Tool friction from session 4eb24b9d](improvements/session-4eb24b9d-tool-friction.md) |  | prompt fix released 2026-12-12 |
| [Tool friction from session 9b12309b (removed catalog model fix, 2026-12-13)](improvements/session-9b12309b-tool-friction.md) |  | open |
| [Session a3317c77 tool friction](improvements/session-a3317c77-tool-friction.md) |  | open |
| [Per-session context rings](improvements/session-context-rings.md) |  | open |
| [Session f756e50f tool friction](improvements/session-f756e50f-tool-friction.md) |  | open |
| [Shell edge-swipe browser test fails](improvements/shell-edge-swipe-test.md) |  | open |
| [Tool failure visibility](improvements/tool-failure-visibility.md) |  | open |
| [Targeted ui_test checks miss a changed module's .test.cjs and dependent tests](improvements/ui-test-cjs-coverage.md) |  | proposed |
| [ui_test failure notice redacts assertion values](improvements/ui-test-redacted-assertion.md) |  | open |
| [An unfiltered check test times out before any test runs](improvements/unfiltered-check-timeout.md) |  | proposed |
| [Web asset release stamp bump](improvements/web-asset-stamp-bump.md) |  | open |

## improvements/archive/

| Document | Summary | Status |
| --- | --- | --- |
| [Agent tool gaps](improvements/archive/agent-tool-gaps.md) |  | not reproduced 2026-12-06: no schema offers `_action` to `request_credential` |
| [Broker finish and UI test stand-in friction](improvements/archive/broker-and-ui-test-friction.md) |  | done before 2026-12-10: `finish` accepts `summary` and ignores it |
| [Broker claim contention: checks blocked by shared build scopes](improvements/archive/broker-claim-contention.md) |  | resolved 2026-12-09 |
| [Broker Claims Force Release](improvements/archive/broker-claims-force-release.md) |  | current |
| [`build_work` finish and review: a refused release and a 19 KB review dump](improvements/archive/broker-finish-and-review.md) |  | done |
| [Broker: an open task's promotion conflict has no working reconciliation](improvements/archive/broker-promotion-conflict.md) |  | resolved 2026-12-09 |
| [Broker release and check reporting](improvements/archive/broker-release-reporting.md) |  | done 2026-12-06: broker `8b8d99f` leads `status` with a `summary` |
| [Broker workflow gaps (archived)](improvements/archive/broker-workflow.md) |  | done 2026-12-06 |
| [Browser Control friction](improvements/archive/browser-control-friction.md) |  | done |
| [Browser site saving: `save_site` and per-user `request_site`](improvements/archive/browser-save-site.md) |  | current |
| [Build warnings cleanup](improvements/archive/build-warnings.md) |  | done |
| [Ask mode should attempt edits and rely on approval prompts](improvements/archive/chat-mode-approval-prompt.md) |  | current |
| [Remaining compiler warnings](improvements/archive/compiler-warnings.md) |  | done |
| [Task marked complete when work is only a draft](improvements/archive/draft-is-not-completion.md) |  | current |
| [`file_read` returns short documents whole, above the result budget](improvements/archive/file-read-result-budget.md) |  | done 2026-12-11 |
| [file_search stops at its budget and reads like "no matches"](improvements/archive/file-search-budget.md) |  | done |
| [Flaky `press.browser.test.mjs`](improvements/archive/flaky-press-browser-test.md) |  | done |
| [Ability settings hidden from the Abilities page](improvements/archive/hidden-ability-settings.md) |  | done |
| [Broker install, stale-tree and refusal hints](improvements/archive/install-and-refusal-hints.md) |  | resolved 2026-12-10 |
| [Continue after user-message-interrupted tool calls](improvements/archive/interrupted-tool-call-resume.md) |  | current |
| [Phone view swipe between the main page and the chat (archived)](improvements/archive/phone-view-swipe.md) |  | done |
| [`request_site` refuses the `_action` its published schema lists](improvements/archive/request-site-action-argument.md) |  | done |
| [Run status flag and note shown after their run ended](improvements/archive/run-status-reset.md) |  | current |
| [Session 42594818: release recovery friction (r18-r20)](improvements/archive/session-42594818-release-friction.md) |  | done |
| [Tool friction from session 42594818 (chat header tap highlight)](improvements/archive/session-42594818-tool-friction.md) |  | done |
| [Reading another session for a review](improvements/archive/session-review-reading.md) |  | current |
| [Stale task base and the closed Components page](improvements/archive/stale-base-and-closed-gallery.md) |  | done |
| [`task_list_write` refuses a section patch over an empty optional field](improvements/archive/task-list-empty-field.md) |  | done 2026-12-11 |
| [Tool refusals read as "may or may not have taken effect"](improvements/archive/tool-refusals-read-as-unknown.md) |  | done |

## improvements/roadmap/

| Document | Summary | Status |
| --- | --- | --- |
| [Advanced widget: acting on the host site (roadmap)](improvements/roadmap/advanced-widget.md) |  | roadmap, not scheduled |
| [Improvement reports: final design (roadmap)](improvements/roadmap/improvement-reports.md) |  | deferred |
| [Schema-aware normalization of repeat-guard identity](improvements/roadmap/schema-aware-repeat-normalization.md) |  | proposed |
