---
status: spec
summary: Browser Extension builds, linking and app sites, icons, renaming in one line, and submitting to the Chrome and Firefox stores
covers: web/browser-extension/core.js, web/browser-extension/driver-*.js, web/browser-extension/page.js, web/browser-extension/builds.js, web/browser-extension/build.mjs, web/browser-extension/install.*, web/browser-extension/manifest.*.json, web/browser-extension/updates.json, web/browser-extension/privacy.html
---

# Browser Extension

One shared core (`web/browser-extension/core.js`) with a page driver per browser: `driver-cdp.js`
(Chrome debugger) and `driver-dom.js` + `page.js` (Firefox scripts). `builds.js` lists each
download's files; the install page and `build.mjs` pack the same bytes.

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
