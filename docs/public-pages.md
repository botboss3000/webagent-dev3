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

`web/landing/` holds the page as nine files. The scripts are files of their own because
the app's Content Security Policy (`script-src 'self'`, set in `src/api/mod.rs`) blocks
inline scripts, and they load in this order:

| File | Holds |
| --- | --- |
| `landing.html`, `landing.css` | Markup and styles, light and dark |
| `lighter.js` | Times the page's frames and takes the drawings down a level on a device that cannot keep up; the drawing scripts read it through `window.WebAgentMotion` |
| `landing.js` | The demos and their wheel, sample dates, header links, jumps between sections, the scroll rail, the Down and Up keys |
| `hero.js` | The street at the top of the page, its drawing tools and the first three businesses |
| `thread.js` | The silk strips under the headings of the lower sections |
| `motion.js` | The interactive pieces in Safety, How it works, FAQ and Pricing |
| `streets.js` | The other nine businesses of the street; loads with `defer` and uses the tools `hero.js` shares in `window.WebAgentStreet`, so the first view never waits for it |
| `app-ahead.js` | Fetches the app's files in the background, so Proceed to app opens from the browser's cache |

If `streets.js` fails to load, the street has the first three businesses. The Content
Security Policy is also why the page loads no fonts from other sites. Inter and
JetBrains Mono come from `web/vendor/fonts/fonts.css`; the display fonts the demos use
(Instrument Serif, Fraunces, DM Serif Display, DM Sans, Nunito, Space Grotesk, Lexend,
Archivo, Bricolage Grotesque, IBM Plex Sans, IBM Plex Mono, Libre Baskerville, Courier
Prime) come from `web/vendor/fonts/display.css`, which only the landing page loads. They
are latin subsets vendored from `@fontsource` 5.3.x under the SIL Open Font License 1.1.

The page runs in this order: the street, the demos, Safety, How it works, FAQ, Pricing. The
header links Demos, Safety, FAQ and Pricing.

- **Street:** twelve sample businesses, each with its own heading, a question that types
  itself, an answer and one staff message. Visitors can swipe, drag, use the dots or the
  left and right keys, touch the scenery, or type a line of their own, which is matched to a
  scripted answer in the browser. Only the scene on show and its neighbours keep painted
  backdrops.
- **Demos:** the first one is already in place under the street. Skip the demos goes to
  Safety. Sample dates count from today (`DT` in `landing.js`).
- **Lower sections:** Safety, How it works and FAQ each rest in place for about a third of a
  screen before the next one (`.keep`, `rests()`). From 1000 px wide, each of them and Pricing
  is one screen high with its content in the middle, so no other section shows beside it and
  nothing is left to scroll after Pricing. A window too short for a section scrolls through it.
- **Down and Up keys:** one press (or Page Down, Page Up) moves one whole view (`views()`,
  `step()`): the street, each demo with its chat open and then minimized, More demos, then each
  lower section. A section taller than the window gets a stop for each screenful. The keys keep
  their usual job in a text box with text in it, on a slider and in a list of choices.
- **Jumps:** a header link, Skip the demos or a tap on the rail scrolls one screen straight to
  the section, up or down, without showing what lies between (`leap()`).
- **App fetched ahead:** about two seconds after the page has loaded, or as soon as someone points at or
  touches Proceed to app, `app-ahead.js` reads `/app`, follows the module imports and downloads those files
  (about 220, 0.8 MB) at low priority. It runs none of the app and calls no API. It works because stamped files
  are kept by the browser ("Web cache stamps" in `build-service/README.md`). With the browser's data saver on, or
  on a 2G connection, it waits until the button is pointed at or touched.
- **Slow devices:** while the page moves, `lighter.js` times the gaps between frames, in the visitor's browser only.
  Two slow spells of 1.5 seconds in a row (under 40 frames a second) take the drawings down one level, or two when
  it is under 17. Level 1 draws with fewer pixels and no blur, level 2 with fewer still, every other frame and
  without the endless small movements, level 3 holds the drawings still, as reduced motion does. The demos, their
  wheel and every control work the same at each level. It never goes back up during a visit, and the browser keeps
  the level for a week (`webagent-landing-motion`). A device with at most 2 GB of memory or 2 processor cores
  starts at level 1. An even 30 frames a second is a limit set by the device, not a struggle, and changes nothing.
- **Reduced motion:** still drawings, and jumps with no animation. Drawings off screen pause, and so does the street
  once only the strip behind the menu bar is left of it.

The demo chats, the role switches and each demo's minimize button and launcher are
scripted previews: nothing on the page calls the app API or sends data, including what a
visitor types in the street or the FAQ box. The header's Proceed to app button (and the
pricing buttons) point to `/app`; the page has no footer and no early-access form.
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
