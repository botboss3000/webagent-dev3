---
status: contract
summary: Page/descriptor authoring contract, incl. pages moved to web/
---

# Main-panel pages — authoring conventions

A main-panel page is a folder `ui/main-panel/<id>/` containing a `page.json`. Nothing else registers it: the catalog is derived from these folders by `crates/modules/webapp/src/pages.rs` (route in `crates/modules/webapp/host/ui_pages.rs`) and served at `GET /api/v3/pages/catalog`; `ui/shell/app.js` builds the tab, loads the page CSS, and mounts the page from the catalog. Read this file before authoring a page — exemplar pages do not need to be read to learn these conventions.

## Administrator pages

A page only administrators may use goes in `ui/main-panel/Administrator/<id>/` instead (today: App, Builds, Host Admin). Everything under `ui/main-panel/Administrator/` is served only to a signed-in administrator's own browser sign-in; anyone else, including a chat widget and the diagnostics (agent) browser, gets the same 404 as a missing file, and the catalog lists these pages (with `"admin": true`) only to that administrator. Builds without the `administrator` feature never serve the folder. A public page's administrator-only section goes in its own file there and is loaded with a dynamic `import()` only for administrators (example: `web/pages/notifications/` imports `web/admin/notifications/alerts.js`). Page ids stay unique across both folders. The administrator APIs keep their own role checks.

## Pages moved to web/

Pages are moving one at a time into the new UI in `web/` (rules: `web/README.md`). A moved page's
files live in `web/pages/<id>/` (or `web/admin/pages/<id>/` for an administrator page, served
only to administrators like `ui/main-panel/Administrator/`). Its `page.js` exports `start(mount)`,
which loads the page's own HTML and CSS through `web/shell/page-assets.js` and then runs it. The
old folder keeps only `page.json` (with `entry` and no `html`/`css`) and a one-line stub entry,
`export { start } from '../../../web/pages/<id>/page.js';` (a relative path, so Node unit tests
resolve it as well as browsers), so the old shell and the new shell mount the
same single copy until `/app` switches to `web/`. Edit a moved page in `web/`, never the stub.

The App page's sub-pages moved to `web/admin/pages/<id>/` as `<id>-page.js` (the old App page in
`ui/main-panel/Administrator/app/` imports them from there); each also has a `page.js` for the new
shell's `#/admin/<id>` route. Shared modules they use now live in `web/components/<name>/` (for example
`ui/shared/models/` is now `web/components/models/`);
the old paths hold stubs (`export * from …` or a CSS `@import`), so other `ui/` code keeps working.
A browser test fixture that serves files must therefore serve `web/` as well as `ui/`.

Manage account (`web/pages/account/`) holds all of its own logic and tells whichever shell hosts
it what to do through window events: `v3-account-signed-out` (`{message}`), `v3-account-profile`
(`{profile}`) and `v3-csrf-changed` (`{token}`). The agent pages (`web/pages/agent/<page>/`), All
sessions (`web/pages/sessions/`) and New agent (`web/pages/new-agent/`) keep their render
functions, which the old shell imports from there; in the new shell `#/agents/<id>/<page>`
shows the agent's pages as tabs, and `web/shell/api.js` is the request helper they receive.

## page.json (required)

- `id`: must equal the folder name; ASCII letters, digits, `_`, `-` only. Folders whose name starts with `_` are skipped, and symlinks are rejected.
- `label`: non-empty string; shown as the tab name.
- `order`: integer, default 0. Pages sort by `order`, then `label`.
- `html`: optional filename of an HTML fragment in the folder.
- `entry`: optional filename of a JS module in the folder.
- `css`: optional array of CSS filenames in the folder.

Asset filenames may contain only ASCII letters, digits, `.`, `_`, `-`, and each must be a real file inside the folder, or the catalog request fails.

## HTML-entry page

page.json: `{"id":"my-page","label":"My Page","order":4,"html":"my-page.html","css":["my-page.css"]}`

The HTML file is a fragment, not a document (no `<html>` or `<head>`): the shell fetches it and sets it as the mount element's innerHTML. Start from a page-scoped root element, e.g. `<section class="my-page-page">...</section>`.

## JS-entry page

page.json: `{"id":"my-page","label":"My Page","order":4,"entry":"my-page.js","css":["my-page.css"]}`

The shell dynamic-imports the module and calls its exported `start(mount)` function; render into the given mount element. `html` and `entry` may be combined: the fragment is mounted first, then `start(mount)` runs.

## CSS

List each stylesheet in `css`. Scope selectors under a page-specific prefix (for example `.my-page-...`) and use the shared design-system variables (for example `var(--bg-1)`, `var(--fg-3)`, `var(--accent)`, `var(--border)`) instead of defining a private palette.

## Releasing

Add or edit the page folder inside an isolated v3_build task; changes under `ui/` release as a UI release. Afterwards verify the page appears in `GET /api/v3/pages/catalog`.

Index: docs/index.md — generated at release from this file's front matter; set status or summary at the top instead.
