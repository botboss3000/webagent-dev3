---
status: planned
summary: Known gaps of shared conversations - what the closed website chat button does not show, share links that open only in the app, what a website's own script can do in the visitor's name, and smaller leftovers; each with what happens now, a direction and how to check it
---

# Shared conversations: known gaps

Sharing, the People panel, Request help and staff joining are built ([shared-conversations.md](../shared-conversations.md)).
This page lists what they leave open. Nothing here is scheduled. No gap lets anybody read a chat they may not read.

| # | Gap | Who notices | Size |
| --- | --- | --- | --- |
| 1 | The closed website chat button does not show that staff joined or wrote | visitors | medium |
| 2 | The closed button can miss that somebody else's request ended | visitors | small |
| 3 | A share link made on a website opens in the app | visitors and the people they invite | large |
| 4 | A website's own script can write and approve in the visitor's name | website visitors | decision first |
| 5 | The package that forwards notifications does not know "help was taken" | agent owners who use it | small |

## 1. The closed button does not show that staff joined or wrote

**Now.** A visitor asks for a person, closes the chat window and goes on reading the website. Staff join and write. The button
stays as it was; the visitor sees it only on opening the chat.

**Direction.** While a request for help is open, or staff are in the chat, let the closed chat ask the server now and then, as
`watchOffscreen` in `web/embed/embed-app.js` does for a run, and put the mark on the button that a finished run gets
(`web/chat/widget/window.js`, `attention`). Outside those times it must ask nothing, so that a closed window costs nothing.

**Keep.** The website's page gets no name, no text and no word about sharing or help. A mark that says only "something new" is
the most it may learn.

**Done when** a visitor with a closed window sees the mark after staff join and after they write, on a phone and on a desktop,
it goes on opening, and a closed chat without staff sends no extra request.

## 2. The closed button can miss that somebody else's request ended

**Now.** On closing, the widget starts to watch only when it already knows of a running request (the `visibility` command in
`web/embed/embed-app.js`). A request another person in the chat starts after that ends without a mark. This was read from the
code and seen once in a live check; the cause is not proven by a test.

**Direction.** First a browser test that shows it. Then solve it together with gap 1: the same watch can cover both.

**Open.** Whether the visitor wants a mark for work somebody else asked for at all.

## 3. Share links open in the app, not on the website

**Now.** A link made in the widget is an address of the app (`web/chat/sharing/share-panel.js`). Whoever opens it leaves the website, and
sees the app's join page. The widget itself cannot open a link.

**Direction.** A link that leads to the website page it was made on, where the widget opens the join question.

**To decide.**

- Which page of the website a link may lead to, and what happens when that page is gone or no longer has the widget.
- How the token stays away from the website: its scripts can read the page's address. A token in it would let the website join
  the chat. This has to be solved first.
- Guests: a guest from an app link needs a plan with public visitors (`invited_guest_target`). A website's guests need their own rule.

## 4. A website's own script can write and approve in the visitor's name

**Now.** The widget takes the commands `send` and `approve` from the page around it. They are made for the website's own buttons. In
a chat with others, `approve` is refused for what somebody else asked for, but what the visitor's own requests ask can be approved.
Only websites the agent's owner allowed can hold the widget, so this is a matter of trusting the website.

**To decide.** Whether owners get a switch that turns `approve` from the page off, and whether it starts off. Turning it off for
everybody would break websites with their own approve button.

## 5. Forwarded notifications do not know "help was taken"

**Now.** The app stages `session.help_taken` when staff join on a request. The outbound notifications package
(`src/plugin_packages/outbound_notifications/main.rs`) knows only `help_requested`, `help_cancelled` and `help_resolved`, so a
team that forwards these events elsewhere is not told that somebody already took the request.

**Direction.** Add the event to the package's lists as one more choice, off until somebody picks it.

## Not gaps

Limits that are meant to be so stand in [shared-conversations.md](../shared-conversations.md), "Known limits". Email for staff and
grouped alerts have their own page, [staff-request-notices.md](staff-request-notices.md).
