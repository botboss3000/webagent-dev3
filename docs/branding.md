---
status: living
summary: Where the product name, tagline, colours, logos and web addresses live (brand/), how to change them, the release check that stops typed names, and the rename checklist
covers: brand/**, web/shared-assets/brand/**, crates/modules/configuration/src/brand.rs
---

# Branding

The top-level folder `brand/` is the one place for the product's name, tagline, app colours and logos. The files are
named by their job, never by the brand. Its contents
end up on public pages: no secrets.

| File | What it is |
| --- | --- |
| `brand.json` | Name, short name (under a phone's Home Screen icon), tagline, web addresses, app colours |
| `logo.svg` | The browser-tab icon |
| `mark.svg` | The small mark beside the name in the sidebar; only its shape counts, it takes the text colour |
| `icon.svg`, `icon-192.png` | The installed app's icon, also on notifications and the connect page; the PNG is also `/favicon.ico` and the picture outside agents' apps get for our MCP server |
| `badge-96.png` | The small symbol Android shows in the status bar for a notification: white on transparent, only its shape counts |
| `extension-icon.svg`, `extension-icon-16/32/48/128.png` | The browser extension's icon and its exported sizes |
| `social-card.png` | The 1200 × 630 picture shown when someone shares a link |
| `typed-names.json` | Former names, and the texts allowed to keep a typed name (The release check) |
| `apply.mjs`, `render.mjs` | The step that refreshes the copies under `web/` |

## Changing it

1. Edit `brand.json`, or replace a logo file under the same name and size.
2. Run `node brand/apply.mjs`. Browsers load files from `web/`, so it writes there what they need:
   `web/shared-assets/brand/` (`brand.js` and the logos; never edit these), the web app manifest, the
   pages and classic scripts listed in `render.mjs` (`TEXT_FILES`), and the logo copies in `COPIES`.
3. Release. A change to `brand/` and `web/` needs no compile.

`web/shared-assets/brand/brand.test.mjs` fails when a copy is out of date and when a script under `web/` types the name.
Scripts import `brand` from `web/shared-assets/brand/brand.js`; a new page that must hold the name as plain text
joins `TEXT_FILES`.

## Text the server writes

Mails, notifications, passkey and authenticator labels, search and link-preview tags, the public wiki, commits agents
make and what outside agents are shown call `webagent_configuration::brand::name()`
(`crates/modules/configuration/src/brand.rs`). It reads the released `brand/brand.json` on every call, so a rename
needs no compile. Text for agents says "this app" where the name adds nothing.

Three names are settings an administrator can edit, so change them by hand: the sender name of mails
(`config/notifications/mail.json`, `from_name`) and the two page descriptions in
`config/webapp/app-settings.json`. An existing default agent keeps the name its owner sees and can edit.

## The desktop and Android app, and the bridge program

`crates/app-shell/package.py` gives installers, the window, the phone's icon label and the icons the name and
`icon.svg` from `brand/` when it builds them (`docs/desktop-app.md`), so a rename reaches people with the next
installers. The names in `tauri.conf.json` are only defaults. Windows and Linux treat an installer with a new name
as a new program: people remove the old one themselves, and their data stays because the identifier does.

The bridge program (`tools/harness-bridge/`) says "the app" in what it prints and tells models.

## Web addresses

`brand.json` holds three: `site` (the product's website), `app` (where the app runs) and `source` (its published code).

- An installation's own address is `V3_PUBLIC_ORIGIN`, the `public_origin` of `build-service.json`; `app` is used where
  that is not set (`brand::public_origin()`). Change both in a move, and restart the containers: the browser worker reads
  it once at start.
- `brand::user_agent()` names the server to websites and providers it calls, with the name and `site`. Its connections
  keep the old one until a restart.
- The browser extension gets `app` and `site` when it is packed (`docs/browser-extension.md`, Renaming).

`config/notifications/callbacks.json` (`allowed_hosts`) is a setting an administrator edits by hand.

## Production releases

`build-service/production.py` and `crates/app-shell/installer/release-macos.yml` read `brand/brand.json` for the release
title, the Android file name and the commit author.

## The release check

Preflight and finish refuse a release that types the current name, its addresses or a former name on a new line
(`release.typed_names`), and name the file and line. Lines that are already live or only moved pass, as do comments,
tests, `docs/` and `brand/`; `web/` has its own test (above). `brand/typed-names.json` lists former names and the exact
texts that must stay typed, each with its reason. In a rename, add the old name to `names` there. A name joined to
another word (`WebAgentThing`) or misspelled is not seen.

## Rename checklist

In the source, in one release:

1. Edit `brand.json` and the logo files, add the old name and address to `names` in `typed-names.json`, and run
   `node brand/apply.mjs`.
2. Update these settings, which an administrator edits by hand: `from_name` and `app_url` in
   `config/notifications/mail.json`, `allowed_hosts` in `config/notifications/callbacks.json`, and the two descriptions
   in `config/webapp/app-settings.json`.
3. Change the places under "Not connected yet".
4. Give the browser extension a new version, and build new installers.

Outside the source, only when the address changes too:

| Where | What to do |
| --- | --- |
| Domain and tunnel | Add the new address beside the old one and check it before switching `V3_PUBLIC_ORIGIN` |
| Everyone who signs in | They sign in again, turn notifications on again and allow the browser extension on the new site: tell them |
| Passkeys | They belong to the old address and stop working: make sure everyone has another way to sign in first |
| Sign-in and connection providers | Register the new return addresses |
| Mail service | Verify the new sending domain (SPF, DKIM, DMARC) |
| Paired computers, outside agents, webhooks | They store the old address: keep it answering, without redirects, until they have moved |
| Customers' websites | The chat widget's loader is embedded at the old address: keep it answering |
| Extension stores, code repository, payment provider | Change the listing, the names and the return addresses there |

Anything new outside the source that shows the name or uses the address gets a row here in the same change.

## Not connected yet

These still hold their own copy of the name or web address:

- The bridge program's `DEFAULT_URL`, its server while nothing is paired.
- The Browser Control and Browser Extension abilities and `config/browser/browser-pages.json`.

## Names that stay in a rename

- `WebAgentWidget`, `data-wa-*`: customers' websites use them.
- The `WebAgent-Session:` line in commits agents make: code reads it.
- The "You are WebAgent" seeds in the engine and models crates: markers cut from stored prompts, never sent to a model.
- The app identifier `live.webagent.app` (its data folder; phones match updates by it) and the bridge's folder and
  service names ("WebAgent Bridge"): a new one would orphan data and installed services.
- The Firefox extension ID (`docs/browser-extension.md`, Renaming) and the internal `webagent` names of
  packages, containers and settings. They are not shown to people.

A customer's own agent name, look and widget stay in that agent's settings and are not part of this folder.
