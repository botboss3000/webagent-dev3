// Applies the grouped chat appearance (chat-shell.json `appearance`, docs/web-chat-config.md
// "Grouped appearance") to a chat host: --ap-* custom properties on the host plus one rule sheet
// scoped to it. A null key writes nothing, so today's look stays until a key is set.
//
// Colour: each group's colour is its own `color` or the theme base (else the page), moved by
// tone.shift in OKLCH lightness in the raised direction (lighter in dark, darker in light).
// Borders are the fill moved a further theme.border_shift. `auto` ink is pure CSS: black on a
// light fill, white on a dark one, judged on the painted colour.
//
// Panels opened outside the chat (popovers, dialogs, chip popups appended to <body>) take the
// look of the chat the person was interacting with: see adoptPortal below.

import { isLightTheme } from '../chat-config/chat-config.js';

const TONES = {
  page: '--bg-0', elev: '--bg-elev', tint: '--bg-tint', tint_2: '--bg-tint-2',
  tint_strong: '--bg-tint-strong', accent: '--accent', accent_soft: '--accent-soft', danger: '--danger',
};

const FONT_STACKS = {
  system: "-apple-system, BlinkMacSystemFont, 'Segoe UI', Roboto, 'Helvetica Neue', Arial, sans-serif",
  inter: "'Inter', -apple-system, BlinkMacSystemFont, 'Segoe UI', Roboto, sans-serif",
  serif: "Georgia, 'Times New Roman', Times, serif",
  rounded: "system-ui, -apple-system, 'Segoe UI', Roboto, sans-serif",
  mono: "'JetBrains Mono', ui-monospace, SFMono-Regular, Menlo, Consolas, monospace",
};

const DEFAULT_BORDER_SHIFT = 0.08;

// Selectors per group. misc lists the panel roots that paint from --ap-misc-* (task 1a/1b).
const COMPOSER = '.composer-surface';
const CONTROLS = '.composer-btn';
const SEND = '.composer-btn-send';
const BUBBLES = { agent: '.bubble-agent', user: '.bubble-user' };
const MISC = ['.popover', '.chat-action', '.sub-chip-menu', '.session-dropdown-menu', '.chat-activity-panel',
  '.chat-activity-bar', '.chat-zoom-chip', '.message-full-view', '.message-confirm', '.v3-shared-chat-panel',
  '.notice-card', '.wa-confirm-panel', '#chat-sub-header .sub-chip'].join(',');
const ACTIVE = '[aria-pressed="true"],[aria-selected="true"],[aria-checked="true"]';

// Every property this module writes, so a later apply (or a portal copy) can clear and copy them.
const VARS = ['--accent', '--font-sans', '--bubble-radius', '--ap-composer-radius', '--ap-radius-inner',
  ...['misc', 'composer', 'controls', 'send', 'agent', 'user'].flatMap((g) => [`--ap-${g}-fill`, `--ap-${g}-ink`]),
  '--ap-misc-border', '--ap-misc-shadow', '--ap-misc-backdrop', '--ap-misc-radius'];

const isObject = (value) => Boolean(value) && typeof value === 'object' && !Array.isArray(value);
const num = (value) => (typeof value === 'number' && Number.isFinite(value) ? value : null);

function colour(value, dark) {
  const side = isObject(value) ? (dark ? value.dark : value.light) : value;
  if (typeof side !== 'string') return null;
  if (TONES[side]) return `var(${TONES[side]})`;
  return /^#([0-9a-f]{3,4}|[0-9a-f]{6}|[0-9a-f]{8})$/i.test(side) || /^(rgb|hsl)a?\([0-9.,%\s/-]+\)$/i.test(side) ? side : null;
}

// Raised: away from the page, so lighter in the dark theme and darker in the light one.
function shifted(source, shift, dark) {
  if (!shift) return source;
  const step = dark ? shift : -shift;
  return `oklch(from ${source} calc(l + ${step}) c h)`;
}

const autoInk = (fill) => `oklch(from ${fill} clamp(0, (0.62 - l) * 1000, 1) 0 0)`;

function inkOf(ink, fill, dark) {
  if (ink === null || ink === undefined || ink === 'auto') return fill ? autoInk(fill) : null;
  if (ink === 'inherit') return null;
  if (ink === 'theme') return 'var(--fg-1)';
  return colour(ink, dark);
}

function shadowOf(level) {
  if (level === 0) return 'none';
  if (!Number.isInteger(level) || level < 0 || level > 4) return null;
  return `var(--elevation-${level}-ambient), var(--elevation-${level}-drop), var(--elevation-${level}-contact)`;
}

function backdropOf(shape) {
  const parts = [];
  if (num(shape.blur_px) !== null) parts.push(`blur(${shape.blur_px}px)`);
  if (num(shape.saturate) !== null) parts.push(`saturate(${shape.saturate})`);
  return parts.length ? parts.join(' ') : null;
}

const withAlpha = (fill, alpha) => (fill && num(alpha) !== null && alpha < 1
  ? `color-mix(in srgb, ${fill} ${Math.round(alpha * 100)}%, transparent)` : fill);

/* The resolved values for one group: fill and ink, null when the config leaves the group alone. */
function groupPaint(group, theme, dark) {
  const own = colour(group?.color, dark);
  const base = colour(theme?.base, dark);
  const shift = num(group?.tone?.shift);
  if (!own && !base && shift === null) return { fill: null, ink: colour(group?.ink, dark) };
  const fill = shifted(own || base || 'var(--bg-0)', shift || 0, dark);
  return { fill, ink: inkOf(group?.ink, fill, dark) };
}

let sequence = 0;

/** Writes the appearance onto `host` (a mounted chat). `appearance` may be null: clears it. */
export function applyChatLook(host, appearance) {
  if (!host) return;
  const dark = !isLightTheme(host);
  host.dataset.apLook ||= `c${++sequence}`;
  const scope = `[data-ap-look="${host.dataset.apLook}"]`;
  host._chatLook = appearance || null;
  for (const name of VARS) host.style.removeProperty(name);
  const set = (name, value) => { if (value !== null && value !== undefined && value !== '') host.style.setProperty(name, value); };
  const rules = [];
  const rule = (selector, body) => rules.push(`:is(${scope} :is(${selector}), :is(${selector})${scope}) { ${body} }`);
  const look = isObject(appearance) ? appearance : {};
  const theme = isObject(look.theme) ? look.theme : {};
  const shape = isObject(theme.shape) ? theme.shape : {};

  set('--accent', colour(theme.accent, dark));
  if (FONT_STACKS[theme.font?.family]) set('--font-sans', FONT_STACKS[theme.font.family]);

  // misc: every panel, popover, frame and transcript card.
  const misc = isObject(look.misc) ? look.misc : {};
  const miscShape = { ...shape, ...(isObject(misc.shape) ? misc.shape : {}) };
  const miscPaint = groupPaint(misc, theme, dark);
  if (miscPaint.fill) {
    set('--ap-misc-fill', withAlpha(miscPaint.fill, miscShape.fill_alpha));
    set('--ap-misc-ink', miscPaint.ink);
  }
  const borderShift = num(theme.border_shift) ?? DEFAULT_BORDER_SHIFT;
  if (miscShape.border === 'none') set('--ap-misc-border', 'transparent');
  else if (miscPaint.fill) set('--ap-misc-border', shifted(miscPaint.fill, borderShift, dark));
  set('--ap-misc-shadow', shadowOf(miscShape.elevation));
  set('--ap-misc-backdrop', backdropOf(miscShape));
  const radius = num(miscShape.radius_px);
  if (radius !== null) {
    set('--ap-misc-radius', `${radius}px`);
    // Inner corners follow the panel: concentric (outer less the panel's inner spacing) by default,
    // or outer × inner_scale. Pills keep their half-height rule.
    const scale = num(shape.inner_scale);
    set('--ap-radius-inner', scale !== null ? `${Math.round(radius * scale)}px` : `max(0px, calc(${radius}px - 8px))`);
  }
  if (miscPaint.ink) rule(MISC, 'color: var(--ap-misc-ink);');
  const miscSize = num(misc.font?.size_px);
  if (miscSize !== null) rule(MISC, `font-size: ${miscSize}px;`);

  // Composer, its controls and send: painted through their [data-surface] rule, so the group value wins.
  const groups = [
    ['composer', look.composer, COMPOSER],
    ['controls', look.composer_controls, CONTROLS],
    ['send', look.composer_controls?.send, SEND],
    ['agent', look.messages?.agent, BUBBLES.agent],
    ['user', look.messages?.user, BUBBLES.user],
  ];
  for (const [name, group, selector] of groups) {
    if (!isObject(group)) continue;
    const paint = name === 'send'
      ? { fill: colour(group.color, dark), ink: inkOf(group.ink, colour(group.color, dark), dark) }
      : groupPaint(group, theme, dark);
    if (paint.fill) {
      set(`--ap-${name}-fill`, paint.fill);
      rule(selector, `background-color: var(--ap-${name}-fill) !important;`);
    }
    if (paint.ink) {
      set(`--ap-${name}-ink`, paint.ink);
      rule(selector, `color: var(--ap-${name}-ink) !important;`);
    }
    const own = isObject(group.shape) ? group.shape : {};
    const r = num(own.radius_px);
    if (r !== null) {
      if (name === 'composer') set('--ap-composer-radius', `${r}px`);
      else if (name === 'agent' || name === 'user') rule(selector, `border-radius: ${r}px;`);
      else rule(selector, `border-radius: ${r}px !important;`);
    }
    const shadow = shadowOf(own.elevation);
    if (shadow) rule(selector, `box-shadow: ${shadow} !important;`);
    const backdrop = backdropOf(own);
    if (backdrop) rule(selector, `-webkit-backdrop-filter: ${backdrop}; backdrop-filter: ${backdrop};`);
    if (own.border === 'none') rule(selector, 'border-color: transparent !important;');
    const size = num(group.font?.size_px);
    if (size !== null) rule(selector, `font-size: ${size}px;`);
    if (FONT_STACKS[group.font?.family]) rule(selector, `font-family: ${FONT_STACKS[group.font.family]};`);
  }
  const themeSize = num(theme.font?.size_px);
  if (themeSize !== null) rules.unshift(`${scope} { font-size: ${themeSize}px; }`);

  // States: hover and pressed shift the control's own colour; active mixes in the accent.
  const states = isObject(theme.states) ? theme.states : {};
  const hover = num(states.hover?.shift);
  const pressed = num(states.pressed?.shift);
  const mix = num(states.active?.accent_mix);
  const step = (value) => (dark ? value : -value);
  const own = `var(--ap-controls-fill, var(--surface-fill, transparent))`;
  if (hover) rules.push(`@media (hover:hover) { ${scope} ${CONTROLS}:hover:not(:disabled) { background-color: oklch(from ${own} calc(l + ${step(hover)}) c h) !important; } }`);
  if (pressed) rule(`${CONTROLS}:active`, `background-color: oklch(from ${own} calc(l + ${step(pressed)}) c h) !important;`);
  if (mix) rule(ACTIVE, `background-color: color-mix(in oklab, var(--accent) ${Math.round(mix * 100)}%, ${own}) !important;`);

  let sheet = document.getElementById(`ap-look-${host.dataset.apLook}`);
  if (!sheet) {
    sheet = document.createElement('style');
    sheet.id = `ap-look-${host.dataset.apLook}`;
    document.head.append(sheet);
  }
  sheet.textContent = rules.join('\n');
  // The shared notification area belongs to the chat: it takes the look whenever it is applied.
  const notices = document.getElementById('app-notifications');
  if (notices) copyLook(host, notices);
  watchPortals();
}

function copyLook(host, element) {
  element.dataset.apLook = host.dataset.apLook;
  for (const name of VARS) {
    const value = host.style.getPropertyValue(name);
    if (value) element.style.setProperty(name, value);
    else element.style.removeProperty(name);
  }
}

let watching = false;
let lastTarget = null;

/* A panel appended to <body> while the person was using a chat takes that chat's look, so
   popovers, dialogs and chip popups match it; the same shared panel elsewhere keeps the app look. */
function watchPortals() {
  if (watching || typeof MutationObserver === 'undefined') return;
  watching = true;
  const remember = (event) => { lastTarget = event.target instanceof Element ? event.target : null; };
  document.addEventListener('pointerdown', remember, true);
  document.addEventListener('focusin', remember, true);
  document.addEventListener('keydown', remember, true);
  new MutationObserver((records) => {
    const host = lastTarget?.closest?.('[data-ap-look]');
    if (!host || !host.isConnected) return;
    for (const record of records) {
      for (const node of record.addedNodes) {
        if (node instanceof HTMLElement && !node.dataset.apLook && !node.dataset.chatMount) copyLook(host, node);
      }
    }
  }).observe(document.body, { childList: true });
}
