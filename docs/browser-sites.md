---
status: living
summary: Which websites an agent's browser opens, in every browser it can work in - the Unrestricted, Allowed sites and Blocked sites settings, what is always closed, what visitors get, how the Browser page keeps the person to the same sites, and where each check runs
covers: web/pages/agent/browser/sites.js, crates/modules/browser/relay/src/sites.rs, crates/modules/browser/src/grants.rs, abilities/Web/browser_control/browser_control.json
---

# Which websites an agent's browser opens

The rules are Browser Control's settings on the agent. They hold for whichever browser the agent works in: the server
browser, the person's own browser with the extension, and the Browser page inside the app ([browser-page.md](browser-page.md)).

## The settings

| Setting | Key | Means |
| --- | --- | --- |
| Browser | `browser` | The browser the agent works in. **Server** is a private browser on the server. **Own** is the browser of the person in the chat, through the extension; automations, outside agents and visitors never use it, and signing in, `browser_test` and `browser_record` do not work there. **My browser, then server** is Own until that browser is closed or out of reach: then the agent goes on in the server browser for the rest of that turn ([browser-page-away.md](browser-page-away.md)). **Both** (server or own): a chat has no browser until the agent or the person picks one in Chat options. **Browser page** works while the person has the app, or its chat on a website, open, for the same people as Own and for visitors when sites are listed ([browser-visitors.md](browser-visitors.md)); it reads, clicks and types only. **Browser page, then server** is the same until the person closes the app: then the agent goes on in the server browser for the rest of that turn, never for a visitor ([browser-page-away.md](browser-page-away.md)). |
| Sign in to this app | `sign_in_app` | The server browser opens this app signed in as the person chatting, with only their permissions. It also needs `config/browser/browser-pages.json` to allow it, the app's address among the allowed sites, and an agent of the person's own or the app's. Settings, Administrator, Builds and Host Admin pages stay closed. |
| Unrestricted | `unrestricted` | Off by default. On: any public website opens. Allowed sites is then hidden in the settings, except with Browser page, where visitors still keep to it; what it holds is kept. |
| Allowed sites | `allow_sites` | Hosts separated by commas or new lines, in any letters: `bücher.example` is kept as `xn--bcher-kva.example`, the form addresses have. Each covers its subdomains. The settings page has one row for each website and saves its host without `www.`, so `https://www.example.com` is saved as `example.com`, so that page can't save only the `www` host. A site added with `save_site` or the Allow site panel is kept as it was asked for: `www.example.com` added there does not open `example.com`. An empty list opens nothing, the app itself included. |
| Helper addresses | `helper_sites` | Only with Browser page: addresses that supply files to the listed sites when a visitor browses; never opened as a page. Exactly the name written, or `*.name` for its subdomains too. |
| Blocked sites | `block_sites` | Written the same way, also one row for each website and without `www.`. Never opens, whatever else is allowed. |

A setting's `hidden_when: { "other_key": value }` in an ability's file hides its row while the other setting has that value (or one of a list of values)
(`buildManifestSettings` in `web/pages/agent/abilities/administrator.js`). It works for every ability.

## What stays closed when Unrestricted is on

- Blocked sites.
- The app's own address, with what it belongs to and its subdomains. In the server browser it opens when it is listed by name, so an
  agent still asks for it with `request_site`. The other two browsers open it only
  while an administrator's agent checks its own unreleased page edits ([live-preview.md](live-preview.md)).
- Private and internal addresses, checked as before in each browser.
- Everything but the listed sites, for a visitor without an account.

## How it travels

The server puts the entry `*` (`ANY_SITE` in `crates/modules/browser/src/lib.rs`) first in the list of allowed hosts when the setting is on and the
person is no visitor (`any_site` in `crates/modules/browser/host/browser.rs`). Every check knows it: the server's, the worker's (`site_open`), the
extension's (`siteAllowed`) and the page's (`siteProblem`). Nobody can type it: a `*` in Allowed sites is dropped. A blocked list never holds it.

- **Saved for a while.** Sites a person allowed through `request_site` are kept in their own store (`grants.rs`), for one chat or all their chats with the
  agent, for at most 24 hours. They count in the server browser and on the Browser page, not in the person's own browser.
- **An agent of somebody else.** The person still agrees to each website by its own name, never to "every website".
- **An older extension.** `*` needs extension 0.16.0. A page that opens only because any site is allowed goes to no older one: the agent
  is told to ask the person to update it. Sites listed by name go on working there.
- **What the agent hears.** `browser_status` and `browser_read` `allowed_sites` say `unrestricted: true`; `allowed` then holds the sites listed by name.
  `request_site` and `save_site` answer `allowed`.

## The person on the Browser page

This is for people with an account; for visitors the server checks every address, files included ([browser-visitors.md](browser-visitors.md)).
The same sites hold for the person's own browsing there, blocked ones included.

| The agent | The address bar | New tab (+) |
| --- | --- | --- |
| Unrestricted | A field for an address or a search | An empty tab |
| Several allowed sites | The address; pressing it lists the sites | The same list |
| One allowed site | The address, as text | Opens that site |
| None | A message that none have been allowed yet | Off |

The list holds the saved sites and those the person allowed for this chat or for all their chats with the agent; a blocked one is left out.

- A link, redirect, form or script that leads the page elsewhere is stopped before it is sent, the page stays, and a message names the website. A
  new tab such a link opened closes again. In a tab of a chat, the sites that chat's agent was last allowed count too.
- The page's own files load from anywhere. A part of a page (a frame) may come from another website, but not from a blocked one.
- A tab kept from last time at a website that is no longer allowed does not open; the page says why.
- A page that is already open stays when the rules change; its next visit is judged by the new ones.

`POST /api/v3/browser/page/rules` with `{session}` answers `{unrestricted, sites, blocked, sign_ins}`; `sign_ins` says whether the page may offer to save a sign-in ([browser-sign-ins.md](browser-sign-ins.md)). The page reads it before anything opens, and again when the
person comes back to the page (from the settings, for example) or to the window, goes to another chat, or answers a request for a site. When it cannot be read at the start the browser does
not start, and Try again reads it anew.

**What the server checks.** The relay refuses a visit to a website that is not allowed (`not_allowed`), read from the settings each time. It knows a visit by the mark the engine
puts on the opening of a page (the `upgrade-insecure-requests` header), and takes the page's word for whether that is a frame and which chats count. Somebody who
changes the page on their own device can leave the mark out, so this keeps people on course; it is not a wall against its own user. The app's own address
and private addresses are refused for every request, marked or not; the one exception is the app during a draft check, view-only.
