---
status: wip
covers: crates/modules/browser/src/split.rs, crates/modules/access/src/browser_choice.rs, crates/modules/access/src/saved_approvals.rs
summary: One Browser Control ability for both the server browser and the person's own browser, with development tools split out, vault sign-ins, scripts and CAPTCHA hand-over; being built in small releases, the server-browser tool split and the per-browser decision and approvals are live; the browser setting offers only the server browser yet
---

# One Browser Control for both browsers (in progress)

Being built since 2026-12-27 in small releases. Live so far: release B1 (broker task `browser-split-b1`), the tool
split below for the server browser only, and release B2a (broker task `browser-choice-b2a`), the
per-browser decision below, and release B2b-1 (broker task `browser-server-side-b2b1`), the browser setting
(live with only `server` offered), approvals kept per browser and the fill of missing settings; so every chat
still uses the server browser. Everything about the person's own browser is still planned. Today there are two abilities: Browser Control (a private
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

## Tools (server browser: live since B1; own browser: planned)

| Tool | Does | Default |
| --- | --- | --- |
| `browser_read` | open, read, wait, scroll, screenshot, tabs, close | as today per role |
| `browser_input` | click, type, press, hover, wheel, touch, pinch | asks |
| `browser_sign_in` | fill several vault fields and submit in one call, save a sign-in (copying: planned) | asks |
| `browser_test` | phone and tablet sizes, on-screen keyboard, dark mode, measuring, colours, load times, DOM changes, animations, previews | off for every role until the agent's owner switches it on |
| `browser_record` | a series of screenshots | off for every role until the agent's owner switches it on |

## How the split works (live, B1)

- Each action has one owning tool (`crates/modules/browser/src/split.rs`). An action called on another tool, also from a
  saved script, is refused with the name of the tool that owns it now.
- A `script` step owned by another tool runs when that tool would run now without asking, or when it asks and
  a person approved this script call itself (its card or a current saved approval, `split::call_approved`);
  never when that tool is off (`crates/modules/browser/host/browser.rs` `step_permission`). A saved-script
  step is its own nested call, so only its own approval counts. Input steps run only in a
  `browser_input` script. Sign-in steps never run in any script: `browser_sign_in` `fill` types up to six fields and
  clicks submit in one call with one approval.
- The worker still runs only `browser_read` and `browser_input`: `browser_test` calls run as `browser_read`,
  `browser_sign_in` calls as `browser_input`, after the permission of the called tool was decided.
- Agents' existing settings are not changed; tools without a saved level permission follow the new defaults.

## Which browser a chat uses (live since B2a and B2b-1; only the server browser offered)

- Browser Control's setting `browser` chooses it (`crates/modules/access/src/browser_choice.rs`). Since B2b-1 it
  offers only `server`; `own` and `both` come with B2b-2. A missing setting means the server browser. Settings saved
  before a newer setting was declared get its default when they are saved again (`fill_missing_settings` in
  `crates/modules/abilities/src/catalog.rs`, called by `settings_write`, the one writer; adding an allowed site goes
  through it too). A stored value is never replaced and an unknown key is still refused.
- Under `both` a chat's own record `browser_control_chat:<sid>` picks one, read only under `both`; with no record
  the browser is unknown.
- The engine decides each shared tool (`browser_read`, `browser_input`, `browser_sign_in`, `browser_test`,
  `browser_record`) for that browser in `live_tool_decision_gated`: unchanged on the server browser; on the own
  browser never looser than the server browser and at most Auto for reading, Ask for input and sign-in, Off for the
  developer tools until own-browser permissions exist (B2b-2); unknown takes the stricter of the two.
- Tool lists (`offered_tools`, `filter_ability_entry` and its gated form) use the setting alone
  (`browser_choice::listing`), so the offered tools do not change during a chat: under `own` an off tool is not
  listed, under `both` a tool the server browser has is listed and each call is decided for its browser.
- Approvals: a call about to ask records the browser it is asked for (`pending.browser`), and it runs only while
  the chat still uses that browser (`live_tool_allowed`). A saved approval for the own browser records `browser:
  own` and an `own:` fingerprint; one without it is a server entry, so approvals saved earlier keep working; one
  browser's never matches the other's. None is saved or used while the browser is unknown. Ask does not stop a call
  in Auto-mode chats or unattended runs; that is B4's check.
- Outside agents: a browser tool is off for them unless the agent uses the server browser (until B5).
- Nothing is decided differently yet: with the server browser every call keeps its tool's own permission.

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
