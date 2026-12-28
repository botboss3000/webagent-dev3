---
status: spec
summary: Browser Extension builds, linking and app sites, icons, renaming, and submitting to the Chrome and Firefox stores
covers: crates/modules/browser/src/own.rs, web/browser-extension/core.js, web/browser-extension/probe.browser.test.mjs, web/browser-extension/driver-*.js, web/browser-extension/page.js, web/browser-extension/probe.js, web/browser-extension/settle.js, web/browser-extension/dialogs.js, web/browser-extension/guard.js, web/browser-extension/builds.js, web/browser-extension/build.mjs, web/browser-extension/install.*, web/browser-extension/manifest.*.json, web/browser-extension/updates.json, web/browser-extension/privacy.html, web/browser-extension/overlay.js, web/browser-extension/overlay.browser.test.mjs, web/browser-extension/popup.*, web/browser-extension/read.test.mjs
---

# Browser Extension

One shared core (`web/browser-extension/core.js`) with a page driver per browser: `driver-cdp.js`
(Chrome debugger) and `driver-dom.js` + `page.js` (Firefox scripts). `builds.js` lists each
download's files; the install page and `build.mjs` pack the same bytes.

## Clicks and action results (0.8.0)

- `probe.js` runs in the extension's own script world of each agent tab (Chrome: the overlay world;
  Firefox: the content-script world), so page scripts cannot fake its answers. It runs only where the
  overlay may (`showsOverlay`: an agent tab on http(s), off the app's and private hosts).
- Chrome registers the overlay for every new document of an agent tab (`Page.addScriptToEvaluateOnNewDocument`),
  wherever its pages lead. Since 0.12.0 that script starts with a gate (`overlayGate` in `guard.js`,
  the same rule as `forbiddenHost` with the app's and the linked address's hosts) and stops before
  showing anything on a page that is not http(s) or is on a forbidden host, so the overlay never
  appears there even before the next action lets go of the tab. Since 0.13.0 the bar stays out of child
  frames (Chrome runs a new-document script in every frame): a frame's own bar took the agent's real
  click into that frame for the person's input and took over. A child frame on an allowed host gets
  only a watch instead (`frameWatch` in guard.js): the person's trusted pointer, key and wheel input
  there is reported with its time through the same `__webagentUser` signal. The background remembers
  per tab the windows in which the agent announced its input (every `expect`, `announced` in
  driver-cdp.js) and drops a report from inside one (`frameInputIsPerson`); any other report takes
  over as the bar's own watch does, and the bar in the top page shows it. Every real input (click,
  hover, wheel, scroll, tap, pinch, typed text, key) is announced again right before it is sent, as
  aiming into a frame takes many debugger calls after the action's first announcement; a click is
  announced once more between its pointer move and its press, because Chrome sends the press only
  once the page has handled the move.

  When the input happened, not when the page handled it (0.14.0): a busy page can handle input
  seconds after it was sent. The frame watch and the bar both judge an event by its own stamp,
  turned into wall time as `Date.now() - (performance.now() - event.timeStamp)` (how long ago it
  happened), so a clock that drifted after sleep does not shift it. Measured in Chrome 159: debugger
  input is stamped when it is sent (1 to 2 ms after the send, also with the page blocked 1.5 s), and
  page and background clocks agreed within 1 ms. A window has a start as well as an end (`addWindow`,
  `agentWindow` in guard.js): it opens once the page has run the announcement (the person's input
  while the call waited on a busy page stays theirs) and ends 800 ms later, so the agent's input sent in time counts as the agent's however late the page handles it,
  and the person's input from between two announcements stays the person's even when a later window
  ends after it. The window is not made longer, which would also hide the person's own input.

  Frames already loaded when the extension attaches to the tab (the first page the agent opens)
  get the watch at attach (`watchLoadedFrames`); later ones get it from the new-document script.

  Known limit: these frames do not notice the person's input, as there is no watch in them: in
  Chrome a frame drawn by another process (usually one from another site) and a frame without a web
  address of its own (about:blank, srcdoc, data:, blob:, which the gate stops as not http(s)); in
  Firefox every child frame (it puts the overlay into the top document only). The person takes over
  with the Take over button on the bar or in the extension's popup (0.14.0), or by clicking, typing
  or turning the wheel anywhere in the page outside the frame.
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
- Covered controls: before a click both drivers look for a point where the control itself is topmost
  (`elementFromPoint`, open shadow roots included). The hit counts when it is the control, inside it or
  inside its own label, with no other control in between (a link, button, field, drop-down, summary or
  interactive role); a hidden input is aimed at through its label. The centre is tried first, then eight
  more points of each box (a link wrapping over two lines has several). When one single control fills
  the target (a menu item or tab made of one link, which reads list only as the outer control), the
  click presses that inner control: only when every point tried hit that same control through the
  target itself, none covered or outside the window. Otherwise it is refused (as covered when something
  covers part of it), also for a checkbox whose label is only a link. A target that is in effect one inner control (a
  padded tab or menu item around one link: the same non-empty text, no other control, no picture
  outside it, no different name of its own) has that control pressed at its centre; the click still
  reaches the target's own handler.
  The control is scrolled into view instantly first, so smooth-scrolling pages are measured where the
  control ends up. The control is aimed at again
  right before the click. Refused, naming only a tag or known ARIA role (no page text, since failed
  results are not yet marked as page content): covered at every point, every point lands on another
  control inside it, or no visible size. Typing and keys are not hit-tested, since they go to the
  focused control.
- Controls inside child frames (0.13.0): Firefox aims from the top document, and at each frame on
  the way up the frame element itself must be topmost at the point (`probe.js` `above`), so something
  in an outer page drawn over the frame counts as covering the control; the frame's border and
  padding are counted. Chrome aims in the child frame's own overlay world (`pointInFrame`, for a
  frame in the tab's process), moves the point by where the frame element shows its document
  (`DOM.getFrameOwner`, `DOM.getBoxModel` content box) and takes it only when its own hit test there
  (`DOM.getNodeForLocation`) lands in that same frame. A frame drawn at another size than it is laid
  out, or turned, mirrored or skewed (a CSS transform, `scale`, `rotate` or zoom on it or around it), is
  not aimed into: refused, saying so. Chrome also takes the point only when the node there is the
  control, inside it, its label or the inner control it presses; a frame it reaches where the control
  cannot be aimed is refused (read again), never clicked at its box centre. A frame in another process
  (another site) is still aimed at by the control's box centre, as before. Known limit: a padded tab
  with an icon beside its link is clicked on its padding (reported as no visible change).
- Waiting (`settle.js`): after click, type and press, a document or tab still loading is waited for up
  to 15 s (`still_loading` after that). Once loaded: a first DOM change is waited for up to 1.5 s, then
  400 ms without changes, at most 3 s from the load. A navigation counts as a change; the new page is
  watched once loaded, where `probe.js` may run.
- The result carries `changes`: the new address and title, controls that appeared (with refs from the
  read taken after the action, which becomes the latest read) and ones that went, at most 10 each plus
  `more`. The read after the action counts only when the tab is still on the same allowed address
  afterwards; a tab that left the list shows only `host`. Controls are `role "name"` only, never a
  field's value, and without an earlier read none are listed. Nothing seen: `no_visible_change`, which
  says it does not mean the action failed; the same action again with no change adds `repeated`.
  Still changing at the cap: `still_changing`.

## New tabs and page dialogs (0.9.0)

- A tab that an agent tab opens while the agent's click, typing or key runs there (a link with
  `target=_blank`, `window.open`) becomes the agent's, never one opened at another time or during the
  person's take-over, and never one the person opens. Each such tab is tied to that one action and its
  chat: the action's own result reports it, or, when its address comes later, the next result of the
  same chat only (no chat, no report). A take-over drops every tab still waiting for its address, and
  an action that fails ends its window all the same. In Chrome a click, typing or key first makes the
  tab its window's shown tab when it is not (the window is not focused), because Chrome names the
  shown tab as a new tab's opener. This happens before aiming, so a page that changes when shown is
  aimed at as it is then. Firefox names the right opener and does not do this (on Android it would
  pull the agent's tab over the person's). It joins only once its address is known (a popup
  starting at `about:blank` is decided when it gets one, up to a minute), on a listed, agreed site
  that is not forbidden (`newTabVerdict` in `guard.js`); every action checks it again as any agent tab.
  Otherwise it stays open as the person's (it may be their sign-in or payment window), is never closed
  and is reported with its host only. The result lists it in `new_tabs` (`adopted`, and `current: true`
  when it became the current tab). For another owner's agent (`confined`) it is recorded with that
  agent's tabs, never the person's own agents' current tab; the server records such a tab with that chat's
  tabs, as it does the tabs its own `open` returned (`adopted_tabs` in `crates/modules/browser/src/lib.rs`),
  so the chat can act in it; an entry left to the person is never recorded.
- Chrome: a tab in the agent's group window joins the group; one in another window (a popup window)
  stays there, recorded as the agent's, since grouping would move it (input to a just-moved tab can
  arrive late enough to look like the person's take-over). Once the person moves it to another window
  or into a group it is theirs again. A tab left to the person that the browser put in the agent's
  group is taken out of it. Firefox gives a popup window no opener tab,
  so it is never adopted; the result says the page opened one (counted by `dialogs.js`'s
  `window.open` wrapper).
- Dialogs in an agent tab are answered by the extension, never during the person's take-over (those
  stay for them): an alert is closed, a confirm or prompt cancelled, and "leave this page?" answered by
  staying, with a note on how to go elsewhere. Accepting a confirm waits for lane B's risky-click
  check. Results (and reads) list them in `dialogs` (`type`, the page's text up to 300 characters,
  `answered`). The text is shown only when the dialog came from a site this call may use and was
  agreed to (`shownDialogs` in `guard.js`; the tab may have passed through another site since), the
  kind and answer otherwise. Chrome answers through
  `Page.handleJavaScriptDialog` in attached (agent) tabs. A page that loads while the person has control (they followed a link) is marked as theirs before
  `dialogs.js` goes in, so its dialogs stay theirs too. Firefox cannot answer a real dialog:
  `dialogs.js` in the page's own world of agent tabs on a listed, agreed site of their last call
  replaces alert, confirm and prompt (off the list a page keeps its own dialogs, for the person, and
  no extension script is put in it); a page can
  call the originals it kept, or send the same event itself, which only adds its own text.
- Known limits: in Firefox a dialog the page opens while loading, before `dialogs.js` runs, stays real
  (since 0.11.0 `dialogs.js` is offered from the moment the tab starts loading, so only a dialog opened
  before that first offer, about 250 ms, is missed; an alert from a script further down the page is
  closed and reported as usual);
  the page then stops answering and the next action fails after 10 s saying so, for the person to
  close it (while the tab still loads, the message says it may be either). `navigate` still works from
  a page the extension's scripts do not run on (about:blank, a failed load), without the overlay. Dialogs and popup counts are
  only read from pages where the extension's scripts already run, never by injecting them. Firefox does not ask "leave this page?" for the agent's input, which is not a real user
  action, so the page is simply left.

## Reads while loading, unmarked controls and modals (0.10.0)

- `open`, `navigate` and `read` wait for the tab to finish loading (`settleLoad` in `settle.js`); the
  tab's own status counts, so a new tab no longer answers from its first blank document (0.9.0 and
  earlier could return `open` with an empty address and title). A page that never finishes (a
  hanging ad or request) is not waited for in full each time: the wait ends once the document is
  interactive, shows text and has not changed for 2 s, and a document that already had one full
  15 s wait gets 2 s at most. The page being left is never taken for the new one: navigate takes
  its document's id first (not for a `#part` on the same page), and while that document still shows
  neither shortcut applies; if the new page has not started to show after 15 s, navigate says so.
  For a read, a complete document in a loading tab counts as the one being left only when Chrome
  reports a pending address (`pendingUrl`); a read is then refused as for an empty page, without
  the old page's contents. Otherwise it is the page (a finished page whose added frame never
  answers keeps Chrome's tab loading): the read returns it with `still_loading` after the full wait,
  and 2 s at most the next time. A navigation called off (the agent stayed on a page that asked
  before leaving) is noticed after 1 s. A result from a page that has not finished says so in
  `still_loading` and shows what the page had; a read of a page that still shows nothing is refused
  with advice to read again, never returned as an empty page (in Firefox the refusal adds that the
  page may show a dialog the extension cannot close). If the person took over during the wait, the
  action is refused as at its start. Firefox's page scripts are injected at once
  (`injectImmediately`), so they answer in a page that is still loading.
- Reads list a control without a role as `[ref] clickable "text"` when it has an `onclick` attribute
  or a pointer cursor its parent does not have, a name the person can see (its visible text up to 80
  characters, else `aria-label` or `title`), no control inside and none around it, and a visible box
  (`clickables()` in `probe.js`, shared by both reads; at most 200). Only interactive roles count as
  controls, so one inside `main`, a region or a dialog is listed, and other roles on the element
  itself (presentation, none) do not exclude it. One inside another is listed by itself as well, and
  a click on the outer one follows the inner-control rule of clicks (a free point of it, never one
  where the inner one would be pressed). Click handlers a page adds in its own script are invisible to
  the extension; the pointer cursor is the sign such pages give. Chrome fetches these elements with
  `Runtime.evaluate` only (no new debugger command) and lets go of them after each read. Chrome leaves
  "uninteresting" elements (a bare `<p>` or `<span>` whose handler a script added, such as a pop-up's
  Close) out of its accessibility tree and keeps only their text; since 0.11.1 such a clickable or
  cover leaf is found by its text nodes (`DOM.describeNode`) and listed once, with its ref, in place
  of its text. This works in the top document only, as the clickables are found there; in a frame
  such an element is still read as plain text. A list of options (`listbox`) lists its options as well.
  A heading with a name reads as `# name`; since 0.12.0 controls and clickables inside it (an
  accordion's `<h3><span>Shipping</span></h3>` with a script handler) are listed after it with their
  refs, in both browsers, while its plain text is not repeated.
- While a modal dialog is open, a read lists only the dialog and ends with a line saying the rest of
  the page is hidden behind it until it closes (`modal()` in `probe.js`). A `<dialog>` opened with
  `showModal()` counts as is. An `aria-modal=true` element counts only when it is really on top:
  shown (opacity included), at least partly in the window, and the topmost element at the centre of
  its visible part inside it, so a closed dialog kept transparent, off-screen or click-through hides
  nothing; of several, the one on top. For such a dialog, positioned elements outside it that lie on
  top of it (an option list or date picker added to the end of the page) are read with it. Frames
  are read whole.
- In 0.10.0 the Firefox take-over overlay reached a new page only once it had loaded; 0.11.0 fixes
  this (below).

## App sites

`content_scripts.matches` in both manifests lists the WebAgent sites a build can link to:
`dev.webagent.live` and `webagent.live`. A browser is linked to one at a time; linking to the other
asks first. The agent never acts on any of them, linked or not (`APP_HOSTS` in `core.js`).
A site works only once it runs a release with the extension's API and pages.

Adding a site changes the manifests (and `host_permissions` in Chrome). Chrome then normally turns the
extension off until the person accepts the new permission, and each person links again there.

## Renaming

The packed name is the brand's name ([docs/branding.md](branding.md)); `builds.js` puts it in place of
every `WebAgent` in the packed files, and the addresses `app` and `site` in place of `https://dev.webagent.live` and
`https://webagent.live`, so the sources keep those as placeholders. After an address change people must allow the new site
once, and installed Firefox copies look for updates at the old address, so keep it answering. The icons are
`brand/extension-icon-16/32/48/128.png`, exported from `extension-icon.svg`. The install and privacy pages take the
name from there too. The store listings are edited separately. Each change needs a new version and a store review.

Never change `browser_specific_settings.gecko.id`: Firefox would treat it as another extension.
It is a random ID, so it survives a rename or a new domain. Chrome assigns its own permanent ID.

The build needs the brand values: without `web/shared-assets/brand/brand.js` beside the extension
folder `builds.js` stops with an error naming what is missing (0.13.0).

## Browser Control in the person's own browser (server side, B2b-2a)

When a Browser Control call is decided for the person's own browser (`docs/roadmap/browser-control-merge.md`,
"Which browser a chat uses"), `execute` in `crates/modules/browser/host/browser.rs` reads the browser from the
call's pending record, checks that the chat still uses it, and queues the call for the extension (device of the person in the chat, consent, confined tabs), with
Browser Control's allow and block lists as its sites (`rules::own_sites`; the blocked hosts also go out in `blocked_hosts` and `blocked_sites`, see
docs/roadmap/browser-control-merge.md).
`crates/modules/browser/src/own.rs` turns it into the extension's action: browser_read `tabs`, `open`, `navigate`,
`read`, `scroll`, `close` and browser_input `click`, `type`, `press` with `ref`, `tab`, `clear`, `submit`; it needs
0.10.0 (`own::SHARED_MIN`): the queued call is marked `shared` and `rules::offered_to` gives it only to an
extension that new, also after `forget` returns it to the queue, so an older linked browser never takes it. Everything else is refused before it is queued, with the reason; nothing falls back to
the server browser. A switch away from the own browser withdraws an action the extension has not taken yet (under
the same gate as `ack`); one it took reports its result. Since broker task `browser-extension-removal` this is the
only way an agent reaches the extension: the Browser Extension ability and its `browser_extension_status` and
`browser_extension_action` tools are gone (see docs/roadmap/browser-control-merge.md, part 2b). Linked devices,
consents, the install page and the Manage account page did not depend on the ability and are unchanged.

## Packaging

`node web/browser-extension/build.mjs chrome OUT` and `… firefox OUT` write the folder and archive.
Raise `version` in both manifests for every submission.

## Chrome Web Store (Planned)

Upload the zip and set visibility to Unlisted. Permission reasons for the dashboard:

| Permission | Reason |
| --- | --- |
| `debugger` | Reads and operates the page in the agent's own tabs with real input events; never attached to the person's other tabs. |
| `tabs`, `tabGroups` | Opens the agent's tabs, keeps them in one visible group and checks a tab's address before each action. |
| `sidePanel` | Shows the person's chat beside the page when they click Open chat. |
| `storage` | Keeps the link to the person's account. |
| `alarms` | Reconnects after the browser suspends the background worker. |
| App sites | Links to the signed-in account and exchanges actions and results. |

Single purpose: let the person's agent work on allowed sites in its own tabs while they watch, chat
and can take over. No remote code: every script is in the package.

## Firefox (Planned)

Unlisted signing, with the add-ons account's API key and secret in the environment
(`WEB_EXT_API_KEY`, `WEB_EXT_API_SECRET`), never in a file here:

`npx web-ext@8 sign --channel=unlisted --source-dir OUT/firefox --artifacts-dir OUT/signed`

Publish the signed `.xpi` on the app and add it to `updates.json` (version, `update_link`), which
installed copies read through `update_url`. A public addons.mozilla.org listing does not
accept `update_url`: remove it from the manifest for that submission.

## Privacy

`web/browser-extension/privacy.html` is a draft until the owner approves it. Update it whenever the
extension reads, sends or keeps something new.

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
  mapped onto the window) and over every secret field (`type=password`, or any element whose
  `autocomplete` is current-password, new-password, one-time-code or `cc-*`), in child frames and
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
  vault-filled field to mark; a later vault fill must add its fields to the cover. A password the
  site itself shows in plain text (its own "show password" button turns the field into a text field
  without an `autocomplete` mark) is visible in the picture, as it is in a read.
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

## Whether a refused action started (0.15.0)

A refusal reports `started: false` only when it is proven that nothing which can leave an effect was sent
for that call; the app treats such an action as safe to repeat. The background keeps one tracker per call
(`effectTracker` in guard.js, keyed to the call id): anything unknown, such as another call or none, counts as
started. The mark is set before the command is sent, so a timeout, detach or crash during the send counts too.

- Chrome: every DevTools command counts as an effect unless it is listed in `NO_EFFECT_COMMANDS` (reads, the
  overlay world, aiming and the agent's bar). Today the effects are Input.* (pointer, keys, text, touch, pinch),
  DOM.focus and Page.navigate. The two page-script calls that change a field mark themselves: selecting the text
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

## Blocked sites (0.14.0)

Each call may carry `blocked_sites`, the hosts the agent is blocked from (the `blocked_sites` field of the queued
call, set by the server in `crates/modules/browser`; see `docs/roadmap/browser-control-merge.md`). A host is blocked when it equals an entry or is a
subdomain of one, never a parent: blocking `admin.example.com` leaves `example.com` usable, unlike
`blocked_hosts` (the app's own and private hosts), which also closes parents. Anything but an array
of plain host names counts as none, and an entry that is not one is skipped (`blockedSites` in
guard.js); it never changes `sites` or `blocked_hosts`. The entries ride in the call's `blocked`
list marked with `=` (`BLOCKED_MARK`), so every check that reads that list sees them:

- `open` and `navigate` to a blocked host are refused like an address off the list.
- A tab on a blocked host, reached by a redirect, a clicked link or a page leaving for it, is
  refused for every action but `close` and `navigate` ("a site this agent is blocked from"); this
  covers `wait_for`, which ends with that refusal. A page that is leaving is judged by where it goes.
- `tabs` and action results show such a tab by its host only. A new tab or popup that lands there
  is left to the person (`newTabVerdict`). A dialog from it shows its kind and answer, not its text.
- Frames: aiming into a frame on a blocked host is refused before the same-site shortcut
  (`frameRefusal`), and a Chrome read names such a frame by its host only, without its contents.
  Firefox reads never go into a frame from another origin, a subdomain included.
- Screenshots cover such a frame as one off the list (`mayShow` in overlay.js), and a tab on a
  blocked host gets no picture.
- The overlay and the take-over watch still run there, as on pages off the list.

In progress (lane B's `offer()` release): the server will decide the `blocked_hosts` fallback by the polling
device's version (below 0.14.0 the blocked sites are added to `blocked_hosts`, which blocks parents too). Until it
ships, every version gets the blocked sites in `blocked_hosts` as well as in `blocked_sites`.

## Version, updates and unknown actions (0.13.0)

- The version the extension tells the server (`x-webagent-extension`) is written in `core.js`
  (`VERSION`), and `guard.test.mjs` keeps it equal to both manifests. Before 0.13.0 it was read from
  the manifest on disk: Chrome keeps running an unpacked extension's old scripts until it is
  reloaded, so a copy whose files were replaced without the reload arrow reported the new version
  while running the old code, and the server, which picks the actions it sends by version
  (`own::SHARED_MIN` and the later minimums), could send it an action it does not know.
- At start, when the built-in version differs from the manifest on disk, the background reloads the
  extension once (`chrome.runtime.reload()`, `reloadForUpdate` in `guard.js`), before it polls for
  work. It is remembered per manifest version (`reloaded_for` in local storage), so it never loops; if
  the two still differ, the built-in version is what the server sees, and it says the extension is
  out of date. This only helps updates from 0.13.0 onward: older code has no such check, so the
  install page's reload arrow stays the way to update to 0.13.0. It never reloads while the person
  has taken over (a reload empties session storage, which would hand control back to the agent);
  it waits for a later start then. Like the reload arrow, it closes the extension's open pages (the
  side panel included) and empties session storage: the agent's tab group, its list of own tabs, the
  current tab and the side panel's conversation are forgotten, so the agent's tabs stay open but are
  no longer its own and its next action opens a new one. Chrome switches an unpacked extension off
  at a reload when Developer mode is off (seen in a test profile). If that happens the extension
  stays off until Developer mode is turned on in `chrome://extensions` and the extension is enabled
  again there.
- An action this version does not know is refused before anything happens in a tab: "Unknown action
  <name>: this extension (version …) does not know it; it needs updating", with `started: false`.
  So are a pinch in Firefox, a tap without `ref` and a pinch scale outside 0.25 to 4. One polling
  loop runs at a time (`exclusive` in `guard.js`), however many start events come at once. Up to 0.12.0 an
  unknown action was refused only after the extension had picked and checked the agent's tab,
  attached and shown the overlay there; no input reached the page.
- `builds.js` stops the build with an error naming the missing brand values (name, app, site)
  instead of writing "undefined" addresses into the manifest, which the browser refuses to load.
- Tested (0.13.0): node suites; Chrome and Firefox through the test harness on the sidekick (aiming
  in a frame, a frame covered by the top page, a scaled frame and a nested frame; touch and pinch;
  unknown actions); the one-time reload in Chrome with files replaced and the browser only
  restarted (the new code runs; a version that still differs reloads once and never again).
  Live check on dev not done in Firefox: its site access to the app's page needs a person's click,
  which a test browser does not give (the extension never links there); Firefox is covered by the
  harness runs.
- Tested (0.14.0): node suites; page tests for the bar (Take over and Hand back by a real click at
  1280 and 390 px, clicks passing through the bar, button height, a busy page) and the popup (both
  buttons, the plain-words lines, 44 px buttons at 390 px). On the sidekick in Chrome and Firefox:
  blocked sites (open, a redirect with wait_for, read, tabs, a blocked frame in a read and a
  screenshot, a link opening a new tab there, a string instead of a list meaning none); Take over
  on the bar on a page a frame fills; busy pages (the agent's click does not take over; the person's
  click 1 s after the agent's move reached the page, while it was still busy, does). In Chrome: the
  popup's Take over with no agent tab and during typing (stopped after 96 to 108 of 240 characters).
  Not run: the popup in Firefox (its test driver cannot open extension pages; the popup's code is
  the same in both and is covered by the page test), and a busy frame in Firefox (no frame watch). Also not run live:
  an off-list or blocked frame under the bar, and a control under the bar at both edges (no live
  way was found to aim an input through the bar into such a frame; covered by unit tests of the
  check order and a page test of the refusal's wording). Run: a same-site frame's small buttons
  under the bar (clicked, no take-over).
