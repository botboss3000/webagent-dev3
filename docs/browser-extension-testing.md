---
status: spec
summary: Browser Extension 0.18.1, browser_test in the person's own browser - read-only page measures in Chrome and Firefox, page size, keyboard and display settings in Chrome with their undo
covers: web/browser-extension/testing.js, web/browser-extension/guard.js, web/browser-extension/core.js, web/browser-extension/driver-cdp.js, web/browser-extension/driver-dom.js, web/browser-extension/page.js, web/browser-extension/overlay.js
---

# Browser Extension: page testing (0.18.1)

`browser_test` (a development tool, off unless the agent's owner switches it on) also works in the
person's own browser from extension 0.18.1 (0.18.0 had the actions without the time limits and the restart
sweep below). **Planned:** the server still refuses every `browser_test` call to the person's browser until
Browser Control's own release lifts that per action and gates it on 0.18.1 (`own.rs`, roadmap
`browser-control-merge.md`). The extension side below is released and tested.
Overview: [browser-extension.md](browser-extension.md); other actions:
[browser-extension-actions.md](browser-extension-actions.md).

The actions take the server tool's arguments and limits (`browser_test.tool.json`). The extension checks
them before anything happens in a tab (`guard.js testRefusal`), then the same site, take-over and tab
checks as `read`, before and after. A page that moved to another address meanwhile returns nothing.

Selectors may not compare what the results leave out (`guard.js selectorRefusal`): an attribute test with
`=`, `^=` and the like is allowed only on `id`, `class`, `name`, `type`, `role`, `data-testid`, `disabled`,
`hidden`, `open` and `aria-*` other than `aria-label`, `aria-valuetext` and `aria-description`. Presence
alone (`[value]`) is fine. States that tell what a field holds (`:placeholder-shown`, `:valid`, `:invalid`,
`:in-range` and the like) are refused too, and so is any selector with a backslash, a comment (`/*`) or a
`[` inside an attribute test, since each can hide a test from the check. A class that needs an escape can be
written `[class~="md:flex"]`. Otherwise a match count could spell out a hidden field's value letter by letter.

## Read-only: Chrome and Firefox

`testing.js` runs beside `probe.js` and `describe.js` in the extension's own script world (Chrome: the
overlay world; Firefox: the content-script world), so page scripts cannot change its answers. Result shapes
match the server browser's (`crates/modules/worker/src/browser/scripts.rs`). It never returns field
values, typed text, addresses other than the page's own path, or the extension's bar. The only attribute
values it returns are an element's `id`, up to two classes, `aria-label` and `title`.

| action | returns |
| --- | --- |
| `measure` `{selector, offset, styles}` | `checks` (viewport, page overflow, rendered matches only with a `matches_cut` flag past 2000, rendered, under 44 px, outside the viewport, overflowing) and up to 20 `elements` with box, overflow and, with `styles`, 24 computed styles. Labels come from `aria-label`, `describe.js shownText` or `title`. Fields, textboxes, search boxes and comboboxes get none, and a container holding a search box or combobox goes by its `aria-label` or `title` only. Default selector: buttons, links and fields. |
| `pixels` `{points ≤ 20 or selector}` | colours from the same masked picture as `screenshot`; a point under the cover (secret fields, other sites' frames) is `masked: true` with the cover's colour `#8a8a8a`, never read; a point outside the visible page (also a selector's centre off screen) is `outside: true`, with no colour. |
| `performance` | navigation timings, paints, largest paint, layout shift, long tasks (Chrome), and `resources` as a count only. |
| `mutations` `{selector, duration_ms 100–10000}` | counts of added and removed nodes, attribute and text changes, attribute names (never values) and the busiest elements by tag, id and two classes. |
| `animations` `{selector}` | up to 20 running animations and transitions: name, target, state, timing, progress. |

`measure` and `mutations` see the top document only; on a page with frames the result says how many
were left out (`frames_not_included`). Every match count is of rendered elements only.

`preview` is refused with the reason: it shows the conversation's own pages in the server browser.

## Page settings: Chrome only

`screen_size` (the server's presets: phone 390×844, phone_small 360×640, tablet 768×1024, all at scale 2
with touch; desktop 1280×900 and desktop_wide 1440×900 at scale 1), `keyboard` `{height 0–600}` (needs a
touch size; Android style: the screen gets shorter by the keyboard's height, 0 closes it and gives back the
size) and `display_preferences` `{color_scheme, reduced_motion}`. They use four debugger commands, each
listed with its reason in `guard.js`: `Emulation.setDeviceMetricsOverride`, `clearDeviceMetricsOverride`,
`setTouchEmulationEnabled` and `setEmulatedMedia`. No new permission. Firefox gives extensions none of
this, so it refuses them with the reason (the person can resize the window or switch dark mode).

- One record per agent tab in session storage (`emulation`): settings stack, and one undo puts the tab back
  as it was before the first. The record is written before the first command. Afterwards the tab is checked
  again: the person took over, the record was undone meanwhile, the tab left the site, or a command failed.
  If any of these happened, the page is put back and the action answers that the setting was not kept.
- Each of the four commands has 5 s to answer. A setting whose command runs out of time is not kept and
  goes the undo way; since Chrome may still carry the late command out, the tab takes no new setting until
  a clear sent after it has succeeded.
- An undo marks the record and keeps it until the page is back, and the bar says "Putting the page back"
  meanwhile. A failed or timed-out undo is tried again at the next sweep (every 30 s) and the next action;
  until then results carry `settings_not_undone`, and no new setting is made in that tab. The undo does
  not ask whether the extension thinks the tab is attached: a closed tab, or Chrome's own answer that the
  debugger is not attached, counts as put back; any other error is a failed undo. Two undos at once are harmless:
  changes to the records run one at a time. A setting whose record was undone during the
  final checks is not kept either.
- When the person takes over, the pause is set first (no input goes out), then every record is marked and the
  undo started, each tab on its own and not waited for; then the bars are repainted and the person is
  answered within 1 s, so a tab that does not answer holds up neither the take-over nor the other tabs.
  The bar's setting label is never waited for either: label calls go out in order per tab, each given at
  most 1 s. One clear per tab runs at a time; another undo meanwhile joins it. A page too busy to take the clear (a long
  script) gets one retry 5 s later, only while that record is still marked for undo, then the sweep's.
- A new background (Chrome stops an idle one; the alarm starts the next) first puts back whatever the
  previous one left, with the reason "the extension restarted", before its first action; the first poll
  waits for it at most 5 s. In a tab no longer the agent's it only clears the extension's own settings.
  Chrome keeps the old background's debugger link to the tab, and the new one goes on using it: an attach
  refused as "another debugger" is taken as the extension's own only when a harmless command is accepted.
- Also undone when the tab
  leaves the agent's sites or tabs, after 5 minutes without an action in that tab (the check waits for a
  running action), and when the browser is unlinked. Chrome drops the settings itself when the debugger
  detaches (measured: size, touch and dark mode all back at once). The next result of any action in that tab
  (a `browser_read` too) carries the reason in `settings_undone`. It is forgotten only once such a result
  went out; a closed tab's entry is dropped.
- While a setting is on, the bar names it ("Phone size 390×844, Dark mode"). The name shrinks first at
  phone width, so Take over always stays whole on the screen.

## Tests

- `guard.test.mjs`: arguments and limits, escaped and unescaped attribute selectors, points outside the
  page, Firefox's refusals, stacking and the one undo, the keyboard's height, pixels under the cover, the
  four commands and the reason before each, the take-over order, and every undo path wired.
- Stub-driver race checks (run by hand, not in the build checks): a take-over during each command, each
  command failing, the tab leaving the site, three undos at once, a setting command that does not answer, a
  late clear landing after a retry, a take-over with two tabs where one hangs (the other is back at once),
  "not attached" against other errors, and the restart sweep running once.
- End to end in a separately started headless Chrome with its own profile and the real build, pointed at
  a stand-in server and fitted with a test-only hook after each command (run by hand): every action and
  undo path checked by `innerWidth`, `innerHeight`, `devicePixelRatio`, touch, colour scheme and reduced
  motion; a take-over and a failure at each command; a failed undo retried at the next read; a command
  that answers only after 7 s; and a stopped background whose successor put the page back and said so.
- `describe.browser.test.mjs` passes with the extension's own phone setting on (scale 2, touch).
- Firefox ran `testing.js` in a page with the same result shapes; the Firefox add-on itself has not run
  these actions.

## Where the code is

- `web/browser-extension/testing.js`: the read-only measures in the page.
- `web/browser-extension/guard.js`: argument and selector checks, presets, settings state, pixel sampling.
- `web/browser-extension/core.js`: the actions, the undo records, the sweeps and the take-over.
- `web/browser-extension/driver-cdp.js`: the Chrome commands with their time limit, and the attach.
- `web/browser-extension/driver-dom.js` and `page.js`: the Firefox side.
- `web/browser-extension/overlay.js`: the bar's setting label.
