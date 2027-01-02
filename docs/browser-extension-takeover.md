---
status: spec
summary: Browser Extension take-over and safety checks: take-over, failed loads, wait_for, hover, wheel, covers, secret fields, the agent's bar, whether a refused action started, and saving a sign-in
covers: web/browser-extension/overlay.js, web/browser-extension/overlay.browser.test.mjs, web/browser-extension/secret.js, web/browser-extension/secret*.test.mjs, web/browser-extension/guard.js, web/browser-extension/guard.test.mjs, web/browser-extension/popup.*, web/browser-extension/core.js, web/browser-extension/driver-*.js, web/browser-extension/page.js, web/browser-extension/probe.js, web/browser-extension/settle.js, web/browser-extension/sign-ins*, web/browser-extension/signin-look.js, web/browser-extension/confirm.*
---

# Browser Extension take-over and safety checks

Overview, linking and versions: [browser-extension.md](browser-extension.md); the actions themselves: [browser-extension-actions.md](browser-extension-actions.md).

## Take-over while loading, failed loads, wait_for, hover, wheel, covers (0.11.0)

- A take-over ends any wait for a page at once (`stopped` in `settleLoad`): open, navigate and read
  are refused within about 250 ms of the person's first click, key or wheel, also while the page
  loads, in both browsers (0.10.0 waited until the page settled, up to 15 s). Firefox now offers the
  overlay and page scripts to an agent tab from the moment it starts loading, again every 250 ms
  until it is complete (each document takes them once; at most 60 s, one round per tab), with the
  permissions it had (`tabs.onUpdated` and `scripting.executeScript` with `injectImmediately`, for
  the agent's own tabs only). Whether the page may have them is asked before every offer, so a
  loading page redirected to this app or a private host gets none. Only trusted events count as a
  take-over, and the agent's own input announced itself first as before. A take-over is also
  checked after the tab is brought to the front and right before every input (each typed chunk,
  a key, a click after the pointer moved there, hover, wheel, scroll): nothing more is sent, and
  the person's bar stays.
- A page that did not load is said to be so (`loadError` in each driver): every action but navigate
  and close is refused with "The page in tab N cannot be used: reason", and so are open and
  navigate when they end on such a page. Only for a tab on the site list: one that left it is
  refused as before, showing only its host, never a title or address. Chrome knows it from the frame tree (`unreachableUrl`, or a
  `chrome-error:` address) and names the error code shown (`ERR_CONNECTION_REFUSED`). Firefox shows
  its own page under the address, which no extension can script although this one may script every
  address; that refusal on a web address is the sign. The same holds for Firefox's JSON and PDF
  viewers, so the reason names both cases with the page title (in the browser's language): such a
  page could not be read in 0.10.0 either. Before 0.11.0 Chrome read its error page as the site and
  Firefox reported it as still loading.
- `wait_for` waits until a text shows in the page's own text or a control's name or value as a
  read would return them (`text`, case and spacing ignored; the extension's own words, such as
  role names, refs and the cover and dialog notes, never count: `pageWords` in `settle.js`), or a
  control of the latest read does (`ref`); `gone: true` waits for it to go. Exactly
  one of `text` and `ref`; `timeout_ms` 5000 by default, 15000 at most, checked every 300 ms. Frames
  whose site is not allowed are left out as in a read, so their text never satisfies the wait. It
  returns `met: true` with the tab; a navigation (`navigated: true`, the result's tab fields showing where it went) or a page dialog (`dialogs`) ends it
  with `met: false` and that fact, and so does a modal dialog that opens over the page while waiting
  for something to go (`dialog_opened`: what is behind it only looks gone), unless the thing is
  still shown in the dialog; a take-over refuses it; running out of time is a refusal naming
  what was waited for. The latest read's refs are kept as they are (Chrome's read record is left
  alone: `peek`), so read again to act on what appeared.
- `hover` moves the pointer onto a control of the latest read; `wheel` turns the wheel by `dx`/`dy`
  pixels over one (or over the middle of the window without `ref`). Both bring the tab to the front
  first (in Chrome, as click, type and press do; since 0.12.0 `scroll` and `screenshot` do too) and are aimed and checked as a click is (covered, moved, a frame from another site: the
  refusal names the pointer or the wheel); in Chrome a wheel without `ref` is checked against the
  frame at the middle of the window. They return `changes` as a click does. Chrome
  sends real input (`Input.dispatchMouseEvent` `mouseMoved` and `mouseWheel`, already allowed).
  Firefox gives extensions no real mouse: it sends page events, and the result's `note` says so.
  There CSS `:hover` styles do not show (menus that open on mouse events do), and a wheel event does
  not scroll by itself, so the extension scrolls the element under it unless the page cancelled the
  event (then the note says nothing was scrolled).
- A fixed element over the middle of the window without dialog markup (no role, no aria-modal),
  such as an ad, sign-up or consent box, is reported, never taken for the whole page (`cover()` in
  `probe.js`, shared by both reads): the read starts with a `[cover]` line, lists it, then
  `[page] The page behind it:` and the rest of the page. It must cover at least 15% of the window,
  leave at least 40 characters of page text outside it and lie over some of that text, so an app
  whose content sits in a fixed root (or a fixed panel beside a fixed sidebar), a cookie bar or a
  sticky header is not one. Inside it, short text-only elements (up to 40
  characters, at most 12, in any language, headings left out) get refs as
  `[ref] may be clickable "text"`, since such boxes often draw their Close as plain text with a
  script handler the extension cannot see. Only real dialogs (as in 0.10.0) narrow a read.
- Reaching them (In progress): the server admits only the 0.10.0
  actions; `wait_for`, `hover` and `wheel` reach the extension once Browser Control maps
  `browser_read` and `browser_input` onto the person's own browser, in a later release. The
  take-over, failed-load and cover changes apply to the existing actions at once.
- `screenshot` (0.12.0) returns a picture of the visible part of the agent's own tab: Chrome
  `Page.captureScreenshot` (added to `COMMANDS` for this alone), Firefox `tabs.captureTab(tabId)`
  (never `captureVisibleTab`, which takes whatever tab the window shows; `<all_urls>` was already
  granted). It is refused where a read is (`tabRefusal`). Before the capture the overlay draws grey
  boxes in its closed shadow root over every frame the call may not see (another site, a listed site
  the person has not agreed to, this app's own or a private host, a frame it cannot look into, and a
  frame that it or anything above it scales, turns, skews or zooms, since its inside cannot then be
  mapped onto the window) and over every secret field ("Secret fields" below), in child frames and
  shadow roots too, and hides its own bar and pointer (`mask()` in `overlay.js`). It moves the
  overlay to the end of the page, and its host's styles are `!important`, so page CSS cannot make
  it see-through. Closed shadow roots: Firefox's script sees into them and covers what they hold;
  Chrome's cannot, so a closed root (child frames included) holding a frame or a secret field, or
  whose host has one among its own children (shown through a slot whose turn the extension cannot
  see), refuses the picture (`closedRefusal` in `driver-cdp.js`, `DOM.getDocument` with `pierce`,
  within 10 s; no element is skipped by its name). Above a frame, the slot it is shown in counts
  before its parent, so a turned box around a slot covers the frame whole. The
  cover is confirmed (`masked()`, which only `true` passes): the boxes still match a fresh scan, the
  overlay is still last in the page and drawn plainly (opacity, visibility, filter, clip, mask,
  transform and blend mode of it and of `<html>`), and it is the topmost element at the corners and
  middle of each box's part inside the window. A secret field or frame in the page's top layer, a
  top-layer element (dialog, popover) over a box, full screen, a page element drawn over the cover
  or a cover that moved refuses the picture. The page must draw twice with the cover up within 8 s
  (a minimised or hidden window draws nothing: refused), and the capture itself must finish within
  10 s. Firefox does not bring the agent's tab to the front (on Android it would cover the person's
  own tab): for a tab behind another one (`document.hidden`) it waits 120 ms instead, since
  `captureTab` draws the tab anew for the picture; tested with the tab behind another agent tab,
  the boxes were in every picture and the tab stayed behind. Chrome brings the tab to the front
  first (`showTab`). The cover is confirmed again after the capture (Chrome also checks closed roots again), the
  site and take-over are checked again (`still()`), and any change drops the picture; `unmask()`
  always runs, and should it never come (the background stopped), the cover takes itself away
  after 15 s, so the second check refuses. No vault fill exists in the extension yet, so there is no
  vault-filled field to mark; a later vault fill must add its fields to the cover.
  The result is `{image, mime, width, height, covered, url, title, tab}`: the image's base64 stays
  under 180,000 bytes (the server refuses results over 200 KB), made at most 1280 px wide first, then
  JPEG at quality 0.8, then 0.6, then 960 and 640 px wide, else refused; `url` is cut to 2048 and
  `title` to 300 characters. The extension keeps nothing of it. The server (Browser Control) turns
  the image into an attachment of the agent's reply (`publish_reply_file`) and gives the model only
  `{attached, width, height, url, title}`; the base64 is never stored in the action record. The
  attachment belongs to the chat: deleting the chat deletes it, and it counts against the chat
  owner's file quota (a quota refusal comes back as a failed action with the reason). In progress:
  the server admits `screenshot` once Browser Control's release adds it to its actions.
- `touch` (0.13.0) taps a control of the latest read (`ref` required); `pinch` puts two fingers
  together or apart by `scale` (0.25 to 4) at a control or, without `ref`, the middle of the window.
  Both come to the front first and are aimed and checked as a click is (covered, a frame drawn at
  another size, a frame from another site: the refusal names the tap or the pinch). Chrome's pinch
  moves each finger straight up and down from where it is aimed, up to 80 px × the larger of scale and
  1/scale, plus 10 (`pinchReach`; measured in Chrome 159: 265 px at 0.25, 140 at 0.5, 155 at 2, 310
  at 4). That whole path must stay in the window, inside the control when a `ref` is given, and every
  40 px of it passes the same frame check (`pinchPath`), so neither finger lands in another site's
  frame; otherwise it is refused before any input, saying how far the fingers move, and the outline is
  cleared. The take-over check runs again after the path check, right before the pinch. Chrome sends real
  touch input (`Input.dispatchTouchEvent`, a touch left down is cancelled; `Input.synthesizePinchGesture`
  with touch fingers), which pages see as touch, pointer and mouse events; no touch emulation is
  switched on, so pages that test for a touch screen do not find one and nothing stays changed in the
  tab, and the browser's own zoom does not change. Firefox gives extensions neither: a tap is page
  events (touch pointer events, touch events where that Firefox makes them, then a click) and the
  result's `note` says so; a page that cancels the tap's touch events has handled it itself, so no
  mouse events or click follow (as in a browser) and the `note` says that; `pinch` is refused there
  before anything happens. They return `changes` as
  a click does, with `tapped` or `pinched` and `scale`. In progress: the server admits them once
  Browser Control's release adds them to its actions.

## Take over button, popup and the agent's bar (0.14.0)

- Take over (0.14.0): the bar shows a Take over button while the agent works and Hand back while the
  person has control; the extension's popup shows the same pair, with a line in plain words saying
  what each shown button does. Only the person's own click on the bar counts (`isTrusted`), and the
  popup's `take-over` message is accepted only from the popup page, as `hand-back` is. Both take the
  same path as the person's own input (`setPaused`), so the action under way stops before its next
  input: every real input in Chrome checks for a take-over right after its announcement, which on a
  busy page may wait (a click between its move and its press; never between a press and its
  release), and typing checks before every few characters. The next action is refused until hand-back,
  also when the agent has no tab open yet. The bar lets clicks through to the page everywhere except
  on its buttons (`pointer-events` only on them); at phone width or with a touch pointer its buttons
  are at least 44 px high and the bar sits closer to the edge, and in the popup they stack full
  width. Buttons have no native tap wash, a pressed state and a keyboard focus outline.
  The bar makes way for the agent: it moves to the top edge when it would lie over the box about
  to be used (`clear` in overlay.js), and back when the next one is under it there. That happens
  before every hit test that decides where input lands, so the test sees the page and not the bar:
  in `aim` (probe.js), in `pointInFrame` for a control in a same-process frame, and in `frameAt`
  for every Chrome input point (a frame in another process aimed at by its box centre, a wheel or
  pinch at the window's middle, and a pinch's whole finger path at once). A hit that is still the
  bar's own (`ownOverlay`) is never read as the top page: the input is refused, naming the agent's
  own bar. Right before the input the bar is asked again and must stay put; if it would move there,
  nothing is sent. Its buttons are never switched off, so the person's click on them never reaches
  the page. `scroll` gets the same frame check at the window's middle as a wheel without a ref
  (0.14.0; before, a frame there got its wheel unchecked).
  Firefox has no real pointer input (page events go straight to the element), so the bar is never
  in its way.

## Whether a refused action started (0.15.0)

A refusal reports `started: false` only when it is proven that nothing which can leave an effect was sent
for that call; the app treats such an action as safe to repeat. The background keeps one tracker per call
(`effectTracker` in guard.js, keyed to the call id): anything unknown, such as another call or none, counts as
started. The mark is set before the command is sent, so a timeout, detach or crash during the send counts too.

- Chrome: every DevTools command counts as an effect unless it is listed in `NO_EFFECT_COMMANDS` (reads, the
  overlay world, aiming and the agent's bar). Today the effects are Input.* (pointer, keys, text, touch, pinch),
  DOM.focus, Page.navigate and answering a page dialog (Page.handleJavaScriptDialog). The two page-script calls that change a field mark themselves: selecting the text
  before `clear` and choosing a drop-down's option. A test fails when a new command appears without a decision.
- Firefox: every page.js method counts except the repeatable reads and the change watch, and navigating counts.
  A reply lost because the page left still counts as started.
- Opening and closing a tab count. Not counted: the bar moving away, the announcement, scrolling a control into
  view to aim at it, showing the agent's tab, and the consent window.
- So a covered control, a take-over before the first input, or a bar with no room gives `started: false`; a
  take-over between a click's move and its press, or partway through typing, gives `started: true`.
- Tested (0.15.0): node suites; on the sidekick in Chrome, a covered control (false), a click while taken over
  (false), and a take-over between move and press (true). In Firefox, a covered control (false); the popup
  cases cannot be driven there.

## Secret fields (0.20.0)

`secret.js` decides which fields hold a secret: a password, a one-time code, a PIN or a card. It is the rule of the browser
inside the app (`isSecret` in `web/pages/agent/browser/agent-rules.js`; `secret.test.mjs` keeps the two equal): by type,
by `autocomplete`, by the words in the name, id, placeholder, title, `aria-label` and label, a one-line field that says only
"code" or "token" (one that says which code, such as "Discount code", is an ordinary field), and a row of 4 to 16 boxes for
one sign in one form, or on a page outside forms (fewer say too little, and a crossword or sudoku has more). When in doubt a
field is secret, so a small board game with a box for each sign counts too.

- **Reads** give its value as dots, in both browsers, also in frames and in open shadow roots, whatever role its page gave
  it; the options of such a list are left out. Chrome's driver looks the fields up in the DevTools tree (`secretFields` in
  `driver-cdp.js`), closed shadow roots included, and names a button, label or heading around such a field without what the
  field holds. On a page that cannot be checked within 10 s every field's value is dots, and so are the digits in names.
  Firefox reads nothing in closed roots.
- **Pictures** cover it (above), and the **caption** on the page shows dots while the agent types there.
- A field stays secret once the extension saw it was one, also when its page renames it or turns a password into plain
  letters ("show password"; the top page's own fields at any time, those in frames and shadow roots once a read, picture or
  typing looked at them).
- **Not recognised:** names in most other languages, a text beside the field that is not its label, boxes of a code without
  a limit of one sign, more than 16 boxes outside forms (several codes), a label in the shadow root a field is shown in, and a code split over a page and its frame, unless something else about the field says so.

This decides what is shown, not what the agent may do: typing into a password or code field in the person's own browser
follows the same approval as any typing there. What a page writes outside a field, such as a code in a message, is read.

## Saving a sign-in (0.22.0)

When the person has control and signs in to a website in an agent tab, the extension can ask **Save this sign-in?**
What is saved, for which agents and what the server checks: `docs/browser-sign-ins.md` "From the person's own browser".

- `sign-ins.js` (background) holds what was typed, with the rules of the browser inside the app (`signin.js`, without
  sessions): in memory only, gone after Save, Not now, five minutes, leaving the website, handing back, closing the tab,
  unlinking, and when the background stops. Cookies are never read.
- `overlay.js` reads the page (`signin-look.js`) only while the person has control and the server said that a login may be
  saved there. Only what the person typed, or their browser filled in, counts. A look counts for the address it was taken at.
- The card stands in the overlay's closed layer and names the website and the user. In Chrome Save counts only as the
  person's own press, on a card that stood still in plain sight for 0.6 seconds: Chrome says itself whether anything lies
  over it (`IntersectionObserver`, `trackVisibility`). Otherwise nothing is saved and the card says so.
- Firefox cannot tell that, so each Save is asked again in a window of the extension (`confirm.html`), which no page can
  cover or imitate. The layer's element is made in an empty document: a page that defines `webagent-overlay` as its own
  element could otherwise open the closed layer in Firefox.
- Never in private windows, draft checks or the person's other tabs, and never after an answer of 400 or more.
- From that window Firefox asks once whether the extension may send a login (`authenticationInfo`, optional). Versions that cannot ask (before 140, Android 142) show no card.
