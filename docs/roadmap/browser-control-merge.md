---
status: wip
covers: crates/modules/browser/src/split.rs, crates/modules/browser/src/own.rs, crates/modules/access/src/browser_choice.rs, crates/modules/access/src/saved_approvals.rs
summary: One Browser Control ability for both the server browser and the person's own browser, with development tools split out, vault sign-ins, scripts and CAPTCHA hand-over; being built in small releases, the server-browser tool split, the per-browser decision and approvals, and the shared tools driving the extension are live; the browser setting offers server, own, both and page (the browser inside the app), with a Browser switch in the chat
---

# One Browser Control for both browsers (in progress)

Being built since 2026-12-27 in small releases. Live so far: release B1 (broker task `browser-split-b1`), the tool
split below for the server browser only, and release B2a (broker task `browser-choice-b2a`), the
per-browser decision below, and release B2b-1 (broker task `browser-server-side-b2b1`), the browser setting
(live with only `server` offered), approvals kept per browser and the fill of missing settings, and release
B2b-2a (broker task `browser-own-both-b2b2a`), the shared tools driving the person's own browser, `browser_status`,
the person's browser choice for a chat and own-browser permissions, and release B2b-2b (broker task
`browser-own-both-b2b2b`), which offers `own` and `both` in the setting, the chat's Browser switch in Chat options and
the own-browser permission rows. Vault, recording and the rest of the own browser are still
planned. Today there are two abilities: Browser Control (a private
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

## Which browser a chat uses (live since B2a, B2b-1, B2b-2a and B2b-2b)

- Browser Control's setting `browser` chooses it (`crates/modules/access/src/browser_choice.rs`): `server`, `own` or
  `both`, all offered since B2b-2b. Under `both` the chat's controls (`GET /api/v3/sessions/{id}/controls`, field
  `browser`: the browser in use, who chose it and the agent's reason; null under one browser) feed the Browser row in
  Chat options (`web/chat/controls/browser/`), which calls `PUT /api/v3/sessions/{id}/browser`. The row is the `chat.browser` control (`Action::Browser`, members by default): without it the controls carry no `browser` and the route answers 403, and a joined person who sees only a part of the chat gets neither. In a chat with several people, Own always means the browser of whoever sent the message being answered (`host.actor()`), never of the person who chose it. Choosing Own with no linked browser online shows how to install the extension; the chat never falls back to the server browser. The Abilities page
  shows, under `own`, `both` or `own_server`, a row per tool for the person's own browser (`web/pages/agent/abilities/own-levels.js`)
  that saves `own_<tool>` on the selected level, or removes it for the default; sign-in offers only Off. On the server
  browser a `clear` or `submit` refusal says what to do there instead (leave `clear` out, typing adds to the field's
  text; press Enter as its own step). A missing setting means the server browser. Settings saved before a newer
  setting was declared get its default when they are saved again (`fill_missing_settings` in
  `crates/modules/abilities/src/catalog.rs`, called by `settings_write`, the one writer; adding an allowed site goes
  through it too). A stored value is never replaced and an unknown key is still refused.
- Planned (B2b-2 part 2): new agents get `own`, set when the agent is created, not by changing the declared
  default, so existing agents keep the server browser when their settings are saved.
- Under `both` a chat's own record `browser_control_chat:<sid>` picks one, read only under `both`; with no record
  the browser is unknown. The record says who chose: the person (`PUT /api/v3/sessions/{id}/browser` with
  `server`, `own` or `agent`, which removes the choice; anyone who may write in the chat) or the agent
  (`browser_status use` with its reason, refused once the person chose until they pick `agent`).
- The engine decides each shared tool (`browser_read`, `browser_input`, `browser_sign_in`, `browser_test`,
  `browser_record`) for that browser in `live_tool_decision_gated`: unchanged on the server browser. On the own
  browser by its own permission when the agent's owner set one (`own_browser_read`, ... saved on the agent's
  capability levels or in its permission map, `LiveAccess::own_browser_decision`, still through the tier, role and
  ability gates). It is worked out per level (`CapabilityLevel::for_own_browser`): a level that saved one uses it, a
  level that saved none keeps the stricter of its own server permission and the ceiling below, and the strictest
  level of the chain wins, so a level never gains from an own permission saved above it. The ladder order check
  (`order_problems`) uses the same per-level value. An `own_<tool>` in the permission map holds with no level saving
  one and only ever tightens that map's `<tool>`. With none set anywhere the own browser is never looser than the
  server browser and at most Auto for reading, Ask for input, Off for sign-in and the developer tools.
  `own_browser_sign_in` cannot be raised (refused on save) until vault fill in the own browser exists (B4).
  Unknown takes the stricter of the two.
- `browser_status` (both actions) is refused with nothing done for visitors without an account and for automations,
  webhooks, agent messages and outside agents (`browser_choice::status_refusal`), so only the person's own chat run
  sees their extension or switches their chat's browser.
- Every shared-tool call records the browser it is decided for when it is first decided, Auto ones too
  (`pending.browser`, `policy::browser_call` in the single-call and batch paths). It is refused with nothing done
  while the browser is unknown (the agent is told to call `browser_status use` or that the person can switch),
  when the chat's browser changed since, and on the own browser for visitors without an account, automations,
  webhooks, agent messages and outside agents, for `browser_sign_in`, and under `both` for a tool that is off there
  (named). It runs only while the chat still uses exactly that browser (`live_tool_allowed`, and again in the
  browser host just before it runs); a record that is not exactly `server` or `own` never runs.
- In the own browser the call becomes an extension action (`crates/modules/browser/src/own.rs`): browser_read
  tabs, open, navigate, read, scroll, close and browser_input click, type, press, by `ref`, sent as the read's number (`24`, `"24"` and `"[24]"` are all sent as 24, anything else is refused: the extension matches refs as numbers); anything else, CSS
  selectors and vault entries are refused before anything is sent. It needs extension 0.10.0; not linked, closed or
  older is reported with the next step, never replaced by the server browser. Since part 2a (broker task
  `browser-sites-merge`) its sites are Browser Control's `allow_sites` and `block_sites` (`rules::own_sites`); the
  Browser Extension ability's `sites` are no longer read anywhere (the ability was removed in part 2b). The app's own
  address and private hosts stay refused when listed, and sites allowed through `request_site` (for a conversation or
  for a person) open in the server browser and on the Browser page only. What any of them opens, Unrestricted included: [browser-sites.md](../browser-sites.md). The block list is checked when a page is opened and, because the
  queued call also lists the blocked hosts in `blocked_hosts`, by the extension at every later action, so a click
  onto a blocked host is refused too. `blocked_hosts` matches both ways, so a blocked subdomain also closes its parent
  in the own browser with an extension older than 0.14.0. `blocked_sites` (subdomains only) is sent with each call as well. Per extension version:
  below 0.14.0, `blocked_sites` is ignored, a frame from a blocked host inside an allowed page is not checked against
  the block list, and a click onto a blocked host is refused with the reason meant for the app's own address; from
  0.14.0, the extension refuses blocked hosts and frames from them with their own reason. Since broker task
  `browser-blocked-offer` the server decides `blocked_hosts` by the version of the browser that polls
  (`rules::offered_blocked_hosts`; one queued call can reach linked browsers of different versions): 0.14.0 or newer
  gets only the app's hosts there, so parents open; older ones keep the merged list. The server's refusal of a parent
  before queueing (`OwnSites::refusal`) applies only while the person has no 0.14.0 browser online; an older browser
  that then takes the call still refuses it. Consent stays per agent and site. A switch while the action
  waits for the extension withdraws it; one the extension already took reports its real result.
- Part 2b (broker task `browser-extension-removal`): the Browser Extension ability and its `browser_extension_status`
  and `browser_extension_action` tools are removed; Browser Control is the only way to the extension. `browser_status`
  lists the own browser's `sites` (allowed, refused with the reason, blocked, and allowed hosts a blocked subdomain
  closes for now), since `browser_read` `allowed_sites` answers for the server browser only. What the ability left
  on an agent (its `sites` setting, levels that load it, tool permissions and saved approvals for its tools) still
  loads and gives nothing: its tools are no longer in the catalog, so they are never offered or allowed. Linked
  devices, consents, the install page and the Manage account page never depended on the ability. The main agent and
  Browser Bot moved to Browser Control set to Own before the removal (part 2a's settings change).
- In the server browser the own-browser-only arguments are refused when given (`ref`, `tab`, `clear` or `submit`
  true, `own::server_args`), and dropped when left empty (`ref` "", `clear` or `submit` false, null), so a model that
  fills optional arguments still works there. Server typing always adds to the field's text.
- Tool lists (`offered_tools`, `filter_ability_entry` and its gated form) use the setting alone
  (`browser_choice::listing`), so the offered tools do not change during a chat: under `own` an off tool is not
  listed, under `both` a tool the server browser has is listed and each call is decided for its browser.
- Approvals: a call's approval runs only in the browser it was recorded for. A saved approval for the own browser
  records `browser: own` and an `own:` fingerprint; one without it is a server entry, so approvals saved earlier keep
  working; one browser's never matches the other's. None is saved or used while the browser is unknown. Ask does not
  stop a call in Auto-mode chats or unattended runs; that is B4's check.
- Outside agents: a browser tool is off for them unless the agent uses the server browser (until B5).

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

- **A third browser, in the app itself.** The Browser page ([browser-page.md](../browser-page.md)) runs in the person's
  own tab. The agent's tools drive it when the Browser setting is `page`, or `page_server` until the app is closed. Not built yet: `page` as a choice under Both, its own permission rows and vault sign-ins
  there.

## Order

1. Reliable extension: notice a covered control, wait for the page to change, report what changed, use tabs a link opened.
2. The merge: shared tools, the setting, permissions per browser, then the vault and development tools.
3. Scripts, "your turn" cards and CAPTCHA detection for both browsers.
