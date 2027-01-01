---
id: ui_layout
title: UI layout, mobile and controls
when_to_use: Use before changing this app's UI layout, buttons or controls, touch and focus behaviour, or when investigating how an element looks or lays out on phone or desktop.
default_mode: on_request
examples: add a button to the page; fix the layout on mobile; the keyboard hides when I touch the row below the composer; check the chat panel on phone width in the browser
keywords: ui, button, layout, mobile, focus, tap, haptics, border, keyboard, composer
minimum_access: registered
---

# UI layout, mobile and controls

Frontend guidance for the v3 interface; it grants no tool permissions. Ship UI
source through the broker task workflow. Before a browser journey, resolve its
registered route and navigate straight to it. Other topics: `ui_design` lists them.

## The UI lives in `web/`

`web/` holds the UI, served at `/web/...`. Read `web/README.md` before working there: pages
carry their own styles, `web/admin/` is administrator-only, and a page's files live in
`web/pages/<id>/` (`web/admin/pages/<id>/` for an administrator page).

Cache stamps: never edit a `?v=` stamp or `WEB_ASSET_VERSION`. Source keeps `?v=dev`; the
broker sets each stamp to its file's content hash at release, and stamped release files are
cached as immutable. A new file linked from `web/index.html` gets `?v=dev`.

## Mobile and desktop, one layout

Most use is on a phone. Every UI change must work at phone width (about
360–412 CSS px) and at desktop width with one shared layout. Put controls and
help text below their heading rather than beside a fixed label column, let rows
wrap rather than shrink inputs, and keep text and buttons inside their
container. Check both widths in a browser before release and report both. A new control or
behaviour gets a browser fixture (`*.browser.test.mjs`) in the same `web/` folder
that fails without the change; run it with `build_release check=ui_test`. Test
dark and light themes too.

### Investigate presentation and layout

Use this workflow for any visual property: dimensions, spacing, position,
alignment, opacity/transparency, backgrounds, borders, radius, shadows,
typography, visibility, stacking, responsive behavior, and interaction states.
These examples do not limit the properties or elements you can investigate.

1. Identify the element, requested properties, and relevant surfaces, themes,
   roles, breakpoints, and states from the request and existing context.
   Ask only when ambiguity changes the answer; continue independent inspection.
2. Locate the owning feature and actual renderer/style consumer. Read the
   configuration it references alongside source text. Check each value's own
   status and truncation before relying on it; another value's truncation does not
   erase a complete value.
   Unset overrides inherit according to the verified merge rules.
3. Collect related requested values together. Search the owning file for the
   setting, then read its complete bounded section. Follow a next page only when
   it contains remaining evidence. Reuse successful results; repeat a read only
   for changed/stale input, a named missing field, or insufficient output bounds.
4. Distinguish current configuration, shipped defaults, effective merged settings,
   and rendered/computed behavior. Trace applicable profiles, CSS variables,
   cascade, inherited styles, units, layout constraints, and fallback rules as
   needed. The live file's description alone does not establish factory defaults.
5. Use a registered browser journey when computed layout or state is needed to
   answer the request. A source/configuration question can be answered from
   verified reads; do not require screenshots or UI mutations for every lookup.
6. Answer every requested property with its controlling path/key or selector,
   verified value, and plain-language effect, including units and state/surface
   scope. Separate established facts from unresolved effective behavior.
   Continue available reads instead of ending with an acknowledgment or claiming
   an already-returned value is unavailable. If blocked, identify the exact
   missing evidence and concrete blocker.

### Tap highlight and focus

- Make the browser's native tap highlight transparent with
  `-webkit-tap-highlight-color: transparent` on shared control primitives.
  The property inherits, but check nested controls and menus moved to
  `document.body`; they need the same guidance on their own root.
- Remove only the native tap wash. Preserve keyboard `:focus-visible` outlines,
  intentional hover/pressed feedback, selected state, disabled styling, and
  error or destructive-action indicators.
- Prefer shared styles and tokens to duplicated page-specific overrides. Apply
  changes to v3-owned assets through the protected task workflow; bundled shared
  UI and v2 remain read-only inputs.

### Opening and closing

Anything that opens, slides or unfolds uses the app's shared motion, never its own numbers: styles take
`--motion-open`, `--motion-close` and `--motion-ease`, scripts `motion()` and `unfold(body, open)` from
`web/components/motion/motion.js`. Switch it off under reduced motion (`docs/motion.md`).

### Optional touch haptics

- On a completed, enabled touch activation, request one brief pulse with
  `requestTouchVibration(event)` from `web/components/vibrate/vibrate.js` where available.
  Config: `config/ui/vibrate.json` -> `enabled`, `duration_ms` (milliseconds); loaded
  once per page and adopted on reload. Call from the user interaction
  handler before asynchronous work. Treat this as a request, not proof that
  hardware vibrated.
- Detect touch from the click's `pointerType`. For older touch-generated mouse
  events, a coarse-pointer media query is a fallback. Suppress zero-detail
  keyboard/programmatic clicks; mouse and keyboard interaction must stay quiet.
- Feature-detect the method. A missing API, a false return, or an exception must
  leave the action working normally. Do not simulate unsupported haptics with
  hidden inputs, permission changes, or browser-specific workarounds.
- Do not pulse on rendering, automatic updates, focus, typing, search-field
  taps, scrolling, dragging, disabled/inert controls, or denied actions.
- Use one shared feedback helper or an owned delegated listener when performing
  the button rollout. Avoid duplicate pulses from nested buttons and containers.
  Capture may be needed before action handlers stop propagation or detach a
  menu; assign one owning surface per event and remove listeners on teardown.
- Keep existing activation, authorization, confirmation, and cancellation
  behavior intact. Haptics never constitute approval or successful completion.

### Borders and connected surfaces

- A control designed with an outline keeps a visible, theme-appropriate outline
  before and after activation, including lingering mobile hover. Never make a
  closed outlined control's border transparent merely because it is hovered,
  pressed, focused, or was previously expanded.
- Preserve the intended appearance of explicitly borderless variants. Do not
  globally erase outlines or mask selected, warning, error, or disabled states.
- Use the existing border tokens and shared primitives. A session-selector-like
  chip should return to the same normal border treatment as its adjacent plus
  button after closing.
- A connected expanded menu may omit only the shared interior edge while open.
  Scope that exception to the expanded state. Restore the closed border for
  every close path: trigger tap, outside click/tap, selection, Escape,
  programmatic close, remount, or interruption.
- Keep state-dependent corner shapes compatible with configured sizing. A pill's
  rounded end has radius half its rendered height. When it joins a menu, shorten
  the joining corners to quarter circles and continue straight side borders from
  the tangents, reversing the cap for an upward-opening menu.
- Do not let an inline `!important` radius defeat expanded-state CSS. Use a
  state-controlled variable or another deliberate override. If control or icon
  sizes change, keep their geometry and centering calculated from rendered sizes.

### Diagnosing focus and scroll bugs without a release

The chat transcript has an opt-in trace. Ask the user to run
`localStorage.setItem('webagent.debug.focus', '1')` in the browser console and reload:
the console then logs `[focus-debug]` lines for each transcript scroll (old and new
position, with the calling code), each blur (the element that lost focus, where focus
went, and whether it was still in the page) and each removed row that held a field. It
names elements only, never message text. Ask the user to reproduce the bug and paste
those lines; `localStorage.removeItem('webagent.debug.focus')` turns it off. Do not
release temporary logging for this.

### Verification before release

- Check default, hover, pressed, keyboard focus, expanded, closing, and restored
  states. Exercise repeated open/close cycles and every relevant dismissal path.
  Test dark and light themes, desktop input, and mobile touch.
- Configure a real mobile layout viewport in fixtures: include the viewport
  meta tag as well as device width and touch emulation. Assert the actual CSS
  viewport and `hover: none` / `pointer: coarse` media states. A narrow desktop
  screenshot alone does not reproduce persistent touch hover.
- Compare computed border width/style/color and all four closed edges against
  the intended normal control. Check connected menu seams and tangent geometry.
  Visually inspect the result after closing and after reload.
- Verify exactly one vibration request per eligible tap, including nested and
  portaled controls. Check absent, rejected, and throwing API cases; verify no
  pulses for mouse, keyboard, typing, or disabled controls, and test teardown.
- Mocks/emulation prove event handling, not physical vibration. Test a supported
  physical phone when available and state that limitation when unavailable.
- Capture source inputs before checks and confirm they are unchanged afterward.
  Use the broker's reviewed release and healthy-runtime workflow. Guidance edits
  do not authorize a button rollout; perform that rollout only when requested.

### Current reference implementation

The shared chat rollout applies these defaults through `web/chat/widget/window.js`,
`web/chat/chat.css`, and `web/chat/widget/window.css`,
using `web/components/vibrate/vibrate.js` and the central `config/ui/vibrate.json` configuration.
The panel owns dynamic controls and body portals; widget chrome registers its
own roots. External hosts receive only validated configuration through the
existing source/origin/channel-bound iframe bridge and request pulses locally.
Composer control placement comes from `config/web/chat/chat-footer.json`,
laid out by `web/chat/composer/composer.js`. The rollout covers chat controls; unrelated application pages retain their own
interaction wiring.

The public `web/chat/widget/window.js` module may import only the other launcher files in
`web/chat/widget/` (`launcher-look.js`, `launcher-icons.js`): the external embed host imports
these assets directly, and no other module is served to websites. Inject the shared synchronous
feedback callback into its shell/launcher APIs. Pass only validated UI settings
through the existing iframe bridge; never forward vibration requests across it.

Browser references:
[Tap highlight](https://developer.mozilla.org/en-US/docs/Web/CSS/Reference/Properties/-webkit-tap-highlight-color),
[Vibration API](https://developer.mozilla.org/en-US/docs/Web/API/Navigator/vibrate).
