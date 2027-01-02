---
status: living
summary: The browser inside the app, or the person's own browser, when the person closes it or loses the connection - how the agent asks them to keep it open, how long a call waits, how the run then ends with a notification and Continue or goes on in the server browser, and what happens to a step that was under way
covers: crates/modules/access/src/browser_choice.rs, crates/modules/browser/src/page.rs, crates/modules/browser/src/own.rs, web/pages/agent/browser/agent-link.js
---

# When the app is closed while the agent browses

The browser inside the app ([browser-page.md](browser-page.md)) runs on the person's device, so the agent can use it only while an open
page of the app, or of a website with the agent's chat, is there to do the work. This page says what happens when it goes away. It holds for everybody
who has that browser, visitors and the chat on a website included.

## Asking to keep it open

The first call of a chat that succeeds carries `keep_open_note`: the agent tells the person once, in its own words and beside its next step, to keep the
app (or the website with the chat) open. The chat's record (`browser_page_chat:<chat>`, field `told`) keeps it from being asked again. A draft check
of the app itself does not ask.

## Waiting

- **How long**: Browser Control's setting **Wait when closed** (`app_wait_minutes`), whole minutes from 1 to 10, 2 when not set. It shows with every
  Browser setting but Server browser.
- **What waits**: a call no page has taken. It stays in line with its end (`until`) and no model is asked meanwhile. When a page comes back in time, after a
  reload, a dropped connection or a phone that was locked, it takes the call and the run goes on as if nothing had happened.
- A page asks for work while a chat on it has a live run with the agent, or the agent's Browser page is shown. Opening only another page of the app, or a chat with another agent, does not take the call.
- A page whose connection died without a word, as when a phone wakes, asks again when it is seen after more than 20 seconds, when the device is online again, and after
  40 seconds without an answer.
- **Stop** ends the wait within about a second. The run keeps its place among the runs at work while it waits. The call takes no execution permit
  (`on_persons_device` in `crates/modules/engine/src/tools/dispatch.rs`): that permit is for the whole app, and everybody's tools would wait too.
- **A restart of the app** ends the wait at once with nothing done, and the run goes on afterwards with the call made again. Should the app stop without warning, no page may take the
  call 30 seconds later: the waiting tool renews `waiting` in the call every 10 seconds, and a call without that is stale.
- Taking a call and giving up on it are each one step in the store (`update`), since the page is served by another process than the run. So "nothing was done" is never said of a call a page took.

## Then the turn ends

- The call fails with nothing done (`no_effect`) and `app_closed`. Its text tells the agent to finish what needs no browser and then to end its turn: what is done, what is left, and that it goes on when the person is back.
- Further browser calls of that run fail at once, until a page of the app has asked for work again (`missed` in the chat's record).
- Code, not the model, gives such a run the status `needs_input` (`app_left` in `crates/modules/engine/src/runtime/run.rs`), as an unanswered form does. So the
  session list shows that the agent needs the person, and the one notification for it goes out under **Needs you** ([push-notifications.md](push-notifications.md)). No reminder about open task
  steps holds the turn open. A browser call that worked afterwards, or a new message, takes that status away.
- **Continue** is the first suggestion above the message box. It sends the word as an ordinary message, and the new run uses the browser again. An agent whose run status is
  switched off shows no suggestions; then any message does it. Nothing starts again by itself.
- A closed app and a move to the server browser are not counted as a tool fault for Issue Reporting (`user_side`).

## Going on in the server browser

With the Browser setting **Browser page, then server** (`page_server`) the run does not end there. It goes on in the server browser:

- **Who**: only a person with an account who may use the server browser with this agent (`moves` in `crates/modules/browser/host/browser.rs`). For a visitor, and wherever
  `browser_read` is off on the server, the turn ends as above.
- **How**: the chat's record `browser_control_chat:<chat>` gets `set_by: away` and the run (`away_record` in `crates/modules/access/src/browser_choice.rs`). While that run goes on, the chat's
  browser is the server's, for that run alone: when it has ended, or is set aside while it waits for an approval and the chat goes on with another run, the record does not count, and a call of any other run is refused (`decided_browser`). So the next run starts in the app's browser. The waiting call itself is not
  done: it fails with `moved_to: server`, and the agent makes its next call anew.
- **Permission**: that next call is decided by the server browser's permission, the chat's mode and the agent's sites, like any call there. An approval given for the app's browser does not count.
- **What goes along**: the addresses of the tabs the agent used last for that person and that were not closed, up to 8 in a chat (`tabs` in the chat's record), the sites allowed in this chat, and the conversation. Never what was typed into a form, the page's state, or a step
  whose outcome is unknown: the agent is told to look first whether it happened.
- **Sign-ins**: those saved for the server browser only, of the person who asked. In the app's browser the person is offered to save theirs ([browser-sign-ins.md](browser-sign-ins.md)). Opening a saved website signs in there; otherwise the page shows signed out.
- **Busy**: the limits of the server browser hold. A call waits in line and is told its place.
- **In the chat**: the agent says so, and a person who comes back sees a line at the end of the chat with **Bring it back** while the run goes on
  (`web/chat/browser/card.js`; `PUT /sessions/{id}/browser` with `page`). Calls of the step that moved are refused too, since they were written for the browser it left. After coming back, the calls of the agent's next step then do nothing and say so, since the tabs in the app do not show what was done on the server; a call still waiting in line is refused. In the chat on a website the line has no button. Without it the run stays on the server to its end. No notification is sent for a move. Deleting the chat for good deletes both records.

## The person's own browser with the extension

With the Browser setting Own browser or My browser, then server, or Both while the chat uses the own browser, the same holds (`extension_action` in `crates/modules/browser/host/browser.rs`, texts in
`crates/modules/browser/src/own.rs`):

- A call waits for a linked browser that is closed or out of reach, as long as the setting says, then the turn ends with `app_closed`: one notification, and Continue. Further calls of that run fail at once until the browser asks for work again.
- Nothing waits when no browser is linked, the extension is too old, or for a draft check: waiting would not help, so the agent says at once what the person has to do.
- A browser that is open but did not take the call ends it as `browser_not_open`, without `app_closed`.
- After the browser was closed its earlier tabs are not the agent's any more. It opens the address again.
- The first result of the chat asks the agent to have the browser kept open.
- **My browser, then server** (`own_server`, off unless the owner picks it): after the wait the run goes on in the server browser, by the rules of the section above. Only a browser that was linked and is gone counts: with none linked, one too
  old, or one that is open but refused the call, nothing moves. With two linked browsers, both must be gone. Nor does anything move when the person took the browser back: they unlinked the one this run worked in, or any while the call waited, or the run's last call was
  refused because they had taken it over (`gone` in `own.rs`, `own_last` in the chat's record). Under Own browser and Both a run never moves.
  - The addresses are those of the agent's own tabs (it can use no others), kept in the chat's record only under this setting. Nothing else of the person's browser goes along.
  - Sign-ins: only logins the person saved from that browser ([browser-sign-ins.md](browser-sign-ins.md), "From the person's own browser"), or made on the server before.
  - **Bring it back** (`PUT /sessions/{id}/browser` with `own`) makes the run wait for the person's browser anew; still closed after that, the run moves again. The browser can close while the chat stays open on another device, so an
    open chat asks every 10 seconds while a run is at work (`browser_home` in `GET /sessions/{id}/controls`).
- A call for a tab of another owner's agent ends as `browser_not_open` as soon as that browser is back after it was closed (`pin_lapsed`): its tab is gone.
- A call the extension took without ever answering ends as `uncertain`. It is kept 60 seconds longer, so that the waiting tool sees it first.
- The extension may confirm a call it took twice: when the first answer was lost, the second says the same. Another browser is refused.

## A step that was under way

A call a page had already taken may have touched the website. When its page is gone, the call ends after 2 minutes as **uncertain**, and the agent reads the page before it repeats anything. A result that could not
be sent because the connection dropped, or the app restarted, is sent again for up to 100 seconds. When another page of the app asks for work in
that moment, it leaves the record of the call for a minute, so that the tool still learns how the call ended.

## Tests

`a_call_waits_for_the_persons_own_browser` and `a_run_goes_on_when_the_persons_own_browser_is_gone` (`crates/modules/browser/host/browser.rs`), `a_run_waits_once_for_a_closed_app` and `a_run_that_moves_hears_the_addresses` (`crates/modules/browser/src/page.rs`), `a_run_whose_app_was_closed_has_the_server_browser` (`crates/modules/access/src/browser_choice.rs`), `a_call_ends_well_when_the_app_stays_closed` (`crates/modules/browser/host/browser.rs`),
`a_run_the_closed_app_stopped_waits_for_the_person` (`crates/modules/engine/src/runtime/run.rs`), and the part about a lost connection in
`web/pages/agent/browser/browser.browser.test.mjs`.
