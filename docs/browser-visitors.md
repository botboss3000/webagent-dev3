---
status: living
summary: The browser inside the app for visitors, people without an account - when an agent gives it to them, the addresses the server lets them reach, helper addresses and how the owner finds them, sites an editor allows in a chat, their limits, and what is kept on their device
covers: crates/modules/browser/src/visitors.rs, crates/modules/browser/relay/src/visitors.rs, crates/modules/browser/relay/src/limiter.rs, web/pages/agent/browser/visitor.js, web/pages/agent/browser/needs.js, web/pages/agent/browser/needs-rules.js, web/pages/agent/abilities/browser-needs.js, config/browser/browser-limits.json
---

# The browser for visitors

A visitor is somebody without an account: a guest in the app or in the chat on a website. They can have the browser that runs in
their own tab ([browser-page.md](browser-page.md)), with the same card, opened browser, Point and Chat options row. What differs is who
decides where they go: for somebody with an account the page keeps to the agent's sites, for a visitor the **server** checks every address,
because an open relay would let anybody load anything through the app's address.

## When a visitor has it

All of these, read again at every request:

- the agent's Browser setting is **Browser page** or **Browser page, then server** (the second part is never for them);
- the Visitor level has Browser Control (its tools are Off for visitors until the owner turns them on; without them the visitor can still
  browse by hand);
- at least one usable site is listed under Allowed sites.

Without one of them there is no card, row, button, work or route. **Unrestricted never counts.** Browser Control's page shows Allowed sites
also beside Unrestricted when the browser is Browser page, and its row **Visitors and helper addresses** says when visitors have no browser because
nothing is listed. With another Browser setting nothing changed for visitors.

## What a visitor reaches

The relay asks `visitors::may_ask` (`crates/modules/browser/relay/src/visitors.rs`, rules in `crates/modules/browser/src/visitors.rs`) about each request: pages, their
files, frames, every step of a redirect (the browser asks for each one itself) and live connections, when the ticket is given and again when it is used.

| Kind | Setting | May be |
| --- | --- | --- |
| Site | `allow_sites` | opened as a page, and asked for files; subdomains included |
| Helper address | `helper_sites` | asked for files, frames and live connections only. Exactly the name written; `*.cdn.example` adds its subdomains |

Blocked sites, the app's own addresses and private addresses stay closed also when they are listed, and a listed name that leads to a private address
is refused when it is connected to. Helper addresses are never shown to the visitor or offered in the address bar.

A site or the ability that is taken away is gone at the next request. A live connection that is open is checked again every 15 seconds and
then ends, and none lasts longer than 30 minutes. A website that the owner takes off the chat widget's list ends its visitors' requests at once and their
open live connections by then. An answer that is already coming in finishes, which takes at most 60 seconds.

**What the server cannot tell.** That a request opens a page is known by marks of the browser: `upgrade-insecure-requests`, `sec-fetch-dest: document`
or the way a browser asks for a page in `accept`. Somebody who changes the page on their own device can leave these out or call the visit a frame, and so read a
helper address as a page. They still reach only the names on the two lists, which is why a wide shared address deserves the warning below.

## Finding helper addresses

**Visitors and helper addresses → Check** opens the site once in a browser of its own on the owner's page, without the owner's cookies, and lists the other addresses it asked
for that visitors don't reach. A site that was just added and saved is checked by itself. Nothing is added before the owner presses **Add**, and then
it waits for Save like every setting. An address where anybody can put files (a public code host or storage, for example) is not ticked and has a warning. **Check again** does the same later.
Nothing is collected while a visitor browses. Only the site's first page is opened, so other pages may need more.

## A site an editor allows in a chat

The agent may ask with `request_site` where the owner turned that on.

- Only somebody who may edit the agent sees the question and can answer it. In a chat of a visitor and staff that is the staff member whose message is being
  answered; the visitor is shown nothing. When a visitor's own message is answered, the tool says that the owner must add the site.
- **This conversation** then counts for the visitor in that chat only. The relay reads the approval from the chat of its owner, for the chats the
  visitor's page names, after checking that the visitor is in the chat and that whoever allowed the site may still edit the agent. An approval for
  "all my conversations" is the editor's own and gives a visitor nothing.
- No helper addresses come with it: a site allowed this way loads files only from itself and the lists. An agent without a listed site stays closed.

## Limits

`visitors` in `config/browser/browser-limits.json`, read live, tighter than those of people with an account:

| Counted together | Holds |
| --- | --- |
| `each` one visitor | the same six values as `page` |
| `address` all visitors from one client address | requests a second, live connections, megabytes a day |
| `agent` all visitors of one agent | the same |
| `all` every visitor | the same |
| `owner_megabytes_per_day` the visitors of all agents of one owner | megabytes a day |

Every request counts in all of them, headers included, so a new guest account starts none of the shared ones afresh. Refused addresses use up the pace too. Fixed in the code: at
once 24 requests of one visitor, 48 of an address, 64 with an agent, 96 with one owner's agents and 192 of all visitors, and 6 waiting windows a visitor (192 with one owner's agents); one owner's visitors have at most half of the live connections. The owner pays as they do for a guest's messages ([person-limits.md](person-limits.md), "Who pays for a guest").
The counts are in memory: a restart starts them again.

**A request whose client address is unknown counts everywhere but under `address`.** That is so for every visitor of an installation whose edge does not add
the address proof ([roadmap/guest-limits-followups.md](roadmap/guest-limits-followups.md)). Somebody who makes many guest accounts can then use up the places or the day of all visitors; people with
accounts keep theirs.

## On the visitor's device

Cookies, website data and tabs are kept encrypted like everybody's, under the name `visitor:<id>` (`visitor.js`). They are deleted as soon as somebody else, or nobody, uses
the chat in that web browser, in every open window: after signing in, when the guest's sign-in has ended, or when the browser is taken away. A visitor who makes
an account out of their guest account starts with an empty browser too. Risky presses are confirmed by the visitor on their own screen, as for everybody.

## Tests

`src/runtime_tests/browser_visitors_tests.rs` (refusals through the app's routes), `a_websites_visitor_browses_only_what_the_owner_listed` in `src/api/embed.rs`, the tests in
`crates/modules/browser/src/visitors.rs` and `relay/src/limiter.rs`, `needs-rules.test.mjs`, `browser-needs.browser.test.mjs`, and the visitors in `web/embed/embed-browser.browser.test.mjs`.
