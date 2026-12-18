---
status: done
summary: Archived, done. Phone view swipe between the main page and the chat.
---

# Phone view swipe between the main page and the chat (archived)

Found 2026-12-07 in session "Mobile Swipe Navigation and URLs" after release job
`97d18740` (broker task `phone-chat-swipe-back-main`), which made the phone chat page
keep the main page in the address (`?main=<route>` beside `?session_id=`) and made a
left-edge swipe on `#/chat` return to it. All five items were done 2026-12-07 in
broker task `phone-view-swipe-follow-up`: `ui_test` job `397bcbbe` passed, release job
`b74f81be` completed.

## Completion notes

- **Regression found and fixed in the same task:** job `97d18740` switched views with
  `location.assign`, and a changed `?main=` reloads the document (draft loss risk).
  `goTo(href, replace)` in `web/shell/shell.js` now writes history with
  `pushState`/`replaceState(null, …)` and raises a `HashChangeEvent`; the `null` state
  keeps the phone sidebar's back-claim release from stepping back over the chosen page.
  Caught by `web/shell/agent-navigation.browser.test.mjs` ("no document navigation").
- Not verified on a real phone or on dev.webagent.live: the agent browser refused the
  signed-in navigate (see `browser-control-friction.md` item 4). User confirmation pending.

## 1. No test performs the phone view swipe

- **Status:** done (`b74f81be`)
- Test "phone edge swipes switch between the main page and the chat, kept in the
  address" in `web/shell/shell.browser.test.mjs` (near line 928).

## 2. The view switch does not follow the finger

- **Status:** done (`b74f81be`)
- A `follow` option on trigger drawers in `web/components/drawer-swipe/drawer-swipe.js`
  slides `#page-body` under the finger and springs back short of the distance
  (`releasePage` clears the transform on every end path).

## 3. Swipe and chat-button breakpoints disagree

- **Status:** done (`b74f81be`)
- The swipe's phone query is `(max-width: 800px)`, matching the shell's `(min-width: 801px)`.

## 4. Narrowing from desktop to phone loses the main page

- **Status:** done (`b74f81be`)
- `renderRoute()` keeps the last non-chat route (`lastMainRoute`), used when `#/chat`
  has no `?main=`.

## 5. Picking a page from the sidebar opened over the chat

- **Status:** done (`b74f81be`), differently from the proposed fix
- Sidebar links now drop a stale `?main=` instead of setting it (setting it broke the
  Components gallery test, which expects a plain `#/admin/components`); the chosen
  main page is still the one the chat swipes back to, via `lastMainRoute`.

Back to the [improvements list](../README.md).
