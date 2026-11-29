# web/: the new WebAgent UI

The WebAgent UI. It stands alone: nothing in `web/` loads files from the retired legacy tree.

- Served at `/web/...`: a change to `web/` alone publishes without a compile, and its
  `*.test.mjs`/`*.test.cjs` fixtures run in the UI test container.
- `web/admin/` is served only to a signed-in administrator.
- Third-party libraries (Markdown, sanitizer, Lucide, fonts, Highlight, KaTeX) live in
  `web/vendor/`; `web/vendor/package-lock.json` pins them. The shared stylesheets the pages
  still link are in `web/shared-assets/`.
- A page's files live in `web/pages/<id>/` (administrator pages in `web/admin/pages/<id>/`);
  its `page.js` exports `start(mount)` and loads its own HTML and CSS with
  `shell/page-assets.js`. The shell starts a page once and keeps its mount.
- Shared modules the pages use are in `ui-components/` (a holding area: each is kept and
  promoted to `components/`, rewritten or dropped) and `components/`.
- The chat panel (`chat/`) shows the default agent's Main Chat: `chat/session/session.js`
  finds it, fills the transcript from the session and its live stream, and wires the
  composer's send, Enter and Stop to it.
- Colours come from `shell/tokens.css`. Each theme sets three base colours (`--bg-0`,
  `--fg-1`, `--brand`) and mix strengths; every other surface, border, text and accent
  colour is computed from them. Only the status hues and shadow ink are fixed. Use the
  tokens, never a hex value. An element with `data-palette` that sets its own base
  colours recomputes the whole palette inside it.
