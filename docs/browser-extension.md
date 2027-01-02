---
status: spec
summary: Browser Extension builds, linking and app sites, icons, renaming, and submitting to the Chrome and Firefox stores
covers: crates/modules/browser/src/own.rs, web/browser-extension/core.js, web/browser-extension/guard.js, web/browser-extension/builds.js, web/browser-extension/build.mjs, web/browser-extension/install.*, web/browser-extension/manifest.*.json, web/browser-extension/updates.json, web/browser-extension/privacy.html
---

# Browser Extension

One shared core (`web/browser-extension/core.js`) with a page driver per browser: `driver-cdp.js`
(Chrome debugger) and `driver-dom.js` + `page.js` (Firefox scripts). `builds.js` lists each
download's files; the install page and `build.mjs` pack the same bytes.

Each action's behaviour is in [browser-extension-actions.md](browser-extension-actions.md) (clicks, results, new tabs, dialogs, reads; 0.8.0 to 0.10.0) and [browser-extension-takeover.md](browser-extension-takeover.md) (take-over, failed loads, wait_for, hover, wheel, covers, and whether a refused action started; 0.11.0 and later); page testing (`browser_test`, 0.18.1) is in [browser-extension-testing.md](browser-extension-testing.md).

## App sites

`content_scripts.matches` in both manifests lists the WebAgent sites a build can link to:
`dev.webagent.live` and `webagent.live`. A browser is linked to one at a time; linking to the other
asks first. The agent never acts on any of them, linked or not (`APP_HOSTS` in `core.js`), except to look at its own draft in the
linked one ([browser-extension-draft.md](browser-extension-draft.md)).
A site works only once it runs a release with the extension's API and pages.

Adding a site changes the manifests (and `host_permissions` in Chrome). Chrome then normally turns the
extension off until the person accepts the new permission, and each person links again there.

Firefox asks for data consent by itself. What the extension always sends is `required` in the manifest (`websiteContent`,
`browsingActivity`); a login the person saves (`authenticationInfo`, since 0.22.0) is `optional`, so an update turns nothing
off and Firefox asks at the first Save (`docs/browser-extension-takeover.md` "Saving a sign-in").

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
`read`, `scroll`, `close` (and `screenshot` during a draft check) and browser_input `click`, `type`, `press` with `ref`, `tab`, `clear`, `submit`; it needs
0.10.0 (`own::SHARED_MIN`): the queued call is marked `shared` and `rules::offered_to` gives it only to an
extension that new, also after `forget` returns it to the queue, so an older linked browser never takes it. Everything else is refused before it is queued, with the reason; nothing falls back to
the server browser, except that under My browser, then server a run goes on there once this browser is gone ([browser-page-away.md](browser-page-away.md)). A switch away from the own browser withdraws an action the extension has not taken yet (under
the same gate as `ack`); one it took reports its result. Since broker task `browser-extension-removal` this is the
only way an agent reaches the extension: the Browser Extension ability and its `browser_extension_status` and
`browser_extension_action` tools are gone (see docs/roadmap/browser-control-merge.md, part 2b). Linked devices,
consents, the install page and the Manage account page did not depend on the ability and are unchanged.

## Failures, lost answers and tabs that are gone (0.21.0)

- **Cause**: a failed action names it in one fixed word beside its text (`failure` in `core.js`; `kind` in `/result`). The server takes only the words
  of `own::trouble` and gives them as `error_kind`, so the issue list tells failures apart without text of a website. An older extension gives
  `extension_unknown`. `extension_taken_over` and `extension_not_agreed` are the person's choice and count as no fault.
- **Lost answers** (`told` in `core.js`): while the app can't be reached, or fails for a moment as in a short lock of its database, the extension says again
  that it took an action (5 times in about 5 seconds) and how it ended (7 times in about 40 seconds, 15 seconds for each answer). The server accepts the same browser twice (`ack`), and a result counts
  once. No action is done again for it: without the server's yes it is not begun, and the app hears so. An outcome over 200 KB is told as `extension_too_large`.
- **A tab that is gone**: the person closed it, the page closed itself, the person took it out of the agent's tabs, or its draft check ended (`goneText` in `guard.js`).
  A call for it is refused with that reason. So is a call without `tab` when the tab the agent last worked in is gone: before 0.21.0 it silently went on in another of its
  tabs, on a page the agent had not meant. When the agent closed its tab itself, its newest other tab is next. The extension closes no tab to make room.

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
| `declarativeNetRequestWithHostAccess` | Keeps the person's own sign-in out of the tab in which an agent looks at its unreleased page of the app. |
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

The server decides the `blocked_hosts` fallback by the version of the browser that polls (`offer`,
`rules::offered_blocked_hosts`, since broker task `browser-blocked-offer`): 0.14.0 or newer gets only the app's hosts
in `blocked_hosts` plus `blocked_sites`; older ones, or one with no version, get the blocked sites merged into
`blocked_hosts`, which blocks parents too. The server's own refusal of a parent before queueing applies only while the
person has no browser at 0.14.0 or newer online.

## Any website (0.16.0)

For an agent whose owner turned Unrestricted on, a call's `sites` starts with `*` (`ANY_SITE` in guard.js): every public website but the
blocked ones, the app's own and private addresses. Consent, on an agent of somebody else, is still given to each website by name. In frames `*` never
makes two websites the same one. A page only `*` opens is offered to 0.16.0 or newer (`rules::ANY_SITE_MIN`); with an older one online the
agent is told to ask the person to update. See [browser-sites.md](browser-sites.md).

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
