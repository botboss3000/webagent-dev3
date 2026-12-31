---
status: living
summary: The Browser page of an agent, a browser that runs in the person's own tab; what the server passes on, its limits, what is kept on the device, and how to update the engine
covers: web/pages/agent/browser/*, crates/modules/browser/relay/src/*, web/vendor/tinybrowser/README.md
---

# The Browser page of an agent

Agents → an agent → Browser (next to Artifacts) is a browser that runs inside the person's own browser tab. No
extension is needed, and no browser runs on the server for it. The engine is
[tinybrowser](https://www.npmjs.com/package/@tinybrowser/wasm) (WebAssembly, MIT licence).

Everybody who has Browser Control with the agent sees the page. Visitors do not. At present only the person uses
this browser, and the page says so: the agent's Browser Control tools work in the server browser or the person's own Chrome or Firefox
([roadmap/browser-control-merge.md](roadmap/browser-control-merge.md)). **Planned:** letting the agent work in it.

## Who does what

| Part | Where |
| --- | --- |
| Reading pages, their scripts, layout, painting, cookies, redirects, unpacking | The person's device: `worker.js`, a worker, so a heavy website does not freeze the app |
| Address bar, tabs, picture, files, messages, mouse, touch and keyboard | `view.js` on the page |
| Starting, watching and ending the worker | `client.js` |
| Asking a website for its files | The server: a web page may not read other websites, so each request goes through `crates/modules/browser/relay` |

The relay passes answers on unread and as the website packed them. It keeps nothing and does not log addresses.
The server does see the traffic pass by, with its cookies and form contents, as it does for the server browser.

## Routes

All are under `/api/v3`.

| Route | Does |
| --- | --- |
| `POST /browser/page/hop` | One request to a website. Both ways: a 4-byte length (big-endian), a JSON description, then the body. A failure is one word in `error`: `blocked`, `dns`, `connect`, `tls`, `timeout` or `limit`. |
| `POST /browser/page/socket` | Takes the address of a website's live connection (WebSocket) and gives a ticket for one use within 15 seconds. |
| `GET /browser/page/socket?ticket=` | The live connection. After both handshakes the bytes only pass through. |
| `GET /browser/page/engine/{name}` | The engine's WebAssembly files and fonts. |

Every `hop` and every ticket names the agent in `x-browser-agent`, and the access is read again each time: a signed-in
person (not a visitor, an outside agent or another credential) who may use the agent and has Browser Control there.
Both `POST` routes need the request token; the live connection needs the app's own `Origin` and the ticket's person.
A connection that is already open is not checked again; it ends with the page, or after 10 minutes without traffic.

## What can be reached

- `http` on port 80 and `https` on port 443, at public IPv4 addresses. A name is looked up for the connection itself,
  and one private address among the answers refuses it, so a name cannot pass a check and then lead elsewhere.
- Never the app's own addresses.
- The relay follows no redirect: the browser asks again, and the new address is checked like the first.
- At most 4 MB sent and 24 MB received per request, 20 seconds to the first part and 60 seconds in all.

## Limits

`page` in `config/browser/browser-limits.json` (read live) holds, for one person: requests at once and per second, the
same for each website, live connections, and megabytes a day. A little over the pace waits up to 8 seconds, further over
is refused, so a heavy page loads slower and no website sees a flood from the server's address. Fixed in the code: 48
requests at once for one person and 384 for everybody, 256 live connections for everybody. The page itself sends at most
24 at once and lets the rest wait their turn. The counts are kept in memory, so a restart starts them afresh.

These requests have their own count per client address, ten times the API's, so opening a website does not use up what
the rest of the app needs (`address_lane` in `crates/modules/access/app/src/request_limits.rs`).

## Which name websites get

The browser gives its real name. When a website does not open under it (it answers 401, 403 or 406, or
stays empty), the browser tries once more as Chrome and remembers that for the website. It does not try again after "too many requests" or
a robot check: another name must not be a way around those.

Words typed in the address bar go to Brave Search, which answers the browser under its real name; some other search sites
ask for a robot check first.

## While the page is not open

The browser goes on while the person is in the chat or on another page of the app, and is there again on return. One
runs at a time: opening the page of another agent closes the first and keeps its cookies. When the tab is hidden or the
phone is locked, the device may slow it down or stop it; it goes on, or starts again, when the person returns.
A website that blocks the worker for 20 seconds is ended and the browser starts again, as it does when the engine breaks.

## What is kept, and where

Cookies and website data are kept only on the device, encrypted, separately for each person and agent (`store.js`,
IndexedDB `agent-browser`). The key is one the browser does not let scripts read out. They stay after signing out, and
only the same person sees them again; **Clear browsing data** on the page deletes them. A private window keeps
nothing. Downloaded files wait in the worker, at most 20 and 100 MB, until the person saves them or the browser ends.

## Page policy

Only `web/pages/agent/browser/worker.js` may start WebAssembly: it has its own Content Security Policy
(`content_policy` in `crates/modules/webapp/src/pages.rs`), which lets it reach nothing but the app. All other files
keep the app's policy. Texts from websites (titles, file names, questions) are only ever shown as text.

## The engine's files

The JavaScript half is in `web/vendor/tinybrowser/`. The WebAssembly files and fonts are too large for the source tree:
the server fetches the pinned version once, from the public npm copy at `cdn.jsdelivr.net`, checks each file's size and
SHA-256, and keeps it packed in `browser-engine/` in the state folder. When that site cannot be reached and there is no
kept copy, the page says that the server could not get the browser and offers Try again; the rest of the app is not
affected. To change the version, follow `web/vendor/tinybrowser/README.md`: both halves change in one release.

## Known limits

Websites that need video, sound, WebGL or other features the engine lacks do not work, or only partly. Bank and shop
sites with robot checks may refuse it.

## Tests

`web/pages/agent/browser/relay.test.mjs` (the way out), `browser.browser.test.mjs` (the page at desktop and phone size
with a stand-in worker), and the tests in `crates/modules/browser/relay/src`.
