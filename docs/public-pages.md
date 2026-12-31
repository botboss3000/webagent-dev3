---
status: living
summary: Landing page files and fonts, its real approval cards, search and link-preview tags, the `search` descriptions in the app settings
covers: crates/modules/webapp/src/pages.rs, crates/modules/webapp/src/configuration.rs, config/webapp/app-settings.json, web/landing/**, web/chat/core/approval-card.js
---

# Public pages: landing page and search tags

The app serves two public HTML pages without sign-in: the landing page at `/` and the app
shell at `/app`. Both are plain files in `web/`; the server adds search and link-preview
tags to each as it sends it. Code: `crates/modules/webapp/src/pages.rs` (`routes`,
`app_shell`, `seo_head`), settings validation in
`crates/modules/webapp/src/configuration.rs` (`search_description`).

## Landing page

`web/landing/` holds the page as eleven files, and Pricing and the silk lines come from
`web/components/`. The scripts are files of their own because
the app's Content Security Policy (`script-src 'self'`, `content_policy` in `crates/modules/webapp/src/pages.rs`) blocks
inline scripts, and they run in this order:

| File | Holds |
| --- | --- |
| `landing.html`, `landing.css` | Markup and styles, light and dark |
| `lighter.js` | Starts the page simple and wakes it up in steps while the device keeps up; the other scripts read the step through `window.WebAgentMotion` |
| `landing.js` | The demos and their wheel, sample dates, header links, jumps between sections, the scroll rail, the Down and Up keys |
| `hero.js` | The street at the top of the page, its drawing tools and the first three businesses |
| `motion.js` | The FAQ's questions and ask box, and the edges of the lists in Safety and FAQ |
| `pricing.js` | A module: the silk lines under the headings of the lower sections, and Pricing with the app's own plan cards (`docs/plans-page.md`) |
| `streets.js` | The other nine businesses of the street; loads with `defer` and uses the tools `hero.js` shares in `window.WebAgentStreet`, so the first view never waits for it |
| `app-ahead.js` | Fetches the app's files in the background, so Proceed to app opens from the browser's cache |
| `guard-cards.js`, `guard-cards.css` | The app's real approval card, from sample data (below); loaded the first time a card shows |

If `streets.js` fails to load, the street has the first three businesses. The Content
Security Policy is also why the page loads no fonts from other sites. Inter and
JetBrains Mono come from `web/vendor/fonts/fonts.css`; the display fonts the demos use
(Instrument Serif, Fraunces, DM Serif Display, DM Sans, Nunito, Space Grotesk, Lexend,
Archivo, Bricolage Grotesque, IBM Plex Sans, IBM Plex Mono, Libre Baskerville, Courier
Prime) come from `web/vendor/fonts/display.css`, which only the landing page loads. They
are latin subsets vendored from `@fontsource` 5.3.x under the SIL Open Font License 1.1.

The page runs in this order: the street, the demos, Safety, FAQ, Pricing. The
header links Demos, Safety, FAQ and Pricing.

- **Street:** twelve sample businesses, each with its own heading, a question that types
  itself, an answer and one staff message. Visitors can swipe, drag, use the dots or the
  left and right keys, touch the scenery, or type a line of their own, which is matched to a
  scripted answer in the browser. Only the scene on show and its neighbours keep painted
  backdrops.
  Northgate Lofts shows message review: a spam line ("Renew your car's extended warranty?") is typed first, "Checking your message…" shows, the
  owner's refusal text answers it ("not passed to the assistant"), and the line is crossed out and fades
  before the real question types and is answered (`spam` in `streets.js`, `ask()` in `hero.js`). With
  reduced motion only the real question shows.
  Each business's door goes in to its demo: tapping the door works at any time, and a "See demo" chip in that
  business's lettering and colours shows over it once the line is typed and answered, before the staff
  message (`door()`, `knob()` and `enter()` in `hero.js`; the door is checked first in `hitAt()`, even while the street is still settling on that business).
  The door opens, the street zooms in through it while the page fills with the demo's colour, and that demo
  comes in, opening it from More demos first if it is there (`scene-demo` in `landing.js`). With reduced motion
  it goes straight to the demo. The visitor's own business has no demo, no chip and no door to go through.
  Basil & Ember shows an outside AI assistant (docs/outside-agents.md): the first line typed there is "Have my AI book
  us a table", the visitor's assistant puts the question to the restaurant, and the restaurant's answer goes back to it
  (`via`, the fourth part of a `qa` entry in `hero.js`). Someone with a phone stands out front; dots run between phone and
  bubble, then a tick. The door then opens the demo as Guest's AI. With reduced motion only the answer shows.
  The hair salon is also a small version of its demo: four looks change the answer, the
  staff messages and the lettering of the line, and three little pages
  (floating, side panel, in the page) open the full demo with the chat in that place.
- **Demos:** the first one is already in place under the street. Skip the demos goes to
  Safety. Sample dates count from today (`DT` in `landing.js`).
- **View by view:** the wheel, a trackpad or a finger moves the page one whole view at a time and never leaves it
  between two (`glide()`, `step()` and the wheel and touch handlers in `landing.js`). A push under a threshold (`STAY`,
  `PULL`) stays; with a demo's chat minimized, any scroll down turns to the next demo at once. The fading end of a swipe is
  ignored. A list, a chat or a section with more than fits scrolls inside first. Whatever else scrolls the page
  (the rail, the Tab key, searching in the page) ends on the nearest view (`snap()`), and a resized window keeps its view.
- **Lower sections:** Safety, FAQ and Pricing are one screen each and come up from below like slides, on one background
  whose colours run on from section to section (`--g0` to `--g3` in `landing.css`; the first is the last demo's colour).
  Safety and FAQ share a layout: a list on the left, what belongs to the picked row on the right. In Safety that is a
  sample request and the checks it goes through. On a phone Pricing scrolls inside itself; nothing is left to scroll after it.
  In a window under 500 px high Safety and FAQ take their natural height, and the page stops once for each screenful of them; picking a row or asking a question there brings its answer on screen, and beside a list the answer stays in view;
  a street taller than the window gets a second stop too. While the visitor is zoomed in, scrolling is the browser's own.
- **Down and Up keys:** one press (or Page Down, Page Up) moves one whole view (`views()`,
  `step()`): the street, each demo with its chat open and then minimized, More demos, then each
  lower section. A section with more than fits scrolls inside first. The keys keep
  their usual job in a text box with text in it, on a slider and in a list of choices.
- **Jumps:** a header link, Skip the demos or a tap on the rail scrolls one screen straight to
  the section, up or down, without showing what lies between (`leap()`).
- **App fetched ahead:** about two seconds after the page has loaded, or as soon as someone points at or
  touches Proceed to app, `app-ahead.js` reads `/app`, follows the module imports and downloads those files
  (about 220, 0.8 MB) at low priority. It runs none of the app and calls no API. It works because stamped files
  are kept by the browser ("Web cache stamps" in `build-service/README.md`). With the browser's data saver on, or
  on a 2G connection, it waits until the button is pointed at or touched.
- **Starts simple, wakes up in steps:** a first visit starts at step 1. `lighter.js` times the gaps between
  frames, in the visitor's browser only, and goes up one step for each smooth 0.7 seconds after the page has loaded.
  Two slow spells in a row (under 40 frames a second), or one under 17, take it down one step, and it does not try
  the higher one again. The browser keeps the step it ended on for a week (`webagent-landing-step`). An even 30
  frames a second is a limit set by the device, not a struggle. Chats, buttons and links work the same at each step.

  | Step | Street | Demo slides | Lower sections |
  | --- | --- | --- | --- |
  | 1 | Painted once and still, without passers-by. The words, the answer and the staff message go on over it. One business fades away before the next fades in, and it moves for a moment after a touch | One slide, standing still; halfway to the next, that one fades in. No wide shadows | Still drawings |
  | 2 | The silk and each shop's own people move | The wheel turns, one slide at a time | Drawings move |
  | 3 | Passers-by, bikes, birds and butterflies fade in | Neighbouring slides and shadows show | As step 2 |

  The still street leaves out what would hang in the air: birds sit on a roof, a wire or a branch, the swing hangs empty
  with a child beside it, and kites, the balloon, splashes and the notes of the music are not drawn (`STILL` in
  `hero.js`, `settle()` in `streets.js`). From step 2 they start from there: birds take off, the child walks to the
  swing. The silk has the same shape at every business. Each typed line uses its business's own lettering
  (`.q-…` in `landing.css`).

  The slides change step only while the wheel stands still (`newAct()` in `landing.js`).
- **Reduced motion:** still drawings, ordinary scrolling, and jumps with no animation. Drawings off screen pause, and so does the street
  once only the strip behind the menu bar is left of it.

The demo chats, the role switches and each demo's minimize button and launcher are
scripted previews: nothing on the page sends data, including what a visitor types in the
street or the FAQ box. The one app address it reads is the public `GET /api/v3/plans`, for the
limits in Pricing; if that fails, Pricing links to the app's Plans page instead. The header's Proceed to app button and
Free's Start free point to `/app`, and the paid plans' See plan details to the Plans page (`/app#/plans`); the page has no footer and no early-access form.
**Approval cards.** Where the page shows an approval, it shows the app's own card: `buildApprovalCard` in
`web/chat/core/approval-card.js` builds it, the same function the chat's composer panel
(`chat-action-panel.js`) uses, fed here by sample approval data, so its markup and words are the app's.
The page passes no `connectionNames`, so an MCP call card there shows the connection id, not its name.
`guard-cards.js` wraps it: Approve or Deny only shows the answer on the card and lets the demo go on, and
sends nothing. `landing.js` loads `guard-cards.js` and `guard-cards.css` the first time a card is shown
(`gcLoad()`). `guard-cards.css` imports the app's `web/chat/panels/panels.css` in a lower cascade layer
(`app-card`), whose rules name only app classes and ids, so they reach only the cards (`.gc`); it sets the
colours the card reads, light and dark. A demo keeps one open card per item: asking again replaces an
unanswered card, and a card whose item was settled meanwhile (`when` on the step) says nothing is waiting. Cards show in:

- **Local shop:** selling as the Shop ability does it (docs/shop.md): stock, the shop's own payment link
  (`shop_checkout`), codes the owner ticked, and a customer's order status (`shop_order`: number and the
  order's email unless signed in; payment, refund and delivery state only). A signed-in customer's refund
  request (`shop_refund_request`) shows the app's "Ask a person for help" card
  (`web/chat/sharing/help-ask-card.js`, through `guard-cards.js` `helpCard`) with the fixed staff text;
  Ask for help passes it on, Not now sends nothing. Staff see requests as alerts and refund in the shop;
  the agent lists none. The payment link opens nothing by itself: pressing it shows a short "Taking you to…" note
  that goes away (`checkout()`). The staff side (adding stock, holds, sales) is not the Shop ability's: the Back office card says it
  comes from the shop's own connected stock system.
- **Apartments:** the chat's header has Share, Request help and People, as in the app ([shared-conversations.md](shared-conversations.md)), each with
  its panel in a side shelf (`shelf()` in `landing.js`, with the app's words copied from `web/chat/sharing/`: a change there needs the
  same change here). Request help explains that the chat is private and asks nobody until its button is pressed; then Luis joins, and the
  People button comes up with the number of unread messages. Share makes a sample link that opens nothing; "Send it to Mia" lets a guest in, and the
  message Mia asks for waits on a card only Bob, whose chat it is, can answer. People lists who is in the chat, with Remove. Removing Mia or Luis clears the sample link and stops what they were doing. What people write
  to each other stays out of the agent's chat. Played by itself, the demo asks for help, and after Luis agrees, the visitor asks the agent for an early move-in application (staff in somebody else's chat can't have the agent save files),
  which appears as a new file in the Building files card. The shop has Request help and People too.
- **Requests only staff can settle** (a tour, a call, a hike, an interview, a print order): the agent asks for a name and email and sends the staff
  a message (`pass()`, the app's `staff_message_send`). It never says that somebody will answer, or when.
- **Restaurant:** as Guest's AI, the guest's own assistant asks the host or uses a guest's tools directly, and booking a
  table waits on a card for the guest (Sam), who gets it as a link. Staff tools are refused. The card beside the chat
  names the ways in (A2A and MCP) and says they start switched off.
- **Bookkeeper:** "Chase missing receipts every Monday" (Bookkeeper) waits on the automation setup card that
  lists the tool its runs may use without asking again.
- **Web studio:** the publish card in the Approvals box, answered only as Developer, who asked for the publish; a client's publish request asks a developer to join the chat.
- **Tutoring:** a tutor's note to parents waits on a "Need approval:" card for `messages.send`.
- **Admin:** "Tool permissions" sets Book and Edit stock to the app's own choices (Allow, Require approval, Off);
  Require approval shows the card to whoever asked in the preview, Off turns the request away. Refund
  requests go to staff, who refund in the shop; Edit stock carries the one-card-per-item checks. "Tool use" counts calls per tool in the words of the app's Permissions & Actions page
  ("2 calls · asked 1"). There is no phone-hiding switch: the app has no such setting.
  "Modes and Models" shows a main model with backups to add and order; when its connection is broken the next backup answers, and the card,
  not the chat, tells what happened (`mpStory`).

With a chat minimized, its demo shows words, chips and cards on the open background, with "Open the chat again" by the button.

In the street a staff message that waits for a yes shows a small copy instead: the card's title, the tool's
name and Approve (`tool` in a scene's `staff`). Every one is written by the person who asked (Mara, Kai, Theo, Luis), so it is theirs to answer. A scene with a
`btn` and no `q` shows something the person received instead (the shop: Rosa's refund request alert and
"Open the chat"; `done` names the pressed button). The whole page names a tool's permission as the app's settings do (Allow, Require approval, Off)
and says who answers a card: the person whose chat it is, whoever asked. In Auto mode Require approval does not ask;
the guard's holds still do. The restaurant's pickup and the shop's sales give the shop's payment link; no demo makes a refund.

The wheel shows six demos and Admin first (Apartments, with message review and a follow-up that is accepted because of the conversation before it, is one of them; Tutoring is in More demos); a "More demos" slide after Admin opens the other
six one at a time or all at once, below Admin. A UI-only change to these files releases
through the broker's `ui_deploy` lane with no Rust build.

## Search and link-preview tags

`app_shell` reads the page file and inserts, right after `</title>`:

- the canonical link, `og:url` and `og:image`, built from the server's public address
  (`V3_PUBLIC_ORIGIN`, else the `app` address in `brand/brand.json`), never from the request's Host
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

`/robots.txt` and `/sitemap.xml` are generated from the same public address. `/favicon.ico` answers with the brand's
`icon-192.png` (docs/branding.md).
