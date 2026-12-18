---
status: done
summary: Archived, done. Stale task base and the closed Components page.
---

# Stale task base and the closed Components page

Found 2026-12-06 in session "First User Bubble Positioning" while building the Allow site
panel and the Components page panel specimens.

## 1. A broker task built on source older than a release gives no warning

- **Status:** done (2026-12-08)
- **Category:** workflow friction (cost: one ui_test cycle, one abandoned task)
- **Symptom:** task `gallery-chat-action-panels` was begun while `chat-allow-site-panel`
  (which added `showSite` to `web/chat/core/chat-action-panel.js`) was still releasing. After
  that release (job `feb14cf3`) completed, the gallery task's draft still lacked `showSite`,
  so `ui_test` job `c75c4616` failed with `AssertionError: site draws` in
  `web/admin/gallery/gallery.browser.test.mjs`.
- **Evidence:** `file_search` with the task's `broker_id` found no `showSite`, while the live
  checkout had it at line 500. `build_work preflight` on the stale task reported
  `synchronization.status: "synchronized"` and "Checkout source matches the deployed
  release", which reads as "up to date" but describes the checkout, not the task's base.
- **Unknowns:** whether `finish` would have synchronised the base before building; not tried.
- **Proposed fix:** when a release promotes paths that a still-open task reads (imports or
  same folder) but did not edit, post a board note or include in `preflight` a
  `base_behind` entry naming the release and paths, with the next step. Alternative: an
  action to re-base an open task on the current release, keeping its edits.
- **Acceptance:** begin task B, release task A changing a file B imports, then `preflight`
  on B names A's release and the path, and the documented next step makes B's `ui_test`
  see the new source.
- **Release lane:** broker (`build-service/`, needs `broker_install`).
- **Shipped:** 2026-12-08 in release job `110c04f6` (commit `b99afade`): `build-service/host.py` gains `_base_behind_report()`, and the preflight reply carries `base_behind` (`status: "base_behind_release"`, the changed files with `same_folder`/`referenced_by_task_edit` reasons, the promoting releases and the next step). Acceptance test: `test_preflight_names_a_promoted_release_that_changes_a_file_the_task_reads` in `tests/test_admin_build.py`. The same release carries the admin-finish attestation fix that publishing it exposed (see [install-and-refusal-hints](install-and-refusal-hints.md)).
- **Pitfalls:** do not silently rewrite a task's draft; the agent must see and accept it.

## 2. The agent browser cannot open the Components page to verify UI work

- **Status:** done (task `agent-tools-batch-a`, user decision 2026-12-11): `{"tab":"components"}`
  is in `browser-pages.json`, `/app?tab=components` opens the gallery (`#/admin/components`,
  `web/shell/legacy-url.js`), and the worker's `#` route check accepts that page only.
- **Category:** guidance gap / verification gap
- **Symptom:** to check the gallery at phone and desktop widths, `browser_read navigate`
  to `/web/admin/gallery/index.html` is refused ("The browser opens app pages (/app?...)
  only") and `/app?tab=components` is refused ("This app page is closed to agent browsers
  (tab=components)").
- **Evidence:** both refusals in this session; `config/browser/browser-pages.json` keeps
  Administrator pages closed.
- **Proposed fix:** decide whether the read-only gallery (no data, no actions) may be opened
  by the agent browser; if yes, allow it in `browser-pages.json`. If no, state in the
  `ui_design` skill that the gallery fixture is the only check and stop the agent trying.
- **Acceptance:** either navigation succeeds signed in as an administrator, or the
  `ui_design` skill names the fixture as the verification for gallery changes.
- **Release lane:** live file (`config/browser/browser-pages.json` or the skill).
- **Pitfalls:** opening any other Administrator page would weaken the agent browser's
  isolation; scope it to the gallery only.

Back to the [improvements list](../README.md).

## Completion

Completed 2026-12-11. Item 1 (base_behind in preflight) 2026-12-08; item 2 (Components page for agent browsers) in a7dec94, verified live in test chat 7e17d44f.
