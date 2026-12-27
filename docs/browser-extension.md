---
status: spec
summary: Browser Extension builds, linking and app sites, icons, renaming in one line, and submitting to the Chrome and Firefox stores
covers: web/browser-extension/core.js, web/browser-extension/probe.browser.test.mjs, web/browser-extension/driver-*.js, web/browser-extension/page.js, web/browser-extension/probe.js, web/browser-extension/settle.js, web/browser-extension/builds.js, web/browser-extension/build.mjs, web/browser-extension/install.*, web/browser-extension/manifest.*.json, web/browser-extension/updates.json, web/browser-extension/privacy.html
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

## App sites

`content_scripts.matches` in both manifests lists the WebAgent sites a build can link to:
`dev.webagent.live` and `webagent.live`. A browser is linked to one at a time; linking to the other
asks first. The agent never acts on any of them, linked or not (`APP_HOSTS` in `core.js`).
A site works only once it runs a release with the extension's API and pages.

Adding a site changes the manifests (and `host_permissions` in Chrome). Chrome then normally turns the
extension off until the person accepts the new permission, and each person links again there.

## Renaming

The packed name is `NAME` in `builds.js`; every `WebAgent` in the packed files becomes it. The
install page, the privacy page and the store listings are edited separately. The icon is `icon.svg`,
exported to `icon-16/32/48/128.png`. Each change needs a new version and a store review.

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
