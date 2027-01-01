---
status: living
summary: How an agent looks at its own unreleased page edits in the person's own browser - the tab opened for the check, its view-only sign-in, the request rules that keep the person's sign-in out of it, and what the extension refuses there
covers: web/browser-extension/draft.js
---

# Browser Extension: checking a draft (0.19.0)

The extension never acts on the app's own address, with one exception: while an administrator's agent checks its own draft
([live-preview.md](live-preview.md)), it may look at the app there. `browser_read` `navigate` or `open` with `preview_task` starts
the check; it lasts for the run. The agent must be the administrator's own or the app's.

**What the agent can do.** Look: `navigate`, `open`, `read`, `scroll`, `screenshot` and `close`. Everything else is refused in that
tab (`DRAFT_ACTIONS`). Pressing and typing in a draft work in the server browser and in the browser inside the app.

**Its own tab.** The first page of the app opens a new tab in the agent's group; a tab the agent already had is never turned into one.
That tab opens nothing but the app. Before the app is asked for anything, the extension gives the tab request rules
(`declarativeNetRequest`, session rules for that tab only):

- Every request to the app carries the check's view-only sign-in in place of the person's, and a sign-in the answer would set is dropped.
- Anything but `GET` and `HEAD` is stopped in the browser, and so is every WebSocket. Chrome changes or stops a WebSocket only with the `wss`
  permission for the app's sites, which the Chrome manifest has for this reason.

The rules stay until the tab is closed (or the extension is updated, switched off or removed: a draft tab still open then uses the person's own
sign-in until it is closed), also after the check ended or when the person takes the tab. The person's other tabs are not touched. The tab is closed when nobody used it for 5 minutes or its sign-in's time is up, unless the
person has taken over.

**What it shares.** The tab is the app in the person's own browser, so it shares the browser's storage for the app (such as which page was open last)
with the person's other tabs. A window the page opens by itself is an ordinary one, with the person's sign-in. The page that is checked is the agent's own code for
an administrator who let it work in their browser, as with Live preview.

**On the server.** `own_draft` in `crates/modules/browser/host/browser.rs` makes the sign-in and keeps it under `browser_own_draft:`; the queued call
only names that record, and the sign-in goes to the browser with the call when it is picked up (`draft_check`). The extension takes it only for the
app it is linked to. Such a call goes to no extension older than 0.19.0 (`own::DRAFT_MIN`); with an older one online the agent is told to ask for
an update. A screenshot becomes an attachment of the reply, as in the server browser; outside a draft check the own browser still
takes none for an agent.

The new permission (`declarativeNetRequestWithHostAccess`) works only on sites the extension already has access to, so browsers ask nothing new.
