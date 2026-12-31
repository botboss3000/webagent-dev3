# Documentation index

Generated at release time from the Markdown documents under `docs/`. Do not edit
this file by hand: set `status` and `summary` in a document's front matter
instead; the title is its front-matter title or first heading. `README.md`,
`_`-prefixed files, and files marked `index: false` are not listed.

## Documents

| Document | Summary | Status |
| --- | --- | --- |
| [V3 ability migration inventory](ability-migration.md) | v2→v3 ability migration inventory | inventory |
| [Account databases](account-databases.md) | Where the account records are stored: in app.db today, planned in a file of their own with its own key; the index, the one-time move, what every start checks, and the command that copies them back | wip |
| [Chat style templates for new agents](agent-chat-templates.md) | Chat style templates on the Create agent page and the Chat designer — the Chat style picker (No template, WebAgent default, saved looks), where the template files live, their template-styled session bar in desktop and phone headers, their compact Session button in the widget header, and how a template is written into the new agent's web chat overlay | living |
| [Agent instructions](agent-instructions.md) | Agent instructions - the profile prompt made from the agent's name, short name and description, and the prompt slots: the Prompts page of the agent's Abilities, kept versions with compare and restore, who may delete history, and the New agent field. | living |
| [Agents' own skills](agent-own-skills.md) | Agents' own skills - selectable skills saved for one agent without a release - and the single skill argument of load_skill that loads them beside bundled skills. | living |
| [Messages between users and the administrators](app-messages.md) | Messages between app users and the administrators - conversations, announcements, the administrators' agent tools, whose turn it is, limits, the two pages, the unread number, the pop-up and phone notifications, clean-up, and the contract for other parts of the app | current |
| [Reading attached documents](attachment-extraction.md) | Attached PDF, Word, Excel and OpenDocument files are read once at upload by an isolated child process; the text becomes the attachment's text, a failure gives one plain line and never blocks the upload. | current |
| [Protected copy of account events](audit-copy.md) | The host's protected copy of account events, its status file, and when administrators are warned about it | living |
| [Auto-plus](auto-plus.md) | Auto-plus - Release A counts repeated failures per chat and measures when a chat would have moved up to a stronger model and back (nothing moves yet); moves, tools and Plus plan access are planned | living |
| [Billing: the app's side](billing.md) | The app's side of the private billing program - who pays, when catalog models may start or pause, tier changes, the connection and its faults, what owners see, and the administrator's pages | living |
| [Event-driven boot supervision](boot-supervisor.md) | Boot supervisor contract and sandbox | living |
| [Branding](branding.md) | Where the product name, tagline, colours, logos and web addresses live (brand/), how to change them, the release check that stops typed names, and the rename checklist | living |
| [Broker steward](broker-steward.md) | Broker steward design. An append-only coordination event log, a detector that turns stuck states into incidents, the Builds page Steward lane, and a steward agent that clears broker-level blockers, messages owners of session-owned ones and opens fix tasks; it approves no cards. | current |
| [Browser Extension actions](browser-extension-actions.md) | Browser Extension actions: clicks and their results, new tabs, page dialogs, reads while loading, unmarked controls and modals, describe and bound input | spec |
| [Browser Extension take-over and safety checks](browser-extension-takeover.md) | Browser Extension take-over and safety checks: take-over, failed loads, wait_for, hover, wheel, covers, the agent's bar, and whether a refused action started | spec |
| [Browser Extension: page testing (0.18.1)](browser-extension-testing.md) | Browser Extension 0.18.1, browser_test in the person's own browser - read-only page measures in Chrome and Firefox, page size, keyboard and display settings in Chrome with their undo | spec |
| [Browser Extension](browser-extension.md) | Browser Extension builds, linking and app sites, icons, renaming, and submitting to the Chrome and Firefox stores | spec |
| [The Browser page of an agent](browser-page.md) | The Browser page of an agent, a browser that runs in the person's own tab, for the person and the agent; how the agent works in it, how a chat in the app or on a website shows it, what the server passes on, its limits, what is kept on the device, and how to update the engine | living |
| [Which websites an agent's browser opens](browser-sites.md) | Which websites an agent's browser opens, in every browser it can work in - the Unrestricted, Allowed sites and Blocked sites settings, what is always closed, what visitors get, how the Browser page keeps the person to the same sites, and where each check runs | living |
| [Build Auditor modes](build-audit-modes.md) | The three modes of the Build Auditor agent (pre-build, dispute, late audit), where their text lives, and the rules for the agent | living |
| [Build audit pipeline](build-audit.md) | Broker-owned build audit pipeline — one Build Auditor (modes prebuild, dispute, postbuild) on a frontier model, versioned intent, test reviews, audit cards, tier rules, parked releases and the audit time limit, feedback, shadow controls, send-backs and dispute results delivered to the builder chat, the late audit of a release no pre-build verdict judged, the report-only auditor and the performance tracker; the audit judges the requests the task list cites, later chat messages re-judge ask cards, the audit judges a fingerprint of the task's own change, the third send-back asks the user, and a builder may dispute numbered findings of a send-back | living |
| [Build lessons](build-lessons.md) | Build lessons: short hints shown to building sessions at edit and failure, how they are matched and bounded, answers, automatic retirement, flags and suggested candidates, what the Builds page shows, and which numbers are measured | living |
| [Build protocol: what any new work must agree to (2026-12-01)](build-protocol.md) | Unified plan gates every new build is checked against | living |
| [Capacity: how the server's processors, memory and run limits are shared](capacity.md) | Server capacity limits and how to choose values | living (maintained by codebase_admin skill) |
| [Chat transcript scrolling](chat-scrolling.md) | Chat transcript scrolling: where a sent message lands, the send animation, following and snapping, the drawn window, the saved place per session, the scroll debug trace | living |
| [V3 chat widget](chat-widget.md) | Website chat widget config, floating window, side panel or in-page layout, loader, returning visitors (resume tokens follow guest retention; one guest per website across its agents) and guest caps (shared with app guests) | spec |
| [A plain-language tour of WebAgent v3](code-tour.md) | Plain-language architecture tour | living |
| [Compaction and model limits](compaction.md) | Model limits (agent-wide ceiling), folds, merges, block compaction, summary retries, major reorders, summarizer, task folds, keep-alive | living |
| [Live model-call context](context-assembly.md) | What goes into each model call: placement, per-step guidance (with the requester's local time), task list in context, provider projection, dedup | living |
| [Controlled V3 builds and source ownership](controlled-build-scheduler.md) | Build scheduler actions and policy, including the 12-21 lock, check-reuse and pressure settings | runbook |
| [Credential requests](credential-requests.md) | How an agent asks a person for a credential - request_credential and the connect actions that open the credential box themselves | living |
| [The critical tool guard](critical-tool-guard.md) | The critical tool guard: did the user ask for this call, approvals at automation setup, and the whose-money answer (record only) | living |
| [Designer agent](designer-agent.md) | The Designer agent behind the Chat designer's message box. Hidden, private, self-erasing sessions (one per clicked element); designer_propose, designer_read_element and designer_add_picture, which change only the unsaved draft; delivery bound to the person, the designed agent and the request; the 7-day message limit; the built-in shared_designer agent and its config/system/designer.json on/off switch and audience (administrators by default, or everyone); the message box by the click (GET /designer with available and matcher, the lock, result line, Undo, chips), the page's settings matcher (sure, unsure, hand over; per-element list; scoring test), Make with AI, a mode per task, the paid picture limit, the shared whole-value merge rule, and no naming, notices or status call for hidden sessions. Server, page and built-in agent built; ships off. | wip |
| [Desktop and Android app](desktop-app.md) | Desktop app packaging and bridges | spec |
| [Diagnostics settings, and the retired background-issue reports](diagnostics-background-issues.md) | Diagnostics settings and package lifecycle, and why browser background-issue reports were removed (script-error reports replaced them). | current |
| [Single-call first-message API](direct-messages.md) | Direct-message contract (limits, 409 reuse) | contract |
| [dispatch_work: one row per piece of scheduler work](dispatch-work.md) | The per-account dispatch_work table (one plain row per piece of scheduler work, kept in the same transaction by triggers); release 1 writes and compares it; release 2 adds the read switch, off by default (the plain read still decides); removal of the old reads is planned | wip |
| [Drop-in abilities and live publication](drop-in-abilities.md) | Plugin/ability package contract, publication lane | contract |
| [Engine modularization plan and ledger](engine-modularization.md) | Engine interfaces, boot/background-service extraction ledger | ledger |
| [Send feedback: specification](feedback.md) | In-app feedback relay | spec |
| [Guest accounts](guest-accounts.md) | Guest accounts: the anonymous-tier marker, open-mode guests, the in-place sign-up upgrade (quota skip, session rotation, kept chats), `/login` and `/signup` in the chat, one guest per website (app cookie, widget site token), the sign-in warning, guest admission (per-agent caps, app protection, busy message), retention (the minute retention pass, rolling sign-in, dry run, audit, ended sign-in sweep), the guest archive (expired chats kept for the agent owner, the guest notice, owner-only card, archive space, yearly clean-up) and the creation log (persistent daily caps, refusals, pruning to daily counts, Users page view) | spec |
| [Host administrator specification](host-administrator.md) | Administrator services and their separation from the app; host and broker control for agents and operators, approvals, undo by layer, broker startup readiness wait | living (cite security-spec IDs) |
| [Issue Reporting](issue-reporting.md) | Issue Reporting ability: the shared tracker at `db/issues.db` with its rolling hourly backup, its features/entries/occurrences/comments/links tables, verify stamps, the write/read/manage tools (signature-exact intake appends an occurrence while fuzzy matches become suggested/regards links, relate/unlink verdicts, deferred parking, unverified fixes awaiting confirmation, revise keeps replaced text as a comment, threshold calibration), filing per capability level chosen by the agent owner (visitors included, with per-visitor and per-agent visitor limits and a no-name consent card), administrator-only read and manage, the operator write route, resolve-many and merge, occurrences grouped into causes with per-cause resolve_cause verdicts and came-back flags; friction the app detects and files, one entry per cause, opened at once or after repeats, coming back on the same entry after a fix; system failures (failed runs, provider errors, error log lines, HTTP 500s, uncertain actions, dependency scan and nightly test failures, broker start and broker-side release failures) filed through the same intake, capped at 20 new detected entries a day; the chat Issues tracker panel; the Issues admin page and its routes | living |
| [Live session activity](live-activity.md) | Live session signal (`isLive`, `.session-live`), shared status words and every chat indicator that shows activity, including the composer's progress control | living |
| [Live preview](live-preview.md) | Live preview - an administrator sees the unreleased page edits of every open task combined in the real app; how the copy is merged, conflicts and versions, a task's own view, and the panel on the Builds page | current |
| [Logging](logging.md) | Log levels per target (`config/system/logging.json`), development-only lines, loop dispatch diagnostics, the loop gate's two lines, a model step's read-only windows and step hold counters, standard-error output | living |
| [Main Chat and Main Notes](main-chat-main-notes.md) | Main chat / main notes settings, ability-off behavior, one per user per agent | spec |
| [V3 session manager — incoming-message gate](manager.md) | Incoming-message review - who is reviewed, states, what a refused message gives back, scheduler, the owner's list of refused messages | spec |
| [Message policy: sending, stopping, undoing and forking](message-policy.md) | How a tool or chat message is sent, stopped, undone or forked | living |
| [Model assignment](model-assignment.md) | Which model serves each kind of call, backups, pinning, Claude API wire format | living |
| [Model health](model-health.md) | Shared model health records, inactive model skipping, failure rules, the probe schedule, in-app notices and model-problem push | living |
| [Model providers](model-providers.md) | Adding a model provider with one settings file, its fields, a person's own Custom provider, testing, the "Not tested" mark, and which address a saved key belongs to | living |
| [Model usage](model-usage.md) | Which model each call counts under (compaction and Run status calls), model usage totals and analytics routes, batched totals, one report at a time, one record per Model catalog call | living |
| [V3 orchestration API](orchestration-api.md) | Admin/orchestration API routes and auth | API reference |
| [Dev 3 outbound notifications — Phase 1](outbound-notifications.md) | Outbound notifications contract, including per-session callbacks | contract |
| [Build plan: outside agents use a WebAgent agent (MCP and A2A)](outside-agents.md) | Outside agents use a WebAgent agent over MCP and A2A - overview, decisions, risks | current |
| [Page previews at their own address](page-previews.md) | The separate web address for page previews (built, switched off - no address connected) — what it answers, how a preview is opened, its sample data and its settings. | current |
| [Per-person message limits with an agent](person-limits.md) | Who can use an agent (Registered or Visitors) and per-person message limits: operator levels, owner plan ceilings, the people-at-once queue, who pays for guests, guest limits and retention (enforced) and the creation log settings | spec |
| [Plans page and pricing](plans-page.md) | The Plans page and the landing page's pricing - where words, limits and prices come from, how Plus and top-ups are bought, what is only mock data (the Pro plan), and what Pro needs to become real | living |
| [Public pages: landing page and search tags](public-pages.md) | Landing page files and fonts, its real approval cards, search and link-preview tags, the `search` descriptions in the app settings | living |
| [Push notifications: implementation](push-notifications-implementation.md) | Push notification implementation - code map, sender and its checks, routes, ended devices, service worker and page side; releases 1 to 3 | current |
| [Push notifications on a person's own devices](push-notifications.md) | Browser notifications on a person's own devices (Web Push) - run events, requests for staff, model problems, messages from the team, the queue, devices, settings, server key, encryption, address rules, opening the right chat, backup restore; releases 1 to 3 of 4 (the installed app planned) | current |
| [Recovery policy](recovery-policy.md) | Failure classes, retries, run limits by agent level and owner's plan, bridge route model detection and timers, and a build finish that got no broker reply | living |
| [Optional service modules](removable-modules.md) | Removable module lifecycle | product |
| [Recreate the development installation from Git](restore-development.md) | Recreate the dev installation from Git | runbook |
| [Scout](scout.md) | Scout narrows a focused file_read, file_search, web_read, shell or build_work log result (and file_edit locate) to the matching lines using search, the Scout decision model (with a second line-level pass, or a text model standing in) and the Helper text model | living |
| [Secret guard](secret-guard.md) | The secret guard - a fixed check (no model) that stops secrets in what people send an agent and masks them in its replies | living |
| [WebAgent v3 security specification](security-spec.md) | Security requirements with IDs, threat model, accepted risks | living (cite requirement IDs) |
| [Session creation and retry recovery](session-creation.md) | Session-creation contract and status codes, including the optional callback | contract |
| [Native session messaging](session-messaging.md) | Native cross-session messaging (steer/now) | living |
| [Session list sections](session-sections.md) | Session list section mode — six fixed status sections, Settled and Archived marks, the shelf (starred agents, group reads, instant changes) and Sessions page layout, and the server settled field | current |
| [Shared conversations](shared-conversations.md) | Chats with several people - links and joining, staff of the agent joining and asking them for help, seeing the whole chat or only from joining, tools that are not for joined people, who may decide, stop and answer what, People messages, the people record, Auto, who is speaking, leaving and removal, limits | living |
| [Shop](shop.md) | The Shop ability: an agent's own Shopify or WooCommerce shop, product search, the shop's payment link, a customer's own order status and their refund request to staff; connection storage and its secret | current |
| [Storage limits](storage-limits.md) | Per-user storage limit - what is counted, levels and notices, the storage panel and auto-cleanup, what is never deleted | current |
| [Switched-off build features](switched-off-build-features.md) | Broker features that are built but switched off, only recording, or on without proven benefit - what each was meant to do, what was measured with job IDs, why it fell short, its cost, and what another trial needs | living (update it in the release that switches a broker feature on or off, or removes it) |
| [Task progress](task-progress.md) | Session task list: filing, steps, the Plan line of a code change, the closeout step (docs), turn-end nudges (including unreleased broker work the run edited, the tool-error issue reminder and the ask_user_form hints), on and off (the Abilities page toggle), settings | living |
| [Tool guidance conversion roadmap](tool-guidance-roadmap.md) | Tool guidance conversion roadmap: four-layer split progress, per-tool index, tally | roadmap |
| [Tool policy: how a tool call is decided](tool-policy.md) | Tool decisions, saved approvals, gates, history retention, tool guidance layers (intended design) | living |
| [Interface components](ui-components.md) | The standard interface components: which one to use for what, how the app and the chat share them, when a new one is justified, which ones the build auditor holds a release for, and what is being merged | living |
| [WebAgent v3 UI journeys](ui-journeys.md) | UI routes and acceptance journeys | living (route registry) |
| [Main-panel pages — authoring conventions](ui-pages.md) | How a main-panel page is added in web/ — files, the shell route, the page catalog, administrator pages and module pages. | contract |
| [V3 Build runbook (operator material)](v3-build-runbook.md) | Host-side build/prune/opt-in procedures | runbook |
| [Web chat appearance and configuration](web-chat-config.md) | Web chat appearance and configuration: the per-agent welcome text and starter questions in an empty chat, surface schema, styles, per-agent overrides, background images behind any element, the shared control registry, line-based composer sizing (`min_lines`/`max_lines`, font/line height, padding on top), top-bottom fades, the control popover panel, the former Chat configurator page (gone; replaced by the Chat designer), the Chat designer page (press a part of the sample chat to edit it, a message box by the click, the options panel with the whole chat's options when nothing is picked, Common/Desktop/Mobile/Widget columns, its phone sheet on the shared shelf, Design and Content per part with the footer's and header's layout grid, the session list and Chat options drawn open), the composer's notices strip and staged files, the phone card's clipped corners following the composer pill, and the shared slide-in shelf (`web/components/shelf/`, from the left, right or bottom edge) that slides and fades the phone session shelf and sidebar drawer in and out inside the active view card so its per-agent corners and border frame them, and the header's session bar (`session-title`) and compact `session-button` control | living (surface layer released) |
| [Widget page triggers](widget-triggers.md) | Widget page triggers: events, rules, suggestions, the app's corner chat | spec |
| [V3 workflow and storage decision (Phase 0)](workflow-foundation.md) | Record ownership, workflow checks, storage | living |

## build-audit/

| Document | Summary | Status |
| --- | --- | --- |
| [Late audit](build-audit/late-audit.md) | Audits of releases that are already live — the automatic late audit of a release nobody judged, and "Audit now" on a build's card | living |
| [One build's audits](build-audit/per-build.md) | One build's own audits — the switches "Audit before release" and "Audit after release", what the card shows, and handing an audit to an agent outside the app | living |
| [Build audit: records, cards and tracker](build-audit/records.md) | What the build audit stores: the versioned intent record and its amendments, audit cards, shadow controls, tier log, feedback groups, accuracy and the performance tracker | living |
| [Build audit: send-backs and disputes](build-audit/send-backs.md) | What happens after the build auditor sends a release back: repeat audits, questions to the user, recorded decisions, disputes and the messages a builder gets | living |

## improvements/

| Document | Summary | Status |
| --- | --- | --- |
| [Agent follow-through: investigate before "blocked", record before "expected"](improvements/agent-follow-through.md) | Legacy backlog, partly done. Investigating refusals; dropped specs; unchecked unavailable results; UI bugs diagnosed without the focus trace; new tests not run on published source. | wip |
| [A system prompt in the bridge tailored to each client](improvements/bridge-client-prompts.md) | Legacy backlog, partly done. One system prompt per bridge client. | wip |
| [Config port roadmap: legacy `ui/` settings → `web/`](improvements/config-port-roadmap.md) | Legacy backlog. Legacy ui/ settings still read by web/. | open |
| [Context panel follow-ups](improvements/context-panel-follow-ups.md) | Legacy backlog, partly done. Context panel totals, fades and test gaps. | wip |
| [Deferred features](improvements/deferred-features.md) | Legacy backlog. Per-tool publish hints; unused web module finder. | deferred |
| [Friction review follow-ups](improvements/friction-review-follow-ups.md) | Legacy backlog, partly done. Friction review for non-admins and related gaps. | wip |
| [Loop process hangs on its process-wide gate](improvements/loop-gate-stall.md) | Legacy backlog, partly done. The loop hangs on its process-wide gate until the watchdog restarts it. | wip |
| [Background notice delivery held the loop dispatcher](improvements/notice-delivery-stall.md) | Legacy backlog. A background notice stalled the loop dispatcher; mitigated, root cause not yet named. | open |
| [Session 18730e5f tool friction](improvements/session-18730e5f-tool-friction.md) | Legacy backlog. Ambiguous publish refusal; wrong write hints; 20 KB load_skill; no search over a stored result. | open |
| [Tool friction from session 4eb24b9d](improvements/session-4eb24b9d-tool-friction.md) | Legacy backlog, partly done. Bridge grep, digest races, broker refusals and closeout. | wip |
| [Tool friction from session 9b12309b (removed catalog model fix, 2026-12-13)](improvements/session-9b12309b-tool-friction.md) | Legacy backlog. not_run for a call that ran; edits staling running checks; digest-less refusal; empty filtered search; clipped match lines; paged reads; models catalog fixture. | open |
| [Session a3317c77 tool friction](improvements/session-a3317c77-tool-friction.md) | Legacy backlog. Search timeouts and empty searches, broker sync and notice gaps, file-tool and browser guidance, ui_test load errors. | open |
| [Per-session context rings](improvements/session-context-rings.md) | Legacy backlog, design. Per-session context usage in session rows. | proposed |
| [Session f756e50f tool friction](improvements/session-f756e50f-tool-friction.md) | Legacy backlog. Playwright selectors in browser_input; task_list_write after restart; 142 KB build status; stale test sign-in. | open |
| [Shell edge-swipe browser test fails](improvements/shell-edge-swipe-test.md) | Legacy backlog. Phone edge-swipe browser test fails though the feature works. | open |
| [Tool failure visibility](improvements/tool-failure-visibility.md) | Legacy backlog. Hidden native tool errors; check=crate for ability crates. | open |
| [Targeted ui_test checks miss a changed module's .test.cjs and dependent tests](improvements/ui-test-cjs-coverage.md) | Legacy backlog. Targeted ui_test checks miss a changed module's .test.cjs and dependent tests. | proposed |
| [ui_test failure notice redacts assertion values](improvements/ui-test-redacted-assertion.md) | Legacy backlog. The ui_test failure notice redacts assertion values. | open |
| [An unfiltered check test times out before any test runs](improvements/unfiltered-check-timeout.md) | Legacy backlog. An unfiltered check test times out before any test runs. | proposed |

## improvements/archive/

| Document | Summary | Status |
| --- | --- | --- |
| [Agent tool gaps](improvements/archive/agent-tool-gaps.md) | Archived, closed. Agent tool gaps found 2026-12-06 (request_credential _action not reproduced; the rest fixed). | done |
| [Broker finish and UI test stand-in friction](improvements/archive/broker-and-ui-test-friction.md) | Archived, done. Broker finish and UI test stand-in friction. | done |
| [Broker claim contention: checks blocked by shared build scopes](improvements/archive/broker-claim-contention.md) | Archived, resolved. Checks blocked by shared build claim scopes. | done |
| [Broker Claims Force Release](improvements/archive/broker-claims-force-release.md) | Archived, resolved. An orphaned broker task kept its claims; take_over and admin abandon fixed it. | done |
| [`build_work` finish and review: a refused release and a 19 KB review dump](improvements/archive/broker-finish-and-review.md) | Archived, done. A refused finish summary and an oversized review result. | done |
| [Broker: an open task's promotion conflict has no working reconciliation](improvements/archive/broker-promotion-conflict.md) | Archived, resolved. An open task's promotion conflict had no working reconciliation. | done |
| [Broker release and check reporting](improvements/archive/broker-release-reporting.md) | Archived, done. Broker release and check reporting. | done |
| [Broker workflow gaps (archived)](improvements/archive/broker-workflow.md) | Archived, done. Six broker workflow gaps, all fixed and released. | done |
| [Browser Control friction](improvements/archive/browser-control-friction.md) | Archived, done. Browser Control friction found while checking the app. | done |
| [Browser site saving: `save_site` and per-user `request_site`](improvements/archive/browser-save-site.md) | Archived, built. Browser site saving with save_site and per-user request_site. | done |
| [Build warnings cleanup](improvements/archive/build-warnings.md) | Archived, done. Build warnings cleanup. | done |
| [Ask mode should attempt edits and rely on approval prompts](improvements/archive/chat-mode-approval-prompt.md) | Archived, done. Ask mode should attempt edits and rely on approval prompts. | done |
| [Remaining compiler warnings](improvements/archive/compiler-warnings.md) | Archived, done. Remaining compiler warnings after the build warnings cleanup. | done |
| [Task marked complete when work is only a draft](improvements/archive/draft-is-not-completion.md) | Archived, done. A task was marked complete when its work was only a draft. | done |
| [`file_read` returns short documents whole, above the result budget](improvements/archive/file-read-result-budget.md) | Archived, done. file_read returns short documents whole, above the result budget. | done |
| [file_search stops at its budget and reads like "no matches"](improvements/archive/file-search-budget.md) | Archived, done. file_search stopped at its budget and read like no matches. | done |
| [Flaky `press.browser.test.mjs`](improvements/archive/flaky-press-browser-test.md) | Archived, done. Flaky press.browser.test.mjs. | done |
| [Ability settings hidden from the Abilities page](improvements/archive/hidden-ability-settings.md) | Archived, done. Ability settings hidden from the Abilities page. | done |
| [Broker install, stale-tree and refusal hints](improvements/archive/install-and-refusal-hints.md) | Archived, resolved. Broker install, stale-tree and refusal hints. | done |
| [Continue after user-message-interrupted tool calls](improvements/archive/interrupted-tool-call-resume.md) | Archived, done. Continue after tool calls interrupted by a user message. | done |
| [Phone view swipe between the main page and the chat (archived)](improvements/archive/phone-view-swipe.md) | Archived, done. Phone view swipe between the main page and the chat. | done |
| [`request_site` refuses the `_action` its published schema lists](improvements/archive/request-site-action-argument.md) | Archived, done. request_site refused the _action its published schema listed. | done |
| [Run status flag and note shown after their run ended](improvements/archive/run-status-reset.md) | Archived, done. A run status flag and note were shown after their run ended. | done |
| [Session 42594818: release recovery friction (r18-r20)](improvements/archive/session-42594818-release-friction.md) | Archived, done. Release recovery friction in session 42594818. | done |
| [Tool friction from session 42594818 (chat header tap highlight)](improvements/archive/session-42594818-tool-friction.md) | Archived, done. Tool friction from session 42594818 (chat header tap highlight). | done |
| [Reading another session for a review](improvements/archive/session-review-reading.md) | Archived, done. Reading another session for a review. | done |
| [Stale task base and the closed Components page](improvements/archive/stale-base-and-closed-gallery.md) | Archived, done. Stale task base and the closed Components page. | done |
| [`task_list_write` refuses a section patch over an empty optional field](improvements/archive/task-list-empty-field.md) | Archived, done. task_list_write refused a section patch over an empty optional field. | done |
| [Tool refusals read as "may or may not have taken effect"](improvements/archive/tool-refusals-read-as-unknown.md) | Archived, done. Tool refusals read as may or may not have taken effect. | done |

## outside-agents/

| Document | Summary | Status |
| --- | --- | --- |
| [Outside agents over A2A](outside-agents/a2a.md) | The A2A 1.0 endpoint of outside agents - card, messages, states, streaming, call-backs | current |
| [Design, part ACCESS: data, rules and tests](outside-agents/access-data.md) | Outside-agent connections in the database: types, tables, state changes, rules and their tests | current |
| [Design, part ACCESS: signing in and the connect page](outside-agents/access-sign-in.md) | Signing in an outside agent: addresses and answers, client identity, the connect page, the credential kind | current |
| [Design, part ACCESS: connections, visitors and the switches](outside-agents/access.md) | Connections of outside agents: the steps, the check on every request, visitors, switches, limits, cancel | current |
| [Design: direct tool use ("act as the agent"), the run part](outside-agents/direct-tools.md) | Running the agent's tools for an outside caller (outside agents, part of the plan) | planned |
| [Outside agents: special situations of the handover](outside-agents/handover-cases.md) | Special situations, label, files, tests and releases of the handover to the person | current |
| [Outside agents: the link, its page, messages and Stop](outside-agents/handover-page.md) | The page behind an outside agent's link, the person's messages and Stop, and why the agent cannot answer itself | current |
| [Design, part "handover": everything that needs the person](outside-agents/handover.md) | Requests to the person of an outside agent - records, states, how the work goes on | current |
| [Outside agents: shared data model and interfaces](outside-agents/interfaces.md) | Shared names, settings, tables, addresses and crate interfaces of outside-agent access | current |
| [Outside-agent endpoints: limits, code and tests](outside-agents/protocols-build.md) | Limits, code, tables, special situations, tests and releases of the MCP and A2A endpoints | current |
| [Design: the MCP and A2A endpoints](outside-agents/protocols.md) | The MCP endpoints of outside agents - addresses, ask the agent, act as the agent | current |
| [Outside agents: releases, clients and questions](outside-agents/releases.md) | Outside agents - what was released, the clients tried and what they do, questions and review record | current |
| [Outside agents: security issues](outside-agents/security.md) | Security issues of outside-agent access - what the plan covers, what is weak, the stronger method for each, and what must be settled before switching on | planned |
| [Fixed tokens and the lists of connections](outside-agents/tokens.md) | Fixed tokens for outside agents without a sign-in of their own, and the list of an agent's connections - life, cancel if unused, replace, who sees and cancels what | current |
| [Outside agents over MCP: waiting for the person](outside-agents/waiting.md) | How an outside agent hears over MCP that its person must act - text, form, link, task | current |

## roadmap/

| Document | Summary | Status |
| --- | --- | --- |
| [Advanced widget: acting on the host site (roadmap)](roadmap/advanced-widget.md) | Scheduled 2026-12-23. Let an embedded chat widget act on the host site through named actions (scroll, point, fill, follow a link) declared by the site; opening product pages and filling the visitor's cart follow after the first shop release, which uses links only. | planned |
| [An agent must not approve its own requests (planned)](roadmap/agent-self-approval.md) | Security work after the first merged Browser Control version, so an agent controlling a browser can never approve its own requests, in WebAgent or in a chat on a client's website | planned |
| [Android app: own the edge swipes (2026-12-03)](roadmap/android-edge-swipes.md) | Android app (scheduled 2026-12-23) - owns the left and right edge swipes, first-start server choice, installable test file | planned |
| [Auto-plus](roadmap/auto-plus.md) | Auto-plus (scheduled 2026-12-23) - an execution mode with Auto's permissions and a stronger model, moved into by the app after repeated failures, gated per owner plan | wip |
| [Boot host paused state is invisible (parked 2026-12-22)](roadmap/boot-host-paused-visibility.md) | Show the boot host's paused state (component_paused) on the Builds page's boot recovery card or health status, so a refused planner does not switch off recovery silently | planned |
| [Unused stable launcher fields (parked 2026-12-22)](roadmap/boot-launcher-stable-fields.md) | Partly shipped - the unused stable / stable_sha256 launcher.json fields go at the next launcher update; the stable file copy on the host remains | planned |
| [One Browser Control for both browsers (in progress)](roadmap/browser-control-merge.md) | One Browser Control ability for both the server browser and the person's own browser, with development tools split out, vault sign-ins, scripts and CAPTCHA hand-over; being built in small releases, the server-browser tool split, the per-browser decision and approvals, and the shared tools driving the extension are live; the browser setting offers server, own, both and page (the browser inside the app), with a Browser switch in the chat | wip |
| [Build lessons automation (planned)](roadmap/build-lessons-automation.md) | Automation of build lessons by the broker (drafting, publishing, removal, check conversion and reminders), each starting only when its stated number is reached and with the user's yes | planned |
| [Build speed: what is left](roadmap/build-speed-next.md) | Build speed work left after the 2026-12-21 broker speed project, ranked by measured effect; scheduled 2026-12-23 (lock holds first) | planned |
| [Computer access, egress proxy and allowed folders (design)](roadmap/computer-access.md) | Computer access, egress proxy and allowed-folders file - design only (scheduled 2026-12-23); the user decides on building after reading it | planned |
| [The Designer for members](roadmap/designer-for-members.md) | The Designer for agent owners who are not administrators - a free settings matcher first, then the AI designer paid by the person using it, opened only once billing charges | planned |
| [Docs enforcement and cleanup (roadmap)](roadmap/docs-enforcement.md) | Roadmap, partly shipped. Shipped - covers front matter on 61 pages, and the pre-build auditor checks the covering pages before each release. Not built - the docs decision at finish and the release-time pointer check with follow-ups. The separate docs reviewer was tried and removed. | wip |
| [Drafts instead of claim locks (roadmap)](roadmap/draft-merging-queue.md) | Roadmap, nearly all shipped. Drafts instead of claim locks, docs that never block, three-way merge on the stored base, re-merge after each release, scoped re-checks, Cargo.lock merged as text and one ordered queue are current and described in build-service/README.md. Still open - the overlap notice listing the other change's hunks. | wip |
| [The chat on a client's website: later features](roadmap/embedded-chat.md) | Ideas for the chat on a client's website - notices on the website itself when something happens in the chat, and "Hide similar" for the bubbles by the closed button | planned |
| [Engine: dedup_prepare input clone (parked 2026-12-03)](roadmap/engine-dedup-prepare-clone.md) | dedup_prepare copies the whole input once per model call (parked 2026-12-03, left as is) | planned |
| [Guest limits: scheduled follow-ups (2026-12-23)](roadmap/guest-limits-followups.md) | Guest limits follow-ups scheduled 2026-12-23 - real visitor addresses, one account per owner | planned |
| [User consent for issue reports (2026-12-19)](roadmap/issue-report-consent.md) | User consent for issue reports - Panel 1 (asking a non-administrator before their agent's issue report is filed) is built (docs/issue-reporting.md); Panel 2 (sharing the conversation data an investigation needs) is planned | planned |
| [Training Laya for incoming-message review (roadmap)](roadmap/laya-message-review-training.md) | Train the local Laya model on the sidekick computer to review incoming messages, measured first against Jev and a text model | planned |
| [Cheaper pickup of live ability file edits (2026-11-27)](roadmap/live-ability-edit-pickup.md) | Cheaper pickup of live ability file edits (2026-11-27) - about 10-13% of loop processor time; watcher-change gate or pickup at publish undecided | planned |
| [Long runs: read only the new part of a run (open, 2026-12-03)](roadmap/long-runs-incremental.md) | Long runs read and save only the new part of a run (open 2026-12-03) - stage 0 counters shipped; the 12-23 tester level built no further stage (the gate waits are burst queueing, saves are a third of the hold); next candidate fewer saves per step | planned |
| [Long runs: drop the per-save whole-run copy (option (a), parked 2026-12-03)](roadmap/long-runs-save-copy.md) | Long runs - drop the per-save whole-run copy by using the held copy as proof (option (a), parked 2026-12-03); would change the write-counter proof (N2) | planned |
| [Refuse owner-only tools before the approval, not after](roadmap/owner-only-tools-before-approval.md) | Tools that refuse a joined person of a shared chat only after the owner approved the call - decide for each whether it belongs on the list of tools that are not for joined people | planned |
| [Page previews (switched off 2026-12-25)](roadmap/page-previews.md) | Page previews (looking at an agent's trial version of the app's screens before release) are built but switched off, because no preview address is connected; what people see now and how to turn them on and off | planned |
| [Sign in with a passkey (2026-12-24)](roadmap/passkey-sign-in.md) | Signing in with a passkey instead of a password is built but not validated, so its button and Add a passkey are hidden and it is not provided to users until it is validated and ready | planned |
| [Other payment methods (roadmap)](roadmap/payment-methods.md) | Payment methods besides Stripe. Not built now; what the billing design must keep open so one can be added as a new provider. | planned |
| [Small-model support and escalation (roadmap)](roadmap/small-model-support.md) | Roadmap, partly shipped - tool and guidance fixes so small models stop failing on routine build work. Shipped - file_edit line ranges and match fallbacks, invalid tool.json or skill files named by tests and refused at preflight, assertion and panic messages in failure lines. Not built - run-all-checks; Part 2 guidance; Part 3 replaced by Auto-plus | planned |
| [Notices for requests that wait for staff](roadmap/staff-request-notices.md) | Notices to an agent's owner and operators when a customer's request waits for staff, for example a refund - in the app, on their devices and later by email; opens push notifications beyond administrators | planned |
| [Tool reach and file access (scheduled 2026-12-23)](roadmap/tool-reach-file-access.md) | Tool reach, scheduled 2026-12-23 - drop the old /live-checkout seed prefix; measure the sandbox connect-rule cost and build only at about 15 ms or more | planned |

## roadmap-deferred/

| Document | Summary | Status |
| --- | --- | --- |
| [Access-check switch B5: counter comparison instead of full validation (parked 2026-12-02)](roadmap-deferred/access-check-b5.md) | Access-check switch B5 (deferred 2026-12-23) - counter comparison instead of full validation; how the shadow works | deferred |
| [Remove renewal records of finished sessions](roadmap-deferred/administrator-renewal-records-cleanup.md) | Renewal records (administrator_host:<sid>) of open sessions; measured 0 records 2026-12-22; not pursued 2026-12-23 | not pursued |
| [Agents' own skills: open questions](roadmap-deferred/agent-own-skills.md) | Open questions on agents' own skills (who may read them, other modes, sharing, the stored placeholder); the feature itself is described in docs/agent-own-skills.md | deferred |
| [API memory: allocator (2026-12-03)](roadmap-deferred/api-memory-allocator.md) | API memory allocator (measured 2026-12-03) - allocator limits not pursued; dictionary bound postponed | not pursued |
| [Two broker sidekicks (parked 2026-12-20)](roadmap-deferred/broker-dual-sidekicks.md) | Broker with two sidekick machines (deferred 2026-12-23) - one runs a release's tests while the other compiles the next release ahead | deferred |
| [Build speed: items not pursued](roadmap-deferred/build-speed-not-pursued.md) | Build speed items 0 (compile ahead during a release-when-passed check) and 5 (top-level package shape), not pursued 2026-12-23 | not pursued |
| [Capacity work not started (listed 2026-12-03)](roadmap-deferred/capacity-work.md) | Capacity work (deferred 2026-12-23) - more loops, a higher run ceiling, maximum users, per-role images, sidekick as a peak worker; with the 12-23 design conclusions | deferred |
| [Chat page: a very long saved chat is read whole (deferred 2026-12-23)](roadmap-deferred/chat-long-saved-copy-memory.md) | A very long saved chat is read and rewritten whole on open; measured 2026-12-23, not slow enough to build | deferred |
| [Chat page: real-phone check (postponed)](roadmap-deferred/chat-page-leftovers.md) | Chat page check on a real phone after the live-rows release, postponed 2026-12-23 | deferred |
| [Database statements per model call: reductions not pursued (2026-11-28)](roadmap-deferred/db-statements-per-call.md) | Database statements per model call (2026-11-28) - reductions measured and not pursued | not pursued |
| [Guest limits: postponed follow-ups](roadmap-deferred/guest-limits-followups.md) | Guest limits follow-ups postponed 2026-12-23 - owner-only guest counts and an explicit new-guest default for administrators' agents | deferred |
| [Kept-copy cache size (measured 12-03, no change)](roadmap-deferred/kept-copy-cache-size.md) | Kept-copy cache size (measured 2026-12-03, no change) | not pursued |
| [Loop processor: small gains not pursued (2026-11-28)](roadmap-deferred/loop-processor-gains.md) | Loop processor small gains (2026-11-28) - measured and not pursued; includes what was released 12-02 from the run-save work | not pursued |
| [Refunds approved and made in WebAgent](roadmap-deferred/owner-approved-refunds.md) | Refunds the app makes itself after an owner or operator approves, with a limit per order and a daily total; deferred 2026-12-26, refunds are made in the shop instead | deferred |
| [Installed plugin packages (2026-11-11)](roadmap-deferred/plugin-packages-location.md) | Installed plugin packages (deferred 2026-12-23) - move them out of the checkout before production | deferred |
| [Scheduler: visit the just-accepted account first (P2, parked 2026-12-03)](roadmap-deferred/scheduler-hinted-account-first.md) | Scheduler P2 (deferred 2026-12-23, replaced by run queue levels) - visit the just-accepted account first | deferred |
| [Schema-aware normalization of repeat-guard identity](roadmap-deferred/schema-aware-repeat-normalization.md) | Repeat guard: step 1 (schema-free canonicalization) built; step 2 (schema-aware) not pursued 2026-12-23 | not pursued |
| [Scout: postponed items](roadmap-deferred/scout-after-mvp.md) | Scout items postponed 2026-12-23 - automatic Scout above a size limit, whole build logs; background calls stay refused | deferred |
| [Small-model support: postponed ideas](roadmap-deferred/small-model-support.md) | Small-model support ideas postponed 2026-12-23 - find-callers helper, self-enforcing verdict tools, handing a step to a stronger sub-agent | deferred |
| [Fold by completed tasks (maybe, removed 2026-12-21)](roadmap-deferred/task-folds.md) | Fold by completed tasks - removed 2026-12-21, deferred 2026-12-23; bring back only after testing | deferred |
| [Tool reach: `/proc` visibility (not pursued)](roadmap-deferred/tool-reach-file-access.md) | Hiding /proc with a hidepid mount, not pursued 2026-12-23 | not pursued |
| [Tool retry-risk framework: postponed ideas (2026-11-03)](roadmap-deferred/tool-retry-risk.md) | Tool retry-risk ideas postponed 2026-12-23 - per-task repeat boundary, agent-written approval wording, policy change requests, intent check, Abilities page retry rows | deferred |
