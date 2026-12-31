---
id: ui_theming
title: UI theming and surfaces
when_to_use: Use before changing this app's colours, the palette, dark or light mode, borders, edge fades, scroll corners, bottom-pinned bars or mobile keyboard reactions.
default_mode: on_request
examples: change the app's colours; fix light mode; fade the edges of a scrolling row; hide the footer while the keyboard is open
keywords: theme, palette, dark, light, border, mask, fade, keyboard, kb-open
minimum_access: registered
---

# Theming and surfaces

## Theming — one palette drives the whole app (dark AND light)

Every new UI feature in `web/` **must be tested and visually correct in both dark mode and light mode** before it is considered done. Themes toggle via `body.light-mode`; all theme colours live as CSS variables in **`web/shell/tokens.css`**. (`web/shared-assets/shared/css/design-system.css` is an older copy that only the setup page loads; a few older names, such as `--brand-rgb` and `--purple`, are still set in `web/components/page-compat/page-compat.css`.)

### The palette is the single source of truth — re-theming is a one-file edit

`tokens.css` is layered:

1. **Base colours**, once for dark (`:root`) and once for light (`body.light-mode`): the page (`--bg-0`), the ink (`--own-ink`), the body text a step softer (`--own-text`, which is `--fg-1`) and the brand (`--brand`), with the mix strengths (`--palette-*`), the fixed status hues (each with an `-rgb` triple) and the shadow ink.
2. **Computed colours (the PALETTE block — don't edit to re-theme)**: every other surface, border, text and accent colour (`--bg-elev`, `--border`, `--fg-3`, `--accent`, `--accent-soft` …) is mixed from the bases, on the page and again inside every `data-palette` element; the mixes move toward `--mix-ink` (the full ink), not the softer text.
3. **Sizes**: spacing (`--space-*`), corners (`--r-*`), elevation (`--elevation-*`) and fonts (`--font-sans` starts with Lexend, vendored under `web/vendor/fonts/lexend/`).

Dark and light are **independent palettes** (v3 ships a monochrome black/white
pair; there are no preset themes such as Ocean/Amber).

**Rules:**

1. **Never hard-code a brand/scheme colour** (hex or rgb) in CSS, inline styles, HTML attributes, or JS templates — reference the token. Backgrounds: `--bg-0/1/2`, `--bg-elev`, `--bg-elev-2`, `--bg-tint` · Borders: `--border`, `--border-soft`, `--border-strong` (colour); width always `var(--border-width)` · Text: `--fg-1`…`--fg-4` · Brand/semantic: `--accent` (= `--brand`), `--accent-soft/-mid/-line`, `--purple`, `--success`, `--warning`, `--danger`; opacities via the `-rgb` triples.
2. **Never write `var(--foo, #darkhex)` fallbacks** — a literal dark hex silently breaks light mode; add missing variables to the palette.
3. **A new theme-sensitive colour goes in BOTH theme blocks of `tokens.css`**, or in its PALETTE block when it can be mixed from the bases (+ `-rgb` triple if alpha needed) — never sprinkled through feature code.
4. **Verify before pushing:** toggle `body.light-mode` and confirm legibility in both modes.

### The app wears the open chat's colours

The base colours on `<body>` follow the agent open in the chat panel (`web/shell/app-palette.js`,
`docs/web-chat-config.md` "The app follows the chat"), so any hue can sit behind a page, not only
grey. Use tokens for every colour, and `--on-accent` for text or icons on an accent or brand fill
(never `#fff` or `--bg-0`). Check a coloured agent as well as the default one.

### Backgrounds are boot-only

Backgrounds live under `web/boot/background/` (`_engine/` plus `aurora`,
`bullet-grid`, `particles`, `stargaze`) and play during boot only; see
`web/README.md`. There is no persistent background, no per-theme background
picker, and no admin Appearance panel in v3. Light/dark/system is chosen by the
account-menu / mobile-footer theme switch and saved per browser
(`web/components/appearance/appearance.js` and the shell in `web/shell/shell.js`); the boot curtain fades into it.

### Global border control (one knob for colour · thickness · on-off)

Write every **neutral container / table / divider border** as `var(--border-width) solid var(--border)` (or `-soft` / `-strong`). Then: **recolour** = `--border`/`-soft`/`-strong` in CSS; **thickness** = `--border-width` (default `1px`); **all off** = width `0`. Edit surface: `web/shell/tokens.css`. (The v2 Appearance editor and its border JSON settings no longer exist in v3.)

Rules: (1) a neutral border's width is `var(--border-width)`, never a literal px — a hard-coded `1px` opts out of the thickness/off control. (2) Accent/semantic borders (focus rings, hover/active highlights, error/drag outlines, status borders, spinner rings) are deliberately **not** wired to this — leave them. (3) Colour-only exceptions: the floating-glass surfaces in `web/boot/boot.css` (`#main-panel`, chat pill family, bubbles, `#chat-header`) keep a translucent `color-mix(currentColor)` border *colour* but **do** read `var(--border-width)`.

### Known self-contained palette exceptions

Not driven by the global scheme — edit these too in a full re-skin: **boot
backgrounds** own bespoke values in their CSS under `web/boot/background/`;
terminal ANSI colours follow the terminal component, not the palette.

### Theming summary

The v2 Appearance panel, per-user themes, preset chips and the
`/api/v1/auth/ui-config` → `appearance.js` pipeline no longer exist in v3;
theming is the per-browser light/dark/system switch above. The **graduated
neutrals remain derived, not editable** — `--bg-1`, `--border-soft`, `--fg-2`,
etc. are `color-mix` functions of the **6 raw neutral knobs** (`--bg-0`,
`--bg-elev`, `--bg-tint`, `--border`, `--fg-1`, `--fg-3`); derive any new
neutral step the same way, never hard-code a neutral hex.

## Edge fades over a dynamic/themed background — mask, never a colour

When a scrolling strip needs its edges to **fade out**, **fade the content with a CSS alpha mask — never paint a coloured gradient.** Over the app's live, moving backgrounds a guessed gradient colour shows as a mismatched rectangle; a mask paints no colour and always matches. Pattern: (1) **transparent affordances** over the edge (`background: none`, glyph colour from a design-system var); (2) a **`mask-image` linear-gradient on the scroller itself** (`transparent → #000` over the fade width), only on sides that can still scroll. The shared carousel (`web/components/carousel/`) owns sideways fades and chevrons for control rows; up and down, see the masks in `web/chat/controls/context-summary/context-summary.css`.

**Vertical scrollers fade by themselves.** The shared scrollbar (`web/components/scrollbars/`) fades every vertical scroller at its top and bottom while content lies past that edge, so add no mask of your own. It keeps a pinned bar whole (a sticky table head, the save pill) and leaves out boxes that paint their own background, frame or shadow. Turn it off with `data-wa-fade="off"` on the scroller or anything around it, or for a whole page with `scrollFade: false` in its `meta`; `data-wa-fade="on"` asks for it on a painted vertical box. Sideways scrollers use the shared carousel instead; the shared data table has no side fade.

**Every horizontal row of controls that can overflow uses the shared carousel — never an invented affordance.** Use `makeCarousel(strip)` in `web/components/carousel/carousel.js`; its defaults turn on both the 32 px alpha fade on the side that can still scroll and the transparent chevron over that fade (`background: none`, `border: none`, glyph from `--fg-2` → `--fg-1` on hover). `fade: false` and `chevrons: false` turn either off independently (the File Manager tab bar keeps its own tab-style prev/next buttons with both off). The chevron box follows the row height (clamped 28–44 px) with a 22 px inline-SVG glyph from `web/components/icon/icon.js`, so it reads at chip scale rather than as a small mark. Three rules keep it stable and honest: (1) the chevrons are **absolutely positioned** in the carousel wrapper beside the strip, never flex items that consume width — an arrow that changes the scroller's width re-creates overflow, so the end arrow never disappears and one tap never reaches the end, and the wrapper keeps them outside the strip's mask; (2) the mask goes on the element that **actually scrolls**, identified by `scrollWidth > clientWidth`, not on every zone in the row, or a fully fitting control fades for no reason; (3) visibility comes from scroll position (`scrollLeft` vs `scrollWidth - clientWidth`) and is recomputed on scroll, resize and rebuild, so an arrow exists only while that direction still has content. Do not reserve empty arrow slots, and do not rely on a native drag as the only affordance: dragging a row below a focused composer is what dismisses the mobile keyboard. The carousel's wheel handling takes only horizontal-dominant gestures; vertical wheel and trackpad input passes through to the page. Chat composer scroll rows, Builds card tabs and steps, chat action rows, the rich-text toolbar and widget suggestions all use it.

## Pinned rounded scroll corners — mask, reveal the background

For rounded corners that **stay put while content scrolls**, mask the scroller itself: an alpha mask (`mask-composite: add` union) that knocks out only its four outer corners. The scroller stays full-width and the corners reveal the real background, so no corner is painted in a guessed colour.

## Bars pinned to the bottom edge — `--page-pad-bottom`

A sticky bar on a page's bottom edge stops at the
page scroller's bottom padding, leaving a gap with content showing below it. The shell's scroller
(`.content-body` in `web/shell/shell.css`) publishes that padding as **`--page-pad-bottom`** (0 on
edge-to-edge pages); give the bar `bottom` and `margin-bottom` of `calc(-1 * var(--page-pad-bottom, 0px))`
so it touches the edge, also at the end of the page; never measure the padding from JavaScript, since the
bar may appear before its page is attached. For a page saved as a whole, reuse the save pill
(`web/components/save-pill/`), which floats at the bottom right with the changes, Save and, where a page
has one, the member level; never build another bar for that.

## Mobile soft keyboard — `body.kb-open`

On mobile-width viewports, when the visual viewport is meaningfully shorter than the layout viewport **and** an editable field holds focus, the viewport tracker in `web/shell/viewport.js` sets **`body.kb-open`** (never on desktop). Use it to hide bottom-docked clutter while the keyboard is up — The shell's own `body.kb-open` rules are in `web/shared-assets/shell/app.css`. Scope any new reaction to the page's own selectors.

Design history: the former v2 theming design-history docs were deleted 2026-11-24;
no v2 appearance guidance applies.
