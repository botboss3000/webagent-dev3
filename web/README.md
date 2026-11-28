# web/: the new WebAgent UI

The replacement for `ui/`, built beside it and switched over page by page. Once every
page the app keeps has moved here, `ui/` is deleted.

- Served at `/web/...`, released like `ui/`: a change to `web/` alone publishes without
  a compile, and its `*.test.mjs`/`*.test.cjs` fixtures run in the UI test container.
- `web/admin/` is served only to a signed-in administrator, like
  `ui/main-panel/Administrator/`.
- Old code may import new code, never the other way: `web/` never imports from `/ui/`.
  Copy what a new page needs from `ui/shared/` into `web/` instead, so deleting `ui/`
  breaks nothing.
- Each new page carries its own styles and does not rely on `ui/shell/app.css`.
- Pages move, they are not copied: a page's files go to `web/pages/<id>/` (administrator
  pages to `web/admin/pages/<id>/`), its `page.js` exports `start(mount)` and loads its own
  HTML and CSS with `shell/page-assets.js`, and `ui/main-panel/<page>/` keeps only `page.json`
  and a one-line stub entry: `export { start } from '../../../web/pages/<id>/page.js';` (relative, so Node tests resolve it too). The new shell
  starts a moved page once and keeps its mount, as the old shell did.
- Colours come from `shell/tokens.css`. Each theme sets three base colours (`--bg-0`,
  `--fg-1`, `--brand`) and mix strengths; every other surface, border, text and accent
  colour is computed from them. Only the status hues and shadow ink are fixed. Use the
  tokens, never a hex value. An element with `data-palette` that sets its own base
  colours recomputes the whole palette inside it.
