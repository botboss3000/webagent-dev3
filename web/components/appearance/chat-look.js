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
import { fontStack } from './fonts.js';
import { imageStyles, shadowList } from './appearance.js';

const TONES = {
  page: '--bg-0', elev: '--bg-elev', tint: '--bg-tint', tint_2: '--bg-tint-2',
  tint_strong: '--bg-tint-strong', accent: '--accent', accent_soft: '--accent-soft', danger: '--danger',
};


const DEFAULT_BORDER_SHIFT = 0.08;

// Selectors per group. misc lists the panel roots that paint from --ap-misc-* (task 1a/1b).
const COMPOSER = '.composer-surface';
const CONTROLS = '.composer-btn';
const SEND = '.composer-btn-send';
const BUBBLES = { agent: '.bubble-agent', user: '.bubble-user' };
const MISC = ['.popover', '.chat-action', '.sub-chip-menu', '.session-dropdown-menu', '.chat-activity-panel',
  '.chat-activity-bar', '.chat-zoom-chip', '.message-full-view', '.message-confirm', '.v3-shared-chat-panel',
  '.notice-card', '.wa-confirm-panel', '#chat-sub-header .sub-chip', '.chat-shelf'].join(',');
// The panels the chat opens. Floating pop-ups take the panel shadow; sheets sit against a screen
// edge, so they keep the colour and a line on their open side but no shadow.
const POPOVERS = ['.popover', '.sub-chip-menu', '.session-dropdown-menu', '.message-confirm', '.wa-confirm-panel'].join(',');
const SHEETS = ['.chat-shelf', '.message-full-view', '.v3-shared-chat-panel'].join(',');
// The panels misc.image is painted on: everything roomy enough to show a picture, not the small chips.
const PICTURED = [POPOVERS, SHEETS, '.chat-action', '.notice-card', '.chat-activity-panel'].join(',');
// A panel colour is one small step from the theme base unless misc.tone.shift says otherwise.
const PANEL_SHIFT = 0.04;
// The agent card's shadows, reused on pop-ups at this size so a hard offset stays in proportion.
const FRAME_SHADOW_SCALE = 0.6;
const ACTIVE = '[aria-pressed="true"],[aria-selected="true"],[aria-checked="true"]';

// Every property this module writes, so a later apply (or a portal copy) can clear and copy them.
const VARS = ['--accent', '--font-sans', '--bubble-radius', '--ap-composer-radius', '--ap-radius-inner',
  ...['misc', 'composer', 'controls', 'send', 'agent', 'user'].flatMap((g) => [`--ap-${g}-fill`, `--ap-${g}-ink`]),
  '--ap-misc-border', '--ap-misc-shadow', '--ap-misc-backdrop', '--ap-misc-radius', '--ap-misc-border-width'];

const isObject = (value) => Boolean(value) && typeof value === 'object' && !Array.isArray(value);
const num = (value) => (typeof value === 'number' && Number.isFinite(value) ? value : null);

function colour(value, dark) {
  const side = isObject(value) ? (dark ? value.dark : value.light) : value;
  if (typeof side !== 'string') return null;
  if (TONES[side]) return `var(${TONES[side]})`;
  return /^#([0-9a-f]{3,4}|[0-9a-f]{6}|[0-9a-f]{8})$/i.test(side) || /^(rgb|hsl)a?\([0-9.,%\s/-]+\)$/i.test(side) ? side : null;
}

// Raised: away from the page, so lighter in the dark theme and darker in the light one.
// In oklab, not oklch: a browser drops the hue of a near-grey colour in oklch, which turned a pale
// green pink.
const relight = (source, step) => `oklab(from ${source} calc(l + ${step}) a b)`;
function shifted(source, shift, dark) {
  if (!shift) return source;
  const step = dark ? shift : -shift;
  return relight(source, step);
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

/* The pop-up shadow: misc.shadows when set, else the agent card's outer shadows scaled down
   (a ring, with no offset or blur, keeps its size), else null for the elevation preset. */
function panelShadow(misc, frame) {
  if (Array.isArray(misc.shadows)) return shadowList(misc.shadows).join(', ') || 'none';
  const card = Array.isArray(frame?.shadows) ? frame.shadows.filter((shadow) => shadow?.inset !== true) : [];
  if (!card.length) return null;
  const scale = (value) => (typeof value === 'number' ? Math.round(value * FRAME_SHADOW_SCALE * 10) / 10 : 0);
  const ring = (shadow) => !shadow.x_px && !shadow.y_px && !shadow.blur_px;
  return shadowList(card.map((shadow) => (ring(shadow) ? shadow
    : { ...shadow, x_px: scale(shadow.x_px), y_px: scale(shadow.y_px), blur_px: scale(shadow.blur_px), spread_px: scale(shadow.spread_px) })))
    .join(', ') || null;
}

/* Inside a painted panel the app's own tokens are redefined from the panel colour, so rows,
   hover and selected states, separators, secondary text and fields follow the theme without
   each panel's stylesheet knowing about it. */
const PANEL_TOKENS = [
  '--bg-0: var(--ap-misc-fill)', '--bg-1: var(--ap-misc-fill)', '--bg-elev: var(--ap-misc-fill)',
  '--bg-elev-2: color-mix(in oklab, var(--ap-misc-ink) 4%, var(--ap-misc-fill))',
  '--bg-2: color-mix(in oklab, var(--ap-misc-ink) 8%, var(--ap-misc-fill))',
  '--bg-tint: color-mix(in oklab, var(--ap-misc-ink) 6%, var(--ap-misc-fill))',
  '--bg-tint-2: color-mix(in oklab, var(--ap-misc-ink) 10%, var(--ap-misc-fill))',
  '--bg-tint-strong: color-mix(in oklab, var(--ap-misc-ink) 16%, var(--ap-misc-fill))',
  '--fg-1: var(--ap-misc-ink)', '--fg-2: color-mix(in oklab, var(--ap-misc-ink) 74%, var(--ap-misc-fill))',
  '--fg-3: color-mix(in oklab, var(--ap-misc-ink) 58%, var(--ap-misc-fill))',
  '--fg-4: color-mix(in oklab, var(--ap-misc-ink) 44%, var(--ap-misc-fill))',
  '--border: var(--ap-misc-border)', '--border-soft: var(--ap-misc-border)', '--border-strong: var(--ap-misc-border)',
  '--accent-soft: color-mix(in oklab, var(--accent) 16%, var(--ap-misc-fill))',
].join('; ');

const INK_TOKENS = PANEL_TOKENS.split('; ').filter((token) => token.startsWith('--fg-')).join('; ');
const TINT_TOKENS = PANEL_TOKENS.split('; ').filter((token) => token.startsWith('--bg-tint')).join('; ');

/**
 * Writes the appearance onto `host` (a mounted chat). `appearance` may be null: clears it.
 * `frame` is the chat card's resolved surface, whose shadows the pop-ups reuse.
 */
export function applyChatLook(host, appearance, frame = host?._chatFrame) {
  if (!host) return;
  const dark = !isLightTheme(host);
  host.dataset.apLook ||= `c${++sequence}`;
  const scope = `[data-ap-look="${host.dataset.apLook}"]`;
  host._chatLook = appearance || null;
  host._chatFrame = frame || null;
  for (const name of VARS) host.style.removeProperty(name);
  const set = (name, value) => { if (value !== null && value !== undefined && value !== '') host.style.setProperty(name, value); };
  const rules = [];
  const rule = (selector, body) => rules.push(`:is(${scope} :is(${selector}), :is(${selector})${scope}) { ${body} }`);
  const look = isObject(appearance) ? appearance : {};
  const theme = isObject(look.theme) ? look.theme : {};
  const shape = isObject(theme.shape) ? theme.shape : {};

  set('--accent', colour(theme.accent, dark));
  if (fontStack(theme.font?.family)) set('--font-sans', fontStack(theme.font.family));

  // misc: every panel, popover, frame and transcript card.
  const misc = isObject(look.misc) ? look.misc : {};
  const miscShape = { ...shape, ...(isObject(misc.shape) ? misc.shape : {}) };
  // The default step applies only when there is a colour to step from, so an unthemed chat keeps the app look.
  const panelShift = num(misc.tone?.shift) ?? (colour(misc.color, dark) || colour(theme.base, dark) ? PANEL_SHIFT : null);
  const miscPaint = groupPaint({ ...misc, tone: { shift: panelShift } }, theme, dark);
  if (miscPaint.fill) {
    set('--ap-misc-fill', withAlpha(miscPaint.fill, miscShape.fill_alpha));
    set('--ap-misc-ink', miscPaint.ink);
  }
  const borderShift = num(theme.border_shift) ?? DEFAULT_BORDER_SHIFT;
  if (miscShape.border === 'none') set('--ap-misc-border', 'transparent');
  // border_tone: 'ink' draws the border in the panel's text colour (black or white), a colour draws
  // that colour, and 'derived' (the default) shades the fill by border_shift.
  else if (miscShape.border_tone === 'ink' && miscPaint.ink) set('--ap-misc-border', miscPaint.ink);
  else if (miscShape.border_tone !== 'derived' && colour(miscShape.border_tone, dark)) set('--ap-misc-border', colour(miscShape.border_tone, dark));
  else if (miscPaint.fill) set('--ap-misc-border', shifted(miscPaint.fill, borderShift, dark));
  set('--ap-misc-shadow', panelShadow(misc, frame) ?? shadowOf(miscShape.elevation));
  if (num(miscShape.border_width_px) !== null) set('--ap-misc-border-width', `${miscShape.border_width_px}px`);
  set('--ap-misc-backdrop', backdropOf(miscShape));
  const radius = num(miscShape.radius_px);
  if (radius !== null) {
    set('--ap-misc-radius', `${radius}px`);
    // Inner corners follow the panel: concentric (outer less the panel's inner spacing) by default,
    // or outer × inner_scale. Pills keep their half-height rule.
    const scale = num(shape.inner_scale);
    set('--ap-radius-inner', scale !== null ? `${Math.round(radius * scale)}px` : `max(0px, calc(${radius}px - 8px))`);
  }
  // Labels and hints inside a card read the --fg tokens: with a panel colour they take its ink, so a
  // dark card in the light theme stays readable.
  if (miscPaint.ink) rule(MISC, `${miscPaint.fill ? INK_TOKENS + '; ' : ''}color: var(--ap-misc-ink);`);
  if (miscPaint.fill) {
    rule(`${POPOVERS},${SHEETS}`, `${PANEL_TOKENS}; background-color: var(--ap-misc-fill) !important; color: var(--ap-misc-ink);`);
    const line = 'var(--ap-misc-border-width, var(--border-width, 1px)) solid var(--ap-misc-border)';
    rule(POPOVERS, `border: ${line} !important; border-radius: var(--ap-misc-radius, 20px) !important; box-shadow: var(--ap-misc-shadow, none) !important;`);
    rule(SHEETS, `border-inline-start: ${line} !important; box-shadow: none !important;`);
  }
  const picture = imageStyles(misc.image, 'var(--ap-misc-fill, var(--bg-elev))', host);
  if (picture) {
    rule(PICTURED, Object.entries(picture)
      .map(([name, value]) => `${name.replace(/[A-Z]/g, (letter) => '-' + letter.toLowerCase())}: ${value} !important;`).join(' '));
  }
  // The chat's own controls (header buttons, rows, hover and pressed states) read the --bg-tint
  // family, a fixed app grey. With a theme colour they take a small step from it instead, as
  // panels do; an unthemed chat has no fill here and keeps the app look.
  if (miscPaint.fill) rules.push(`${scope} { ${TINT_TOKENS} }`);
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
      rule(selector, `background-color: var(--ap-${name}-fill) !important; --surface-wash: var(--ap-${name}-fill) !important;`);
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
    if (fontStack(group.font?.family)) rule(selector, `font-family: ${fontStack(group.font.family)};`);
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
  if (hover) rules.push(`@media (hover:hover) { ${scope} ${CONTROLS}:hover:not(:disabled) { background-color: ${relight(own, step(hover))} !important; } }`);
  if (pressed) rule(`${CONTROLS}:active`, `background-color: ${relight(own, step(pressed))} !important;`);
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
