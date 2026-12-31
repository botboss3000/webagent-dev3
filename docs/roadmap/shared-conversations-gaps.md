---
status: planned
summary: Known gap of shared conversations - share links made on a website open only in the app; what happens now, the agreed direction and how to check it
---

# Shared conversations: known gap

Sharing, the People panel, Request help and staff joining are built ([shared-conversations.md](../shared-conversations.md)).
This page holds what they leave open. The gap lets nobody read a chat they may not read.

## Share links open in the app, not on the website

**Now.** A link made in the widget is an address of the app (`web/chat/sharing/share-panel.js`). Whoever opens it leaves the
website, and sees the app's join page. The widget itself cannot open a link.

**Agreed on 2026-12-30, not built.**

- The agent's owner may set one return page for each website the agent is allowed on. Without one, people stay in the app as now.
- The link still opens the app's join page, so its token never reaches the website, whose scripts can read the page's address.
- After joining, the person gets a button to go on at the website. There they connect the widget through the existing sign-in
  window, and the shared chat opens. The button is hidden when the website is no longer allowed.
- A guest goes on as the same guest, while the agent takes visitors.

**Done when** somebody with an account and a guest each open a link made on a website, join, go on at the website and write in
the shared chat there, on a phone and on a desktop, and the website's page never holds the token.

## Not gaps

Limits that are meant to be so stand in [shared-conversations.md](../shared-conversations.md), "Known limits". Email for staff and
grouped alerts have their own page, [staff-request-notices.md](staff-request-notices.md); further ideas for the chat on a website
stand in [embedded-chat.md](embedded-chat.md).
