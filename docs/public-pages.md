---
status: living
summary: Landing page files and fonts, search and link-preview tags, the `search` descriptions in the app settings
covers: crates/modules/webapp/src/pages.rs, crates/modules/webapp/src/configuration.rs, config/webapp/app-settings.json
---

# Public pages: landing page and search tags

The app serves two public HTML pages without sign-in: the landing page at `/` and the app
shell at `/app`. Both are plain files in `web/`; the server adds search and link-preview
tags to each as it sends it. Code: `crates/modules/webapp/src/pages.rs` (`routes`,
`app_shell`, `seo_head`), settings validation in
`crates/modules/webapp/src/configuration.rs` (`search_description`).

## Landing page

`web/landing/` holds the page as three files: `landing.html` (markup), `landing.css`
(styles) and `landing.js` (behaviour). The script is a file of its own because the app's
Content Security Policy (`script-src 'self'`, set in `src/api/mod.rs`) blocks inline
scripts; for the same reason the page loads no fonts from other sites. Inter and
JetBrains Mono come from `web/vendor/fonts/fonts.css`; the display fonts the demos use
(Instrument Serif, Fraunces, DM Serif Display, DM Sans, Nunito, Space Grotesk, Lexend,
Archivo, Bricolage Grotesque, IBM Plex Sans, IBM Plex Mono, Libre Baskerville, Courier
Prime) come from `web/vendor/fonts/display.css`, which only the landing page loads. They
are latin subsets vendored from `@fontsource` 5.3.x under the SIL Open Font License 1.1.

The demo chats, the role switches and each demo's minimize button and launcher are
scripted previews: nothing on the page calls the app API or sends data. The page follows
the "WebAgent landing page" design artifact. The header's Proceed to app button (and the
hero and pricing buttons) point to `/app`; the page has no footer and no early-access form.
The wheel shows six demos and Admin first; a "More demos" slide after Admin opens the other
six one at a time or all at once, below Admin. A UI-only change to these files releases
through the broker's `ui_deploy` lane with no Rust build.

## Search and link-preview tags

`app_shell` reads the page file and inserts, right after `</title>`:

- the canonical link, `og:url` and `og:image`, built from the server's public address
  (`V3_PUBLIC_ORIGIN`, default `https://dev.webagent.live`), never from the request's Host
  header; both pages canonicalize to `/` so search engines index the landing page;
- the fixed `og:`/`twitter:` site name, title and image size tags;
- the page's description as `<meta name="description">`, `og:description` and
  `twitter:description`;
- structured data (`application/ld+json`) for the organization and web site, whose
  organization description is the landing page's sentence.

The descriptions live in the live settings file `config/webapp/app-settings.json`, section
`search`: `search.landing.description` for `/` and `search.app.description` for `/app`.
The server rereads the file on every page load, so an edit applies at the next load with
no release. A description must be text of 1 to 300 characters (trimmed); a missing one
leaves that page's description tags out, and an unreadable or invalid file leaves them all
out rather than failing the page (the file's validator also refuses invalid values on
save). Both settings have descriptors in `config/webapp/app-settings.settings.json`
(`app_ui.search.landing.description`, `app_ui.search.app.description`), so the settings
composer can change them.

`/robots.txt` and `/sitemap.xml` are generated from the same public address.
