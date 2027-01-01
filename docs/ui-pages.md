---
status: contract
summary: How a main-panel page is added in web/ — files, the shell route, the page catalog, administrator pages and module pages.
covers: web/page-catalog.json, crates/modules/webapp/host/ui_pages.rs, web/shell/page-assets.js, web/shell/agent-nav.js, web/shell/nav-pages.js
---

# Main-panel pages — authoring conventions

A page's files live in `web/pages/<id>/`, an administrator page's in `web/admin/pages/<id>/`
(general rules: `web/README.md`). Its `page.js` exports `start(mount)` and loads the page's own
HTML and CSS with `mountPageAssets` from `web/shell/page-assets.js`. The shell starts a page once
and shows the same mount again on later visits. Read this file before authoring a page; exemplar
pages do not need to be read to learn these conventions.

## Routes

The shell's hash router (`resolvePage` in `web/shell/shell.js`) names each page's module:
`#/agents/new`, `#/agents/<id>/<page>` (shown as `/agent/<name>/<page>`), `#/sessions`, `#/chat`, `#/wiki`, `#/account`,
`#/notifications`, `#/plans` and `#/session-metrics` load the matching `web/pages/<id>/page.js`;
`#/automations` loads the automation module's `page.js` from its asset route
`/api/v3/modules/automation/assets/`; `#/admin/<id>` loads `web/admin/pages/<id>/page.js` for administrators and a "missing page" view
for anyone else; any other route opens All sessions. `#/join/<token>`, a link to a shared chat, is not one of
these: the shell shows `web/pages/join/join.js` before it starts
([shared-conversations.md](shared-conversations.md)). A new page needs its route there and its
link in the sidebar: `drawApp` in `web/shell/shell.js`, or `web/shell/nav-pages.js` for an administrator page
and the pages pinned above the account row. An agent's pages are listed in the sidebar from `web/pages/agent/catalog.json` by
`web/shell/agent-nav.js` (picking an agent swaps the sidebar to a back row over its pages, and Administrator does the same with the administrator pages); a new agent
page needs only its catalog entry.

## Layout

The shell lays every page out as one centred column: at most `--page-max` wide (`web/shell/tokens.css`),
with the same space on both sides, the scrollbar's room included (`web/shell/shell.css`, Page
spacing). A page writes no width, side padding or centring of its own. It opts out in its `meta`:
`wide: true` lifts the width and keeps the space, `fullBleed: true` runs edge to edge. Use them only
for a page that needs the room, such as a wide table or a board.

A hover text is a plain `title`; the shell shows every one in the shared tooltip.

## Administrator pages

Everything under `web/admin/` is served only to a signed-in administrator's own browser sign-in;
anyone else, including a chat widget and the diagnostics (agent) browser, gets the same 404 as a
missing file (`administrator_file` in `crates/modules/webapp/src/pages.rs`, checked first in
`live_preview_layer` in `crates/modules/webapp/host/ui_pages.rs`, so a live preview's files are gated too). A public
page's administrator-only section goes in its own file there and is loaded with a dynamic
`import()` only for administrators (example: `web/pages/notifications/notifications-page.js`
imports `web/admin/notifications/alerts.js`). The administrator APIs keep their own role checks.

## Page catalog

`web/page-catalog.json` lists the main pages: `id` (ASCII letters, digits, `_`, `-`; unique),
non-empty `label`, `order` (default 0) and `admin` (default false). `discover` in
`crates/modules/webapp/src/pages.rs` validates it and `GET /api/v3/pages/catalog` serves it sorted
by `order`, then `label`, leaving out `admin` pages for everyone but administrators.

A module package adds a page with a `page.json` in its folder: `id` equal to the package id,
`label`, and optional `html`, `entry` and `css` (a list) naming files in that folder. Asset names
may contain only ASCII letters, digits, `.`, `_`, `-`, and each must be a real file, not a link;
the catalog serves them from `/api/v3/modules/<id>/assets/` and lists the page only while its
module is installed. A module page also needs its route in `resolvePage`. The shell reads the
catalog only for this: the Automations link shows while the automation module's page is listed.

## CSS

Scope selectors under a page-specific prefix (for example `.my-page-...`) and use the shared
design-system variables (for example `var(--bg-1)`, `var(--fg-3)`, `var(--accent)`,
`var(--border)`) instead of defining a private palette.

## Releasing

Add or edit the page inside an isolated broker task. An all-`web/` change releases without a
compile; confirm the lane at preflight (`live_plugin_publication` skill). Afterwards open the
page's route as a signed-in user and, for a catalog change, check `GET /api/v3/pages/catalog`.
