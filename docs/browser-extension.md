---
status: spec
summary: Browser Extension builds, linking and app sites, icons, renaming, and submitting to the Chrome and Firefox stores
covers: web/browser-extension/core.js, web/browser-extension/probe.browser.test.mjs, web/browser-extension/driver-*.js, web/browser-extension/page.js, web/browser-extension/probe.js, web/browser-extension/settle.js, web/browser-extension/dialogs.js, web/browser-extension/guard.js, web/browser-extension/builds.js, web/browser-extension/build.mjs, web/browser-extension/install.*, web/browser-extension/manifest.*.json, web/browser-extension/updates.json, web/browser-extension/privacy.html
---

# Browser Extension

One shared core (`web/browser-extension/core.js`) with a page driver per browser: `driver-cdp.js`
(Chrome debugger) and `driver-dom.js` + `page.js` (Firefox scripts). `builds.js` lists each
download's files; the install page and `build.mjs` pack the same bytes.

## Clicks and action results (0.8.0)

- `probe.js` runs in the extension's own script world of each agent tab (Chrome: the overlay world;
  Firefox: the content-script world), so page scripts cannot fake its answers. It runs only where the
  overlay may (`showsOverlay`: an agent tab on http(s), off the app's and private hosts).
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
- Known limits (planned with A4): a control inside a child frame in Chrome is still aimed at its box
  centre (its own world is not reached yet); in Firefox a control in a same-origin frame is hit-tested
  inside its own document only, so something in the top page drawn over the frame is not noticed; a
  padded tab with an icon beside its link is clicked on its padding (reported as no visible change).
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
- Known limits: in Firefox a dialog the page opens while loading, before `dialogs.js` runs, stays real;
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
  `Runtime.evaluate` only (no new debugger command) and lets go of them after each read. A list of
  options (`listbox`) lists its options as well.
- While a modal dialog is open, a read lists only the dialog and ends with a line saying the rest of
  the page is hidden behind it until it closes (`modal()` in `probe.js`). A `<dialog>` opened with
  `showModal()` counts as is. An `aria-modal=true` element counts only when it is really on top:
  shown (opacity included), at least partly in the window, and the topmost element at the centre of
  its visible part inside it, so a closed dialog kept transparent, off-screen or click-through hides
  nothing; of several, the one on top. For such a dialog, positioned elements outside it that lie on
  top of it (an option list or date picker added to the end of the page) are read with it. Frames
  are read whole.
- Known limit: in Firefox the take-over overlay reaches a new page only once it has loaded, so a
  take-over the person starts while the page is still loading is seen only after that (Chrome sees
  it at once). Planned first for the next release (registering the overlay at document start).

## App sites

`content_scripts.matches` in both manifests lists the WebAgent sites a build can link to:
`dev.webagent.live` and `webagent.live`. A browser is linked to one at a time; linking to the other
asks first. The agent never acts on any of them, linked or not (`APP_HOSTS` in `core.js`).
A site works only once it runs a release with the extension's API and pages.

Adding a site changes the manifests (and `host_permissions` in Chrome). Chrome then normally turns the
extension off until the person accepts the new permission, and each person links again there.

## Renaming

The packed name is the brand's name ([docs/branding.md](branding.md)); `builds.js` puts it in place of
every `WebAgent` in the packed files, so the sources keep that word as a placeholder. The icons are
`brand/extension-icon-16/32/48/128.png`, exported from `extension-icon.svg`. The install and privacy pages take the
name from there too. The store listings are edited separately. Each change needs a new version and a store review.

Never change `browser_specific_settings.gecko.id`: Firefox would treat it as another extension.
It is a random ID, so it survives a rename or a new domain. Chrome assigns its own permanent ID.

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
