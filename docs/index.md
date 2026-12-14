# WebAgent v3 documentation index

Authoritative map of this checkout's documents. **Edit a doc, update its row
here (status and last-updated) in the same patch.** Git history remains the
detail log; this index is the table of contents and staleness surface.

Deleted 2026-11-24 (v2-era or superseded): `ui-theming-design-history.md`,
`ui-toggle-list-design-history.md`, `app-guidance.md`,
`tenant-models-acceptance-2026-10-02.md`, `ability-port-ledger.md`
(replaced by `ability-migration.md`).

| Document | What it covers | Status | Last updated |
| --- | --- | --- | --- |
| [README.md](README.md) | Entry, run/deploy, API orientation | living | 2026-11-24 |
| [AGENTS.md](AGENTS.md) | Checkout workflow rules | living | 2026-11-24 |
| [docs/workflow-foundation.md](workflow-foundation.md) | Record ownership, workflow checks, storage | living | 2026-11-24 |
| [docs/context-assembly.md](context-assembly.md) | What goes into each model call: placement, per-step guidance, task list in context, provider projection, dedup | living | 2026-12-12 |
| [docs/compaction.md](compaction.md) | Model limits (ceiling), folds, merges, block compaction, major reorders, summarizer, task folds, keep-alive | living | 2026-12-10 |
| [docs/model-assignment.md](model-assignment.md) | Which model serves each kind of call, backups, pinning, Claude API wire format | living | 2026-12-13 |
| [docs/capacity.md](capacity.md) | Server capacity limits and how to choose values | living (maintained by codebase_admin skill) | 2026-11-27 |
| [docs/security-spec.md](security-spec.md) | Security requirements with IDs, threat model, accepted risks | living (cite requirement IDs) | 2026-12-11 |
| [docs/host-administrator.md](host-administrator.md) | Administrator services and their separation from the app; host and broker control for agents and operators, approvals, undo by layer | living (cite security-spec IDs) | 2026-12-07 |
| [docs/tool-policy.md](tool-policy.md) | Tool decisions, saved approvals, gates, history retention, tool guidance layers (intended design) | living | 2026-12-11 |
| [docs/task-progress.md](task-progress.md) | Session task list: filing, steps, the closeout step (docs), turn-end nudges (including unreleased broker work the run edited), on and off (the Abilities page toggle), settings | living | 2026-12-11 |
| [docs/issue-reporting.md](issue-reporting.md) | Issue Reporting ability: the shared tracker at `db/issues.db` with its rolling hourly backup, its features/entries/occurrences/comments/links tables, verify stamps, the write/read/manage tools (signature-exact intake appends an occurrence while fuzzy matches become suggested/regards links, relate/unlink verdicts, deferred parking, revise keeps replaced text as a comment, threshold calibration), administrator-only read and manage, the operator write route, resolve-many and merge; friction the app detects and files (replacing Improvement Reports); the chat Issues tracker panel; the Issues admin page and its routes | living | 2026-12-14 |
| [docs/tool-guidance-roadmap.md](tool-guidance-roadmap.md) | Tool guidance conversion roadmap: four-layer split progress, per-tool index, tally | roadmap | 2026-12-02 |
| [docs/recovery-policy.md](recovery-policy.md) | Failure classes, retries, bridge/approval timers | living | 2026-12-14 |
| [docs/logging.md](logging.md) | Log levels per target (`config/system/logging.json`), development-only lines, loop dispatch diagnostics, standard-error output | living | 2026-12-11 |
| [docs/build-protocol.md](build-protocol.md) | Unified plan gates every new build is checked against | living gate | 2026-12-01 |
| [docs/session-messaging.md](session-messaging.md) | Native cross-session messaging (steer/now) | living | 2026-12-11 |
| [docs/session-creation.md](session-creation.md) | Session-creation contract and status codes, including the optional callback | contract | 2026-12-05 |
| [docs/direct-messages.md](direct-messages.md) | Direct-message contract (limits, 409 reuse) | contract | 2026-10-18 |
| [docs/manager.md](manager.md) | Manager review states, claims, scheduler | product | 2026-12-10 |
| [docs/orchestration-api.md](orchestration-api.md) | Admin/orchestration API routes and auth | API reference | 2026-12-03 |
| [docs/ui-journeys.md](ui-journeys.md) | UI routes and acceptance journeys | living (route registry) | 2026-12-13 |
| [docs/web-chat-config.md](web-chat-config.md) | Web chat appearance and configuration: surface schema, styles, per-agent overrides, the shared control registry, line-based composer sizing (`min_lines`/`max_lines`, font/line height, padding on top), top-bottom fades, the control popover panel, and the Chat configurator page (look and behaviour rows in one draft, the mock chat and widget preview with every element and panel, Save to JSON), and the composer's notices strip and staged files, and the phone card's clipped corners following the composer pill | living (surface layer released) | 2026-12-13 |
| [docs/web-chat-config.json](web-chat-config.json) | Machine-readable schema of the web chat configuration design | living (surface layer released) | 2026-11-26 |
| [docs/chat-scrolling.md](chat-scrolling.md) | Chat transcript scrolling: where a sent message lands, the send animation, following and snapping, the drawn window, the saved place per session, the scroll debug trace | living | 2026-12-13 |
| [docs/live-activity.md](live-activity.md) | Live session signal (`isLive`, `.session-live`), shared status words and every chat indicator that shows activity, including the composer's progress control | living | 2026-12-13 |
| [docs/ui-pages.md](ui-pages.md) | Page/descriptor authoring contract, incl. pages moved to web/ | contract | 2026-11-27 |
| [docs/widget-triggers.md](widget-triggers.md) | Widget page triggers: events, rules, suggestions, the app's corner chat | spec | 2026-12-11 |
| [docs/chat-widget.md](chat-widget.md) | Website chat widget config, loader, returning visitors (resume tokens follow guest retention; one guest per website across its agents) and guest caps (shared with app guests) | spec | 2026-12-14 |
| [docs/guest-accounts.md](guest-accounts.md) | Guest accounts: the anonymous-tier marker, open-mode guests, the in-place sign-up upgrade (quota skip, session rotation, kept chats), one guest per website (app cookie, widget site token), the sign-in warning, guest admission (per-agent caps, app protection, busy message), retention (the minute retention pass, rolling sign-in, dry run, audit, ended sign-in sweep) and the creation log (persistent daily caps, refusals, pruning to daily counts, Users page view) | spec | 2026-12-14 |
| [docs/desktop-app.md](desktop-app.md) | Desktop app packaging and bridges | spec | 2026-11-20 |
| [docs/feedback.md](feedback.md) | In-app feedback relay | spec | 2026-11-23 |
| [docs/public-pages.md](public-pages.md) | Landing page files and fonts, search and link-preview tags, the `search` descriptions in the app settings | living | 2026-12-12 |
| [docs/drop-in-abilities.md](drop-in-abilities.md) | Plugin/ability package contract, publication lane | contract | 2026-11-23 |
| [docs/ability-migration.md](ability-migration.md) | v2→v3 ability migration inventory | inventory | 2026-11-29 |
| [docs/engine-modularization.md](engine-modularization.md) | Engine interfaces, boot/background-service extraction ledger | ledger | 2026-11-20 |
| [docs/boot-supervisor.md](boot-supervisor.md) | Boot supervisor contract and sandbox | design | 2026-10-18 |
| [docs/controlled-build-scheduler.md](controlled-build-scheduler.md) | Build scheduler actions and policy | runbook | 2026-11-01 |
| [docs/parallel-release.md](parallel-release.md) | Parallel release/task isolation rules | runbook | 2026-11-11 |
| [docs/v3-build-runbook.md](v3-build-runbook.md) | Host-side build/prune/opt-in procedures | runbook | 2026-11-11 |
| [docs/restore-development.md](restore-development.md) | Recreate the dev installation from Git | runbook | 2026-11-24 |
| [docs/ssd-restore.md](ssd-restore.md) | SSD restoration snapshot guide | historical runbook | 2026-11-20 |
| [docs/root-migration.md](root-migration.md) | v3/ + ui/ virtual archive-prefix rule | historical rule | 2026-11-06 |
| [docs/diagnostics-package.md](diagnostics-package.md) | Diagnostics native package model | product | 2026-11-08 |
| [docs/diagnostics-background-issues.md](diagnostics-background-issues.md) | Background-issue capture design (plus function inventory) | design | 2026-11-24 |
| [docs/diagnostics-parity.md](diagnostics-parity.md) | Diagnostics parity roadmap | roadmap | 2026-10-18 |
| [docs/outbound-notifications.md](outbound-notifications.md) | Outbound notifications contract, including per-session callbacks | contract | 2026-12-02 |
| [docs/person-limits.md](person-limits.md) | Per-person message limits: operator levels, owner plan ceilings, the people-at-once queue, who pays for guests, guest limits and retention (enforced) and the creation log settings | spec | 2026-12-14 |
| [docs/main-chat-main-notes.md](main-chat-main-notes.md) | Main chat / main notes settings, one per user per agent | spec | 2026-12-13 |
| [docs/removable-modules.md](removable-modules.md) | Removable module lifecycle | product | 2026-10-18 |
| [docs/code-tour.md](code-tour.md) | Plain-language architecture tour | living | 2026-12-10 |
| [docs/improvements/README.md](improvements/README.md) | How to write, pick up and close improvement specs, and a short table of open topics (done topics move to `improvements/archive/`) | working specs | 2026-12-12 |
| [build-service/README.md](../build-service/README.md) | Broker operator guide (begin…close, lanes, exits, closeout retry and administrator waiver) | living (release authority) | 2026-12-12 |
