---
id: ui_code_map
title: Finding UI code
when_to_use: Use before changing or debugging this app's UI behaviour, to find which file owns an element, gesture, focus or keyboard behaviour, and its tests.
default_mode: on_request
examples: the text area loses focus when I tap a button; keep the keyboard open while scrolling the row below the composer; fix how the chat panel scrolls; where is the code for this chat control
keywords: ui code, chat panel, composer, keyboard, focus, gesture, scroll
minimum_access: registered
---

# Finding UI code

Read from the live checkout first (`file_search`, `file_read`; paths are relative to
`/code`), then edit through your broker task. Search; never guess a file.

For a behaviour bug (focus, keyboard, scroll, gesture), name the mechanism before
reading widely: which event or handler causes it (a `pointerdown` moving focus, a
`scroll` or `resize` handler, a `blur()` call). Confirm it in one or two files, then
edit and test. When a fix does not work, re-check the mechanism against the exact
case the user describes rather than reading more files.

Reproduce a touch, focus or keyboard bug in the browser before and after the fix: a
phone size (`browser_test` `screen_size` `phone`), `browser_test` `keyboard` to open an emulated keyboard when the bug
involves it, then `browser_input` `touch` with `dx`/`dy` on the element, and check
`focused` in the result (see those tools' guidance).

Comments that mention older app versions or `v2` paths describe history, not files:
search this checkout instead.

1. Start from what the user sees. Find the element in the page markup
   (`web/chat/chat.html` for the chat panel, `web/index.html` for the shell) and note its
   `id` or class.
2. `file_search` that id or class under `web/` to find the modules that wire it.
3. Find files by name with `file_list` and a `pattern` (for example `*composer*`):
   it lists matching paths under the folder recursively.
4. Tests sit beside their module (`*.test.mjs`, `*.test.cjs`, `*.browser.test.cjs`).
   Read the nearest one before editing and add a case for the fix.

## Chat panel map (`web/chat/`)

| Area | Files |
| --- | --- |
| Panel, session switching, transcript | `panels/panels.js`, `session/session.js`, `core/transcript-window.js`, `core/transcript-anchor.js`, `messages/messages.js`, `messages/bubble.js` |
| Composer text area `#chat-input` | `core/composer-draft.js`, `core/composer-enter.js`, `controls/composer-media.js` |
| Composer layout (a grid of three rows of three control cells) | `composer/composer.js` (cells from `config/web/chat/chat-footer.json`), `composer/composer.css`, one module per control under `controls/<id>/` |
| Scroll and drag gestures on header/footer | `core/footer-gesture-forward.js` |
| Message buttons and More menu | `gutter/gutter.js`, `gutter/more-menu.js`, `gutter/debug-rows.js` (administrators' rows, Report an issue); order from `gutters` in `config/web/chat/chat-messages.json` |
| Session row menu and swipe | order from `config/web/chat/chat-sessions.json` |
| Who has which control | `core/held.js`, `core/administrator.js`; catalogue `config/web/chat-controls.json`, rule `crates/modules/chat/src/controls.rs` |
| Chat designer page | `web/pages/agent/identity/chat-designer/` (`arrangement.js`: where controls sit; `designer-ask.js`, `ask-composer.js`: the message box by the click; `designer-screens.js`: the session list and Chat options drawn open) |
| Chat options sections (sub-agents, tasks, issues, builds, artifacts, actions, Main Notes) | `session/details.js`; contents in `controls/*-chip.js` and `elements/main-notes/` |
| Session list and its rows | `controls/session-dropdown/` |
| Transport | `core/client.js`, `core/fetch-stream.js` |
| Styles | `chat.css` plus `panels/panels.css`, `header.css`, `composer/composer.css` (with `composer-above.css`), `gutter/gutter.css`, `messages/messages.css`, `controls/session-dropdown/menu.css` and `session-list.css`; tokens in `web/shell/tokens.css` |
| Mobile soft keyboard | `web/shell/viewport.js` tracks the visual viewport and sets `body.kb-open` (see `ui_design`) |

Other areas: shell `web/shell/shell.js`, `web/index.html`; pages `web/pages/<id>/`, administrator-only pages
`web/admin/pages/<id>/` (served only to signed-in administrators)
(`docs/ui-pages.md`); shared parts `web/components/` and `web/components/`; shared stylesheets
`web/shared-assets/`; start-up `web/boot/`; the embedded and widget chat `web/embed/`, `web/chat/widget/`;
third-party libraries `web/vendor/`. Routes for browser checks are in
`docs/ui-journeys.md`. Design rules (tap highlight, mobile and desktop, theming) are in
the `ui_design` skill.
