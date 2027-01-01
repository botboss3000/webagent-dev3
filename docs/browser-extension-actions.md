---
status: spec
summary: Browser Extension actions: clicks and their results, new tabs, page dialogs, reads while loading, unmarked controls and modals, describe and bound input
covers: web/browser-extension/driver-*.js, web/browser-extension/page.js, web/browser-extension/probe.js, web/browser-extension/settle.js, web/browser-extension/dialogs.js, web/browser-extension/describe.js, web/browser-extension/guard.js, web/browser-extension/core.js, web/browser-extension/read.test.mjs, web/browser-extension/probe.browser.test.mjs, web/browser-extension/describe.test.mjs, web/browser-extension/describe.browser.test.mjs, web/browser-extension/driver.test.mjs
---

# Browser Extension actions

How the extension carries out the agent's actions. Overview, linking and versions: [browser-extension.md](browser-extension.md).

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
  this ([take-over and safety checks](browser-extension-takeover.md)).

## Describe and bound input (0.17.0)

The extension's half of the check before pay, send, delete and account-access inputs. The server's half
(its rules, the card, when it holds an input) is separate and not described here.

- `describe {target, nonce}` reports what an input would hit, never what anyone wrote. The target is `{ref}`
  from the latest read, a window point `{x, y}` or `{focused: true}`. `{dialog: true}` is refused: the extension
  answers page dialogs itself (0.9.0), so none is ever open.
- The element described is the one the input really activates (describe.js `activator`): the control filling
  a wrapper when the aim chose it (probe.js; a ref is aimed before it is described), else the nearest control
  around the target (button, link, summary, field, a control role), and a label's own control. A span inside a
  submit button is described, checked and guarded as that button; a clickable card holding a link, clicked on
  the card, is the card.
- The answer:
  - `armable`, `covered` (the aim found something over the control), `cross_origin_frame`;
  - `frame_origin`, `url` (origin and path only), `editable`, `search_field`, `select`;
  - `tag`, `role`, `type`, `name` (up to 120 characters), `text` (200), `name_raw_differs` (the label hides
    invisible or look-alike characters), `icon_only`, `script` (the sorted Unicode script names present);
  - `submits` (what a click does; for a text field, what its Enter does), `enter_submits` (whether Enter in this
    field submits its form: with an enabled default button from text-like, date and time fields, checkboxes,
    radios and ranges; without one only from the form's single text-like field, a password counting as one;
    never through a disabled button or fieldset; one rule, describe.js `enterSubmit`, for describe, the guard
    and Firefox's Enter; checked against real Chrome for every field type, image buttons and buttons outside the
    form with `form=` included, with Firefox's page.js run inside Chrome; real Firefox ran page.js (not the
    installed add-on) on ten of these cases on 12-31, with the same events), `submit_name` (when `enter_submits`:
    the label of the form's default button, whose own `formaction` and `formmethod` are then the form's
    address and method, as is `search_field`; "" else),
    `form` (`action_host`, `action_path`, `method`, `field_types`: types and autocomplete values only),
    `link` (host and path), `nearby` (300: the nearest dialog, form part, row or section holding more than the
    target's own text);
  - `digest` and `digest_nearby`: SHA-256 of the nonce and the canonical JSON (keys sorted, no spaces, NFC text,
    whitespace collapsed, the same limits) of the tab, the tab's and the frame's full addresses, the link and
    form action with query and fragment, the method, field types, `submits`, `enter_submits`, `submit_name`, tag, role, type, name and text, and
    for `digest_nearby` the nearby text too. Full addresses go only into the digests.
  - Never in `name`, `text`, `nearby` or a digest: field values and what is written in an editable area, a
    text area or a text box, also when reached through a label or `aria-labelledby` (describe.js
    `shownText`). An editable area's name comes from its label, `aria-label` or title. Text is joined as the
    page shows it: inline pieces stay one word ("De<b>lete</b>" is "Delete"), boxes and line breaks are spaced.
- An input that carries `expect {digest, nonce, tab, kind, with_nearby}` (click, touch, press and type; `kind` is
  the action's name) is bound: right before it, and for type and press before the focus too, the target is
  described again with the same nonce. It must be the same element (held by nonce in the extension's own script
  world, nothing written into the page) with the same digest, or nothing is sent. Without `expect` the input
  is not checked; Enter in Firefox follows the `enter_submits` rule either way, as Chrome does. The binding is let go of on every way out of the action.
- Chrome: then the input guard (guard.js `inputGuard`) is armed in the element's own frame. It runs in the overlay
  world of every frame the overlay reaches, from the start of each document, so its capture listeners come before
  the page's own scripts. It judges each event of the input by when it happened, against the 2-second window the
  driver opens before every event it sends (an event late from a busy page is judged by its own window, also
  after it closed):
  - pointer, mouse, touch and click: on the element, its labels or (a label) its control; the browser's own
    click on the form's default button during the agent's Enter, and on a radio of the group during an arrow key;
  - keys: the element or the focused element, and a key's own keyup or keypress wherever focus went (Tab);
  - submit: the element's own form; change and input follow from the rest (a field left behind fires change)
    and are not judged by where they land;
  - the element's plain digest (without nearby) again at the first press, the first key, every click, and a
    submit no earlier event of the input checked (a click handler that renames its button to "Sending…" still
    submits), and where a submit goes (form address, method, field types) at every submit: a link whose
    address changes on hover is refused.
  Any other event is cancelled before the page sees it, with every later event of the input. A release, touch end
  or key up is always sent once its press went, so nothing stays held down, and the guard cancels it when it was
  refused. A trusted event outside every window is the person's own, never cancelled, and stops the input as a
  take-over does. An input's window closes when it ends in any way, also when the next one replaces it, so the
  person's next click or key, and an input without `expect`, are never judged by it; after a take-over it
  opens again only for the release still sent. Since 0.17.1 the driver also closes the page's guard whenever
  it drops a binding (a take-over, a lost guard, a second bind of the same action), right after any release it
  still sends, so no window stays open behind it.
- Firefox: page.js checks and sends in one task, so no other script runs between the check and the events.
  The full digest is checked before the input's first event; later chunks of typing need the same element,
  and a submitting Enter also the same plain digest (a character counter nearby may change while typing).
  The page's own handlers of those events do run in between, so since 0.17.1 the same element and plain digest
  are checked again right before the activating step: before `click()` in a click or tap, and after a key's
  keydown before its effect. A key whose keydown moved the focus away activates nothing. Enter in a field
  submits only where `enter_submits` says. Since 0.18.0 it clicks the form's default button, as Chrome does: the
  button's click handlers run, a cancelled click submits nothing, and the form goes out once with that button as
  submitter (its `formaction` counts); a form without one is submitted itself. Enter on a submit, image, reset or
  button input clicks it. Enter on a colour or file field does nothing (Chrome opens a picker the agent cannot use).
- Since 0.18.0 the checks read the page through the browser's own methods, so a form field or image whose name
  shadows one (`getRootNode`, `querySelectorAll`, `requestSubmit`) changes nothing, and an error inside the check
  refuses the event (Chrome's guard) or the input (`changed`, Firefox), never lets it through; the person's own
  events are never judged by it.
- The answer is `answer: "done"` in the result, or an error starting `changed:` or `not_armed:` with
  `answer` set and `started` as for any refusal (true when the press already went). `changed`: describe and
  decide again. `changed` with `pressed: true`: the press reached the control and the page changed
  under it (a menu that opens on press and covers the page), so the release (Chrome) or the activation
  (Firefox) was refused; read the page. `not_armed`: the input cannot be guarded (a frame of another process, a target in a closed shadow
  root, a page without the extension's script) and is never sent, or its guard ended partway, which the message
  says; the person does it.
- Limits: a page loaded before the extension attached registered its own window listeners first, which see an
  event before the guard cancels it (its other handlers do not); the check before the input still runs. A
  framework that replaces the node gives `changed`. The person's own input inside the agent's window is judged as
  the agent's, as for take-over. A control whose own name or text changes when it is pressed, before its click,
  is refused at the click.
- Tested (0.17.0): node suites (digest, canonical form, the guard's rules and the browser's follow-up events,
  argument checks, the real Chrome driver against a stand-in); in Chromium with the real driver
  (`describe.browser.test.mjs`, 27 checks): unchanged, swapped before the input and between press and release,
  price changed, covered, a frame of another process, a drop-down, the person clicking while armed, no `expect`,
  a page loaded before attaching, the review cases (typing then clicking, Enter and Tab, labels, a span in a
  button, a wrapper, editable areas, a link changed on hover, a busy page, a take-over between press and
  release, a card holding a link, labels split over inline tags, input after a finished bound one, Enter's
  default button, a menu that opens on press) and a whole form with every input bound; Firefox's page.js checks in a page.
