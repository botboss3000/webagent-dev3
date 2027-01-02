---
status: living
summary: The Browser page of an agent, a browser that runs in the person's own tab, for the person and the agent; how the agent works in it, who has control of a tab, how a chat in the app or on a website shows it, what the server passes on, its limits, what is kept on the device, and how to update the engine
covers: web/pages/agent/browser/*, web/chat/browser/*, web/chat/controls/browser/*, web/chat/core/pointed.js, web/embed/browser.js, crates/modules/browser/relay/src/*, crates/modules/browser/src/page.rs, web/vendor/tinybrowser/README.md
---

# The Browser page of an agent

Agents → an agent → Browser (next to Artifacts) is a browser that runs inside the person's own browser tab. No
extension is needed, and no browser runs on the server for it. The engine is
[tinybrowser](https://www.npmjs.com/package/@tinybrowser/wasm) (WebAssembly, MIT licence).

Everybody who has Browser Control with the agent sees the page, visitors only where the agent lists sites for them ([browser-visitors.md](browser-visitors.md)). The person can always use it. In a chat on
a website the same people have the browser in the chat, without the page ([In a website's chat](#in-a-websites-chat)). The
agent works in it when Browser Control's Browser setting is **Browser page** (`page`) or **Browser page, then server** ([browser-page-away.md](browser-page-away.md)); with another choice its tools drive the server browser
or the person's own Chrome or Firefox ([roadmap/browser-control-merge.md](roadmap/browser-control-merge.md)).

## Who does what

| Part | Where |
| --- | --- |
| Reading pages, their scripts, layout, painting, cookies, redirects, unpacking | The person's device: `worker.js`, a worker, so a heavy website does not freeze the app |
| Address bar, tabs, picture, files, messages, mouse, touch and keyboard | `view.js` on the page |
| Starting, watching and ending the worker | `client.js` |
| The agent's calls: fetching them, asking the person, sending results | `agent-link.js`, once for the whole app |
| Who has control of a tab | `control.js` in the worker; `overlay.js` shows it over the website, with the agent's pointer, in the colours of `look.js` |
| Pointing at something: the button, the outline and the message box | `point.js` on the page, `pointing.js` in the worker |
| Reading, pressing and typing for the agent, and its website rules | `agent.js` in the worker, with `agent-rules.js` |
| A picture of the page for the agent | `screenshot.js` in the worker |
| Where the person may go, and the address bar of an agent kept to its sites | `sites.js` |
| Which tab a link means, which one closes to make room, what is kept of them | `tabs.js` in the worker |
| The browser inside a chat: its card, the pictures of its tabs, the browser over the conversation | `web/chat/browser/`: `card.js`, `pictures.js`, `stage.js`; `picture.js` makes the pictures in the worker |
| How its requests are signed: the app's cookie, or the sign-in of the chat on a website | `door.js` for the page, `relay.js` for the worker |
| Starting and ending it in the chat on a website | `web/embed/browser.js` |
| Offering to save a sign-in | `signin.js`, `signin-watch.js`, `sign-in-card.js` ([browser-sign-ins.md](browser-sign-ins.md)) |
| Asking a website for its files | The server: a web page may not read other websites, so each request goes through `crates/modules/browser/relay` |

The relay passes answers on unread and as the website packed them. It keeps nothing and does not log addresses.
The server does see the traffic pass by, with its cookies and form contents, as it does for the server browser.

## Routes

All are under `/api/v3`.

| Route | Does |
| --- | --- |
| `POST /browser/page/hop` | One request to a website. Both ways: a 4-byte length (big-endian), a JSON description, then the body. A failure is one word in `error`: `blocked`, `dns`, `connect`, `tls`, `timeout`, `limit` or `not_allowed`. |
| `POST /browser/page/rules` | Which websites open for this person, agent and chat ([browser-sites.md](browser-sites.md)). |
| `POST /browser/page/socket` | Takes the address of a website's live connection (WebSocket) and gives a ticket for one use within 15 seconds. |
| `GET /browser/page/socket?ticket=` | The live connection. After both handshakes the bytes only pass through. |
| `GET /browser/page/live?ticket=` | The same for the chat on a website, whose ticket admits it here and nowhere else. |
| `GET /browser/page/engine/{name}` | The engine's WebAssembly files and fonts. |

Every `hop` and every ticket names the agent in `x-browser-agent`, and the access is read again each time: a signed-in
person (not an outside agent or another credential; visitors and the chat on a website have their own rules) who may use the agent and has Browser Control there.
The `POST` routes need the request token; the live connection needs the app's own `Origin` and the ticket's person.
A connection that is already open is checked again every 15 seconds; otherwise it ends with the page, or after 10 minutes without traffic.

## The agent in this browser

The run leaves a call for one person and one agent (`crates/modules/browser/src/page.rs`). An open page of the app that is signed in as
that person takes it, does it in its own browser and sends the result. The routes, all `POST` under `/browser/page/work`, are
checked like a `hop`:

| Route | Does |
| --- | --- |
| `work` | Waits up to 25 seconds for the next call. `off` means the agent's setting is another browser. |
| `work/ack` | Takes the call, so only one page does it. Asked again after the person agreed to something and while they have control: refused when the run was stopped. Answers with the number and age of the person's newest own message in the chat (`spoke`), never its words. |
| `work/result` | The output (at most 200 KB), or an error with `started` when the website may already have been touched. |

- The app asks for work only while a chat on the page has a live run with that agent, or its Browser page is shown. The browser then starts
  by itself, also with the Browser page closed. With several app windows open, the one that worked
  for the chat in the last 2 minutes goes first, since it has its tabs; then the one with the chat on screen; the others after 2 to 5 seconds (`offered_to`).
- Nobody takes the call: it waits 2 minutes, or as long as the agent's setting says, then fails with nothing done. With the setting Browser page the agent then ends its turn; with Browser page, then server
  the run goes on in the server browser ([browser-page-away.md](browser-page-away.md)). A taken call without a result after two minutes is reported as uncertain.
- For whom: a signed-in person in their own chat. A visitor only with listed sites. Automations, webhooks, messages between agents and outside agents never use it.
- Actions: `browser_read` tabs, open, navigate, read, scroll, screenshot, delay (needs no page), close, your_turn and `browser_input` click, type, press. A read lists the page as text with
  a number for each control, and a press names that number. Something hidden or covered is not pressed. A read gives 12,000 characters, then `next_offset`; it says `still_loading` while the page loads something and `changed` when the text became shorter than the offset.
- Permission: named `page_<tool>`. Until such a level is stored it is the stricter of the server browser's level and Allow for reading, Ask for clicking and
  typing, Off for the rest; there are no rows to set them yet. An approval for another browser does not count here.

### A picture of the page

With `browser_read` `screenshot` the agent takes a picture of its tab; what is never shown in one: [browser-page-pictures.md](browser-page-pictures.md).

### A link to it

Every call but `read`, `scroll` and `close` returns `page_link`, and `page_link_note` when a page is open (the server makes it, `add_link` in `crates/modules/browser/src/page.rs`; `page-link.js` reads it):
`/agent/<id>/browser?pageChat=<chat>&pageTab=<tab>&page=<address>`. It starts with the
address the page that did the call has the app open at, or the server's public one when that is not known. The note tells the agent to call `your_turn` when the person wants or has to do something in the tab, and to give only the link when they want to look. The agent puts it in its reply. Pressed in the app, it shows that tab in the same window, also when the tab has gone on to another page. When the tab is closed, in a new
window or on another device, which has a browser of its own, it opens the address, without the first one's sign-ins. Only `http` and `https` addresses are opened.

### Tabs

- All chats with an agent share its one browser: the same cookies and sign-ins, at most 20 tabs. Each chat has its own tabs, and an agent uses only
  those of its chat. The person sees and may use them all; what they press or open there is theirs, and on a website the agent may not use it sees nothing.
- The page shows the tabs of one chat, or those the person opened. A menu leads to the others. Going to another chat brings that chat's tabs
  forward. The view does not change to the agent's tab within 10 seconds of the person using the browser, nor for a chat they are not in.
- When all 20 are in use, the agent's tab that was unused for longest closes, never one that shows, that the person opened, acted in last or has control of, or in which a question waits.
- At most 6 tabs have their page loaded: the engine has room for 8 pages and needs one to change websites. The tab unused for longest sleeps, the agent's
  before the person's, and loads its page again when it is selected or the agent uses it; what was typed there is gone.
- Each app window has its own tabs, also when several are open; a new window starts with those of the window that changed last. A window's tabs are
  forgotten 30 days after it last changed them.
- After a reload of the app all tabs are back (`tabs.js`). The one that showed opens by itself, the others when they are selected. After a website broke
  the browser, or when a page had not finished loading, the person opens it with Reload. A page that then fails or is stopped keeps its address, so Reload tries it again. Back and Forward start afresh.
- The calls of one chat run one after another; other chats go on while one waits for the person's answer. Questions show one at a time and name the
  chat when it is another one. A call that waited 30 seconds behind another of its chat is not done, and the agent is told so.

### In the chat

A chat shows the browser of its agent itself, on every screen size, for an agent with Browser Control.

- **The card**: one in each chat, in the transcript. It comes with the first browser call of a run, stays at the end while that run goes on and then keeps its
  place there; a later run that uses the browser takes it along. It shows a small picture, the website and what the agent does. Which run: each tab
  remembers the run that used it last (`run` in `tabs.js`), and the card shows the chat's tab with the newest one (`place.js`).
- **Opened**: a press puts the browser over the conversation, with the message box free below it. Close, a phone's back press or another chat ends that; the browser runs on.
  On a phone the message box of **Point** takes the place of the chat's own while it is open. What is attached or pasted in that box stays in it. The other button leads to the Browser page. There is one browser and one view of it, which moves: an open Browser page says that the chat
  has it and offers **Show it here**, and gets it back when the chat closes it.
- **Chat options → Browser** shows this chat's tabs as pictures, also when there is only one (the kept ones at once, newer ones when they are ready); a press opens that tab in the chat. With the Browser setting on
  Both the same row also holds the choice of browser. Without tabs, and with another setting, there is no row.
- **Pictures** are 320 pixels wide, at most one a second for each tab. None is made, and the last one is dropped, while a password, one-time code or card field
  on the page has something in it, after the person typed in a page the agent gave them with Your turn, or when the page cannot be asked. A field is known by its type, names and label. A field inside a frame of another website is not recognised.
- After a reload the card and the pictures come from what the device keeps; the browser starts only when it is needed.
- In a window or on a device without the chat's tabs the card says so and opens the address there. It knows of them only from a link to the page
  in the agent's reply, so without a link there is no card.

### In a website's chat

The chat of the widget ([chat-widget.md](chat-widget.md)) has the card, the opened browser, Point and Chat options → Browser for a person who
connected their account and has Browser Control with the agent at their member level for the website, and for a visitor where the agent
gives it to visitors ([browser-visitors.md](browser-visitors.md)). The answer that signs the widget in says so (`browser`,
in `src/api/embed.rs`). Anybody without it gets nothing of it, and none of its files are loaded for them. The engine is loaded with the first call or press that needs it.

- **Which routes**: `hop`, `rules`, `socket`, `work`, `work/ack`, `work/result` and `engine`, for the widget's own agent only. The server refuses a visitor
  without it, another agent, another website, an expired or withdrawn sign-in and an outside agent, each time.
- **The sign-in** goes in the `Authorization` header, never in an address. When it has run out the chat gets the next one and the request is sent once more. A live connection
  cannot carry a header, so its ticket alone admits it, once and within 15 seconds, from the app's own `Origin`; the person's access is read again then.
- **No Browser page there**: the button that leads to it is missing, and a link to the page in a message opens it over the conversation.
- **Another person** in the same window, or signing out: the browser is stopped, its card and tabs go, and calls that were under way are dropped.
- **The website around it** hears nothing of the browser and cannot steer it: there is no command for it, and no event names an address, title or picture. When the agent asks
  something while the window is closed, the launcher's bubble says "The agent asks you something" and no more.
- **With the app open too**: the widget counts as one of the person's windows. The window that worked for the chat last goes first, then the one in sight; a closed widget is not in sight.
- **What is kept** follows the rules below. Where the web browser gives a frame no storage, tabs and sign-ins last until the page is left, and the opened browser says so. Many web browsers keep a
  frame's storage apart for each website, so the browser there does not know the tabs or sign-ins of the app.
- **Small windows**: under 480 pixels in height Close moves into the bar, the status line shows only when it says something and **Clear browsing data** is hidden (make the window taller, or use the
  app). At the smallest size, 300 by 320, the page is shown reduced, and the message box stays free.
- Under Both, the choice of browser is made in the app; the row in the widget shows only the tabs.

### Websites

Which sites are allowed, what Unrestricted changes, and what holds for the person's own browsing: [browser-sites.md](browser-sites.md). The agent opens only its allowed sites and those the person allowed through `request_site`, never a blocked one or the app itself (but for [a draft check](live-preview.md)). The rules come
with each call and are checked in the worker at every action. Before a page in the agent's tab leaves for another website, by link, redirect, form or script, the
visit is stopped before it is sent. A frame from another address may load for the page's sake; the agent neither sees nor
presses it unless its website is allowed. On an agent that somebody else owns, the person also agrees to each website once
(kept on the device, encrypted, until **Clear browsing data**).

### Who has control

While a run of the tab's chat goes on, a bar floats over the website: what the agent does, and **Take over**. It looks as the
extension's ([browser-extension-takeover.md](browser-extension-takeover.md)), in the agent's colours, lies over the picture in the app's own page, so the website cannot see or change it, and moves to
the top when it would cover what the agent works on. Without a run there is no bar and nothing to take over.

- **Stepping in** pauses that tab only. A click, a tap, a key, Back, Forward, Reload, an address or **Take over** gives the person control until they hand it back. Only scrolling
  holds the agent until 5 seconds after the last scroll. Looking at a tab, switching, opening and closing are not stepping in.
- **When it counts**: control is kept with the tab in the worker and asked right before each thing the agent sends to the website, also between two pieces of text and after the pointer has moved. A press that began ends. A text under way waits up to 20 seconds for somebody who only scrolls and then goes on.
- **Waiting**: a call of the agent waits up to 60 seconds, and the run can be stopped meanwhile. Then it fails with nothing done; the agent ends its turn and says so in the chat. Calls that
  already waited behind it are refused at once; one made afterwards waits up to 60 seconds of its own. `tabs` and `open` go on working.
- **Hand back**: the button on the bar or under the card in the chat, or the person's next message in that chat, from any window or device. An automation's or another person's message does not count. From
  elsewhere it arrives with the agent's next call. After it the agent must read the page again; only the number of an element the person pointed at still works.
- **Your turn**: with `browser_read` `your_turn` the agent gives the tab to the person for what only they can do, such as a password or a robot check. Its line (at most 200 characters, shown as
  text) stands on the bar and under the card. The result of an action tells the agent to do so when the page shows a robot check (`robot_check`) or an empty password, code or card field the app recognises (`only_the_person`); one in a frame of another website only after a read, and boxes named only "Digit 1" not at all. The fields the person fills in then, also all boxes of a pasted code, and password fields in every case, are left out of what the agent reads, also when the page shows the password in plain letters; a field inside a frame of another website only when it looks like one for a secret.
- **Point** holds the agent in that tab from the moment it is switched on until the message is sent or closed, or the browser leaves the page.
- **The pointer** moves to a control before a press, with an outline and a ripple, only when the browser is in sight; otherwise the agent loses no time on it. With reduced motion set on the device nothing moves. While a card asks about a press,
  that control stays outlined.
- **Kept**: control, its line and the agent's look survive a reload of the app; scrolling and Point do not. What was typed by halves stays as it is.
- A call that waited stays with its tab: when the person closed that one, it is refused. In another app window, which has a copy of the tabs, neither the bar nor the line under the card shows.

### The person stays in charge

- A card asks before a press that may pay, send, delete or change an account, that sends a form, or whose control has no clear name. Enter in a text box asks too, except in a search
  field and in a form that only looks something up and whose button has a name. Typing works only in text boxes, never on a button. It shows the name
  and, when they differ, the words painted on the control. It shows wherever the person is in the app and counts as No after 90 seconds. If the
  control changed meanwhile, it asks again.
- When a website asks "Are you sure?" after the agent's press, it gets No, and the person is asked whether to repeat the press with Yes.
- Passwords, one-time codes and card numbers are never typed by the agent, and what stands in such fields is not read for it. A field is known by its type, name or label, also inside a name like `otp_code` (`isSecret` in `agent-rules.js`), and a doubtful one counts as secret: a "PIN code" may be a postal code, and then the person fills it in. A code field named without such a word, or a row of single boxes that says nothing, is not recognised. What the person signs in with can be saved after their **Save** only ([browser-sign-ins.md](browser-sign-ins.md)).
- A robot check is not worked around: the agent is told to give the person the tab (`your_turn`). After "too many requests" it waits 30 seconds.

Not available here: signing in from the vault, scripts, `browser_test` and `browser_record`, and this browser as a choice under Both.

## Pointing at something

With **Point** in the bar the person chooses something on the website and writes to the agent about it.

- The mouse outlines the control under it, or the text or part of the page when there is none. A press or tap chooses it and does not
  reach the website; scrolling still does. Point goes off with the message, with Escape or when it is pressed again. The agent waits in that tab meanwhile ([Who has control](#who-has-control)).
- The agent's own message box then opens beside the element, on a phone at the bottom. It is the ordinary chat (`mountChat`) with its header and
  messages hidden, so its look, buttons, files and refusals are the chat's. Approvals and answers show in the chat only.
  Why a chat could not start or open shows in the page's status line, and the words stay in the box.
- The message goes to the chat the tab belongs to; from a tab the person opened, to the chat they have open with this agent; else to a new one. The box names
  the chat when it is not the open one.
- With it goes one line of JSON under `[Untrusted page context selected by user]` (`web/chat/core/pointed.js`): address, title, role, name, visible text (at most
  1,500 characters), place on the page and the tab. What stands in a field is never in it, whatever the field is for. In the agent's own tab
  a control also has its number (`ref`), so the agent can press it without a read; its checks are the same as for any press, and after a change of page the number is
  refused. It is a large random number, good only in this window: another app window can have the same tab with other numbers, and refuses it. In a tab that is not the agent's, `persons_tab` stands there instead.
- The chat shows the element as a tag under the words, such as `Button: Add to cart`. Pressing it opens the tab, or the address when the tab is closed, and
  outlines the element for 6 seconds: by its number while that is the same element, else the nearest one of that role and name. Data with a field
  the tag does not know is shown whole, so nothing goes with a message unseen.
- Inside a frame an element has a number only after the agent has read the page with it. A page that has changed may no longer have the element; the page says so.
- A tag whose website the agent may no longer open opens nothing: the page names the website, as for any other visit.

## What can be reached

- `http` on port 80 and `https` on port 443, at public IPv4 addresses. A name is looked up for the connection itself,
  and one private address among the answers refuses it, so a name cannot pass a check and then lead elsewhere.
- Never the app's own addresses, except while the agent checks its own unreleased page edits for an administrator: then the app opens view-only,
  with a sign-in that stays on the server (`relay/src/draft.rs`, [live-preview.md](live-preview.md)). A press there asks the person nothing, since nothing can be saved or sent.
- The relay follows no redirect: the browser asks again, and the new address is checked like the first.
- At most 4 MB sent and 24 MB received per request, 20 seconds to the first part and 60 seconds in all.

## Limits

`page` in `config/browser/browser-limits.json` (read live) holds, for one person: requests at once and per second, the
same for each website, live connections, and megabytes a day; `visitors` holds the tighter ones of visitors
([browser-visitors.md](browser-visitors.md)). A little over the pace waits up to 8 seconds, further over
is refused, so a heavy page loads slower and no website sees a flood from the server's address. The app's own pages in a draft check have no pace. Fixed in the code: 48
requests at once for one person and 384 for everybody, 256 live connections for everybody. The page itself sends at most
24 at once and lets the rest wait their turn. The counts are kept in memory, so a restart starts them afresh.

These requests have their own count per client address, ten times the API's, so opening a website does not use up what
the rest of the app needs (`address_lane` in `crates/modules/access/app/src/request_limits.rs`).

## Which name websites get

The browser gives its real name. When a website does not open under it (it answers 401, 403 or 406, or
stays empty), the browser tries once more as Chrome and remembers that for the website. It does not try again after "too many requests" or
a robot check: another name must not be a way around those.

With an agent that may open any website, words typed in the address bar go to Brave Search, which answers the browser under its real name; some other search sites
ask for a robot check first.

## While the page is not open

The browser goes on while the person is in the chat or on another page of the app, and is there again on return. One
runs at a time: opening the page of another agent closes the first and keeps its cookies. An agent's call never closes a browser of another agent that is on screen; it is refused. When the tab is hidden or the
phone is locked, the device may slow it down or stop it; it goes on, or starts again, when the person returns.
A website that blocks the worker for 20 seconds in one step is ended and the browser starts again, as it does when the engine breaks. The person and the agent are told which of
the two it was, and for a blocked one what the worker was doing and for how long (`ended.js`): the worker says what it begins (`at`), since it can't afterwards. Only a press or
text under way then ends as uncertain; opening and reading can simply be done again. In this engine reading a computed style costs far more than in Chrome, so a page script
that does it for every element at each change can block it that long; the app's own did (`web/components/scrollbars/scrollbars.js`).
Between its steps, and between two answers it hands to the engine (each runs page code at once), the worker lets the app's messages go first (`turns.js`). A page that is slow step by
step is not ended.

## What is kept, and where

Cookies and website data are kept only on the device, encrypted, separately for each person and agent (`store.js`,
IndexedDB `agent-browser`). The key is one the browser does not let scripts read out. They stay after signing out, and
only the same person sees them again; a visitor's are deleted when somebody else uses the app there. The addresses, titles and small pictures of the open tabs, and that the person has control of one, are kept in the same way. **Clear browsing data** on the page deletes them, the tabs kept for other app windows too. A private window keeps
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

`web/pages/agent/browser/relay.test.mjs` (the way out), `ended.test.mjs` (why it was restarted), `page-link.test.mjs` (the link to the page), `control.test.mjs` and `control.browser.test.mjs` (who has control, the bar and the waiting call, desktop and phone), `tabs.test.mjs` (which tab a link means, which one closes, what is kept), `picture.test.mjs` (no picture with a secret typed in), `web/chat/browser/place.test.mjs` (which tab the card shows and where), `chat-browser.browser.test.mjs` there (the browser in the chat, desktop and phone), `web/embed/embed-browser.browser.test.mjs` (the same in a website's chat; its refusals are in
`the_browser_opens_only_for_who_is_signed_in_with_the_chats_own_agent` in `src/api/embed.rs`), `agent-rules.test.mjs` (which presses ask, which websites open), `pointing.test.mjs` and `point.browser.test.mjs` (pointing, with stand-ins for the engine and the chat), `web/chat/core/pointed.test.mjs` (what a message carries), `agent.test.mjs` (reading, pressing and leaving, with a stand-in for the engine), `browser.browser.test.mjs` (the page
and the agent's calls at desktop and phone size with a stand-in worker), the tests in `crates/modules/browser/relay/src` and `crates/modules/browser/src/page.rs`, and
`the_persons_open_page_does_the_agents_call` in `crates/modules/browser/host/browser.rs`.
