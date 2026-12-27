---
status: planned
summary: One Browser Control ability for both the server browser and the person's own browser, with development tools split out, vault sign-ins, scripts and CAPTCHA hand-over; agreed direction, not built
---

# One Browser Control for both browsers (planned)

Under discussion since 2026-12-27; nothing here is built. Today there are two abilities: Browser Control (a private
browser on the server) and Browser Extension (the person's own Chrome or Firefox).

## Decided by the user

- Merge both into one ability that keeps the name **Browser Control**. The Browser Extension ability goes away.
- Each agent has a setting for the browser it uses: Server, Own, or Both.
- There are no existing agents to move over, so the old ability is replaced outright.
- The extension gets all the features, including mobile layout, the vault and recording.
- Development features are separate tools, so ordinary users' agents get only the others.
- Vault in the person's own browser: fill in a saved password, offer to save one they type, and copy a sign-in
  to the server browser. Copying is offered only when the server browser is enabled for the agent.
- During development, agents may control WebAgent itself through the extension. Blocking or limiting that comes after
  the first version: [agent-self-approval.md](agent-self-approval.md).

## Proposed tools

| Tool | Does | Default |
| --- | --- | --- |
| `browser_read` | open, read, wait, scroll, screenshot, tabs, close | as today per role |
| `browser_input` | click, type, press, hover, wheel, touch, pinch | asks |
| `browser_sign_in` | fill from the vault, save or copy a sign-in | asks |
| `browser_test` | phone and tablet sizes, on-screen keyboard, dark mode, measuring, colours, load times, animations, previews | off for members and visitors |
| `browser_record` | a series of screenshots | off for members and visitors |

## Design points

- **Permissions stay separate per browser.** A decision looks a permission up by tool name
  (`live_tool_decision_gated` in `crates/modules/engine/src/runtime/policy.rs`), without the call's arguments. So the
  browser in use must be a setting or chat state, and own-browser use gets permission names of its own. Unknown
  browser: the stricter permission. A saved approval for one browser never counts for the other.
- **No silent switch.** With Both, the chat shows which browser is in use. An offline extension is reported, never
  replaced by the server browser.
- **The person's own browser keeps** consent per site, the site list, take-over and the agent's own tabs.
- **Vault values never reach the model.** The extension fills one only on the site it was saved for. Copying a sign-in
  asks each time, for each site.
- **Recording** covers only the agent's own tab, shows that it runs, and hides password fields.
- **Scripts** save a control's role and name instead of a selector or a temporary number, find it again at each run,
  and stop when it is not there. No free-form code runs in the page.
- **CAPTCHAs:** wait for checks that clear themselves, stop when the site has blocked the visit, and otherwise hand
  over to the person with a "your turn" card and a notification, then continue. Solving them automatically is not
  planned.
- **Firefox** extensions cannot send real mouse or touch input or imitate a phone. Such actions are refused clearly
  there; Chrome comes first.

## Order

1. Reliable extension: notice a covered control, wait for the page to change, report what changed, use tabs a link opened.
2. The merge: shared tools, the setting, permissions per browser, then the vault and development tools.
3. Scripts, "your turn" cards and CAPTCHA detection for both browsers.
