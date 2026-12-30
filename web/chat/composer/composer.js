// Builds the composer grid: three rows of three cells, each cell listing control ids
// that come from config/web/chat/chat-footer.json, resolved for the mount's profile and agent
// (components/chat-config). A control the config does not name
// is not rendered, and a row with no controls takes no space.

import { paintSurface as paintWithStyles } from '../../components/appearance/appearance.js';
import { agentStylesOf, loadChatConfig } from '../../components/chat-config/chat-config.js';
import { applyControlBoxes, boxHeight } from '../../components/control-box/control-box.js';
import { createControl } from '../controls/registry.js';
import { fontStack } from '../../components/appearance/fonts.js';
import { mountComposerLists } from './composer-lists.js';
import { destroyCarousels, makeCarousel } from '../../components/carousel/carousel.js';

// The layout used when chat-footer.json cannot be read, so the composer never disappears:
// the field beside its buttons when idle, the field above them in the primary layout.
const BUILT_IN = {
  idle: { rows: { '1': { left: ['chat-options'], center: ['input'], right: ['stop', 'mic', 'send'] } } },
  primary: {
    rows: {
      '1': { left: [], center: ['input'], right: [] },
      '2': { left: ['chat-options'], center: [], right: ['stop', 'mic', 'send'] },
    },
  },
};


// What the bar and any control without its own surface block look like when config gives no
// surface: the bar and controls share the floating tinted glass treatment; the input keeps no
// fill of its own so it shows the bar behind it.
const SURFACE_DEFAULT = {
  style: 'floating',
  fill: 'tint',
  fill_alpha: 0.5,
  backdrop: { blur_px: 10, saturate: 1 },
  elevation: 4,
  highlight: 'top',
};
const BAR_DEFAULT = { ...SURFACE_DEFAULT, ink: 'theme' };
const CONTROL_DEFAULT = { ...SURFACE_DEFAULT, ink: 'inherit', radius_px: 'pill' };
const INPUT_DEFAULT = { style: 'plain', fill: null, ink: 'inherit' };

const CELLS = ['left', 'center', 'right'];

// Each composer host keeps what it mounted with (a page can hold two chats: the column and the
// app's corner chat) in host._composerMount: `for` (agent and profile name), the resolved
// `profile` reused for state changes (a focus switch must not wait on another config fetch, or
// the bar lags behind the keyboard) and the mounted `controls`.
const mountOf = (host) => (host._composerMount ||= { for: { agent: '', profile: 'desktop' }, profile: null, controls: null });

/* The server resolves common, profile and the agent's overlay into one flat document. An older
   document names the primary layout `active`; it is read as `primary`. */
async function loadProfile({ agent, profile }) {
  const doc = await loadChatConfig('chat-footer.json', { agent, profile, fallback: BUILT_IN });
  if (doc && !doc.primary && doc.active) doc.primary = doc.active;
  const input = doc?.controls?.input;
  if (input && !input.primary && input.active) input.primary = input.active;
  return doc;
}

// Composer stages (chat-footer.json): primary is required; idle and compact are optional and each
// falls back to primary's layout when the config does not give it rows.
const STAGES = ['idle', 'compact', 'primary'];
const stageOf = (state) => (STAGES.includes(state) ? state : 'primary');
const layoutOf = (profile, state) => (profile?.[state]?.rows ? state : 'primary');

// Footer zones around the bar (chat-footer.json, per stage): `left` and `right` columns of up to
// three rows beside the bar, and `above` / `below` rows over and under it. Only the bar's own
// rows are required; a stage without zones shows the bar alone, as before.
const SIDES = ['left', 'right'];
const BANDS = ['above', 'below'];
// On a screen narrower than this (a phone) a side column's controls fold into the bar's last row
// (zone.fold: false keeps the column), so the field is never squeezed between two columns. The
// screen, not the composer: a desktop chat column's composer is often narrower than this too.
const FOLD_BELOW_PX = 600;
const idList = (value) => (Array.isArray(value) ? value.filter((id) => typeof id === 'string') : []);

/* The stage's zones: per side its rows of ids, per band its rows of {controls, wrap, align}. */
function zonesOf(profile, state) {
  const stage = profile?.[layoutOf(profile, state)] || {};
  const zones = {};
  for (const side of SIDES) {
    const zone = stage[side];
    if (!zone || typeof zone !== 'object') continue;
    zones[side] = { ...zone, rows: rowSpecs(zone.rows).map(idList).filter((ids) => ids.length) };
  }
  for (const band of BANDS) {
    const zone = stage[band];
    if (!zone || typeof zone !== 'object') continue;
    zones[band] = { ...zone, rows: rowSpecs(zone.rows).map((row) => ({ ...row, controls: idList(row?.controls) })).filter((row) => row.controls.length) };
  }
  return zones;
}

/* Every id a stage places outside the bar. */
function zoneIds(zones) {
  const ids = [];
  for (const side of SIDES) for (const row of zones[side]?.rows || []) ids.push(...row);
  for (const band of BANDS) for (const row of zones[band]?.rows || []) ids.push(...row.controls);
  return ids;
}

/* The surface painter: the agent's own style recipes lie over the shared ones. */
const paintSurface = (element, surface, profile) => paintWithStyles(element, surface, agentStylesOf(profile));

/* Mounts one control with the settings config gives it. A control switched off in config
   is not rendered, so a slot can be retired without editing the rows. A button whose settings
   say content "text" shows that word instead of its icon (up to 24 characters). */
async function control(id, settings = {}) {
  const element = await createControl(id, settings);
  const word = typeof settings.text === 'string' ? settings.text.trim().slice(0, 24) : '';
  if (element && settings.content === 'text' && word && element.matches('button')) {
    element.textContent = word;
    element.classList.add('composer-btn-text');
  }
  return element;
}

// buttons.style (chat-footer.json): one look for every footer button without its own surface.
const BUTTON_STYLES = {
  plain: () => ({ style: 'plain', fill: null, border: null, elevation: 0, ink: 'inherit' }),
  chip: () => CONTROL_DEFAULT,
  outline: (buttons) => ({ style: 'plain', fill: null, border: 'line', elevation: 0, ink: 'inherit', radius_px: buttons.radius_px ?? 'pill' }),
  solid: (buttons) => ({ style: 'flat', fill: 'accent', ink: 'auto', elevation: 0, radius_px: buttons.radius_px ?? 'pill' }),
};

// Bar shapes (chat-footer.json bar_shape): pill is the coded default. box rounds to radius_px (14 by
// default); docked sits flush to the card (no margin, square corners); line drops the box entirely.
const SHAPES = ['pill', 'box', 'docked', 'line'];
const LINE_BAR = { style: 'plain', fill: null, backdrop: null, highlight: null, border: null, elevation: 0 };

/* The value for this device: the coarse key on a finger, the plain key otherwise. A missing
   coarse value falls back to the token, never to the configured fine number, so a phone can
   not silently drop under the 44px touch minimum. */
function pointerValue(settings, key) {
  if (!settings) return null;
  const coarse = window.matchMedia('(pointer: coarse)').matches;
  const value = coarse ? settings[`${key}_coarse`] : settings[key];
  return typeof value === 'number' && value > 0 ? value : null;
}

/* Applies the configured control boxes (size, space, touch target; see control-box.js): the
   surface scale first, then controls.default for the whole bar, then each control's own. */
function applyControlSizes(surface, profile) {
  const controls = profile?.controls || {};
  const scale = pointerValue(profile?.scale, 'control_px');
  if (scale) surface.style.setProperty('--control-size', `${scale}px`);
  applyControlBoxes(
    surface,
    controls,
    [...surface.querySelectorAll('.composer-btn, .composer-input')],
    (id) => surface.querySelector(id === 'input' ? '.composer-input' : `.composer-btn-${id}`),
  );
}

/* A number is every side; an array is CSS order (top, right, bottom, left). */
function pxBox(value) {
  if (Array.isArray(value)) return value.map((side) => `${side}px`).join(' ');
  return typeof value === 'number' ? `${value}px` : '';
}

/* Sizes the bar from its own controls and applies the surface settings the config names.
   There are no fallbacks: an absent height is the tallest control (0 when there is none),
   an absent radius is half the height, and absent padding means no padding at all. */
async function applySurface(surface, profile) {
  // A config that names no surface gets the coded default: transparent, theme text colour.
  const shape = SHAPES.includes(profile?.bar_shape) ? profile.bar_shape : 'pill';
  const own = profile?.surface || {};
  const spec = { ...BAR_DEFAULT, ...own, ...(shape === 'line' ? LINE_BAR : {}) };
  // Flush to the card: the base file's floating margin and the pill radius never apply here.
  if (shape === 'docked' || shape === 'line') {
    spec.radius_px = 0;
    spec.margin_px = 0;
    // The room the margin gave moves inside, so the controls keep off the card's edges.
    spec.padding_px = own.padding_px ?? [4, 8, 8, 8];
  }
  if (shape === 'box') spec.radius_px = own.radius_px ?? 14;
  surface.dataset.shape = shape;
  const controls = [...surface.querySelectorAll('.composer-btn, .composer-input')];
  // A control's height counts the space around it, so the bar colour shows around each one.
  const tallest = controls.reduce((max, el) => Math.max(max, boxHeight(el)), 0);
  // Rows stack, so the bar must also cover the grid it holds: the tallest single control
  // is only the floor for a one-row bar, not for a bar with a field above its buttons.
  const grid = surface.querySelector('.composer-grid');
  const stacked = grid ? grid.getBoundingClientRect().height : 0;
  const height = spec.height_px ?? Math.max(tallest, stacked);
  surface.style.setProperty('--composer-height', `${height}px`);
  // The radius follows one row of controls, not the stacked height: a two-row composer keeps
  // the same pill ends as a one-row one, so the shape does not change between stages.
  // Half the tallest button, not the field: the field grows with its text and must not reshape the bar.
  const buttons = [...surface.querySelectorAll('.composer-btn')].reduce((max, el) => {
    const height = boxHeight(el);
    return Number.isFinite(height) && height > max ? height : max;
  }, 0);
  // A zero or unreadable button height (hidden composer, not-yet-laid-out controls) must not
  // collapse the pill to square corners: keep an explicit radius, or leave the CSS fallback.
  const radiusPx = typeof spec.radius_px === 'number'
    ? spec.radius_px
    : (buttons > 0 ? buttons / 2 : null);
  if (radiusPx === null) surface.style.removeProperty('--composer-radius');
  else surface.style.setProperty('--composer-radius', `${radiusPx}px`);
  surface.style.padding = pxBox(spec.padding_px);
  // The gap between the bar and the panel's edges.
  surface.style.margin = pxBox(spec.margin_px);
  // Paint and ink come from the shared resolver: the colour lands synchronously, then the recipe.
  // The painter writes padding only as one number; a four-sided padding is set again after it.
  void paintSurface(surface, spec, profile).then(() => {
    surface.style.padding = pxBox(spec.padding_px);
  });
  // Every rendered control is painted: its own surface block, else the transparent default.
  // The zones' controls too: they are painted like the bar's.
  // A control's own surface wins, then buttons.style, then the coded default.
  const shared = BUTTON_STYLES[profile?.buttons?.style]?.(profile.buttons);
  for (const painted of (surface.closest('.composer-zones') || surface).querySelectorAll('.composer-btn, .composer-input')) {
    const id = painted.classList.contains('composer-input')
      ? 'input'
      : painted.dataset.composerControl || [...painted.classList].find((name) => name.startsWith('composer-btn-'))?.slice('composer-btn-'.length);
    void paintSurface(painted, profile?.controls?.[id]?.surface || (id === 'input' ? INPUT_DEFAULT : shared || CONTROL_DEFAULT), profile);
  }
  applyField(surface, profile);
  applyDivider(surface, profile);
}

/* The field's own settings: field_style underline draws a line under it, font sets its face. */
function applyField(surface, profile) {
  const field = surface.querySelector('.composer-input');
  if (!field) return;
  const input = profile?.controls?.input || {};
  field.dataset.fieldStyle = ['plain', 'filled', 'underline'].includes(input.field_style) ? input.field_style : 'plain';
  field.style.fontFamily = fontStack(input.font) || '';
  // placeholder_tone { light, dark } (CSS colours): composer.css picks the pair by theme.
  const tone = input.placeholder_tone && typeof input.placeholder_tone === 'object' ? input.placeholder_tone : {};
  const valid = (value) => typeof value === 'string' && globalThis.CSS?.supports?.('color', value);
  const light = valid(tone.light) ? tone.light : '', dark = valid(tone.dark) ? tone.dark : light;
  field.style.setProperty('--composer-placeholder-light', light || dark);
  field.style.setProperty('--composer-placeholder-dark', dark);
  if (light || dark) field.dataset.placeholderTone = '';
  else delete field.dataset.placeholderTone;
}

/* The line above the bar (divider.surface: border_width_px, border_style, border_tone), set in
   by divider.inset_px; one zero-height box at the top of the bar unit, directly on the bar's
   edge (the unit stacks the line and the bar with no gap). */
function applyDivider(surface, profile) {
  const unit = surface.parentElement;
  if (!unit) return;
  unit.querySelector(':scope > .composer-divider')?.remove();
  const divider = profile?.divider;
  if (!divider?.surface) return;
  const line = Object.assign(document.createElement('div'), { className: 'composer-divider' });
  line.setAttribute('aria-hidden', 'true');
  const inset = typeof divider.inset_px === 'number' ? Math.max(0, Math.min(200, divider.inset_px)) : 0;
  line.style.marginInline = `${inset}px`;
  surface.before(line);
  void paintSurface(line, { style: 'plain', fill: null, ...divider.surface }, profile).then(() => {
    line.style.borderBottom = line.style.borderLeft = line.style.borderRight = 'none';
    line.style.borderRadius = '0';
  });
}

/* Rows are keyed by number, so a profile can override one row and inherit the rest. */
function rowSpecs(rows) {
  if (!rows || typeof rows !== 'object') return [];
  return Object.keys(rows)
    .sort((a, b) => Number(a) - Number(b))
    .map((key) => rows[key] || {});
}

/* Every control either state names, in first-seen order, each mounted once. The same elements
   serve both states, so the field is never removed from the page: focus, caret, draft and the
   phone's keyboard all survive a state change, and the move can be animated. */
async function mountControls(profile) {
  const ids = [];
  for (const state of STAGES) {
    for (const row of rowSpecs(profile?.[state]?.rows)) {
      for (const cell of CELLS) for (const id of row[cell] || []) if (!ids.includes(id)) ids.push(id);
    }
    for (const id of zoneIds(zonesOf(profile, state))) if (!ids.includes(id)) ids.push(id);
  }
  // The field and Send are always mounted: a chat cannot be used without them (planState puts
  // them back when a layout leaves them out). Added last, so the configured order stays the
  // page order.
  for (const id of ['input', 'send']) if (!ids.includes(id)) ids.push(id);
  // Load every control at once (each is its own module), then keep the configured order.
  const elements = await Promise.all(ids.map((id) => control(id, profile?.controls?.[id] || {})));
  const mounted = new Map();
  ids.forEach((id, index) => { if (elements[index]) mounted.set(id, elements[index]); });
  return mounted;
}

/* One state's placement: a grid-template-areas string and column sizes where each control is
   its own named area. Rows line up on shared tracks: left controls take auto tracks from the
   left, right controls from the right, and the centre control spans whatever is between. A row
   with no mounted control is left out and takes no space. */
function planState(profile, state, mounted, zones = {}, fold = false) {
  // A control placed in a zone is not also in the bar; the field always stays in the bar.
  const outside = new Set(zoneIds(zones).filter((id) => id !== 'input'));
  const rows = rowSpecs(profile?.[layoutOf(profile, state)]?.rows)
    .map((row) => Object.fromEntries(CELLS.map((cell) => [cell, (row[cell] || []).filter((id) => mounted.has(id) && !outside.has(id))])))
    .filter((row) => CELLS.some((cell) => row[cell].length));
  // Folding (narrow screens): the side columns' controls join the bar's last row.
  if (fold) {
    const last = rows.at(-1) || (rows.push({ left: [], center: [], right: [] }), rows.at(-1));
    for (const ids of zones.left?.rows || []) if (zones.left.fold !== false) last.left.unshift(...ids.filter((id) => mounted.has(id)).reverse());
    for (const ids of zones.right?.rows || []) if (zones.right.fold !== false) last.right.push(...ids.filter((id) => mounted.has(id)));
  }
  // The field and Send are put back when the layout lost them: the field as the first row's
  // centre, Send at the end of the last row.
  const placed = new Set([...rows.flatMap((row) => CELLS.flatMap((cell) => row[cell])), ...outside]);
  if (mounted.has('input') && !rows.some((row) => CELLS.some((cell) => row[cell].includes('input')))) {
    if (rows[0] && !rows[0].center.length) rows[0].center.push('input');
    else rows.unshift({ left: [], center: ['input'], right: [] });
  }
  if (mounted.has('send') && !placed.has('send')) (rows.at(-1).right).push('send');
  const maxLeft = Math.max(0, ...rows.map((row) => row.left.length));
  const maxRight = Math.max(0, ...rows.map((row) => row.right.length));
  const tracks = maxLeft + 1 + maxRight;
  const areas = rows.map((row) => {
    const names = Array(tracks).fill(row.center[0] || '.');
    row.left.forEach((id, i) => { names[i] = id; });
    row.right.forEach((id, i) => { names[tracks - row.right.length + i] = id; });
    return `"${names.join(' ')}"`;
  });
  const columns = [...Array(maxLeft).fill('auto'), 'minmax(0, 1fr)', ...Array(maxRight).fill('auto')].join(' ');
  const align = new Map();
  for (const row of rows) {
    row.left.forEach((id) => align.set(id, 'start'));
    row.right.forEach((id) => align.set(id, 'end'));
    row.center.forEach((id) => align.set(id, 'stretch'));
  }
  return { areas: areas.join(' '), columns, align };
}

/* The zone containers around the bar (renderComposer builds them once). */
function zoneBoxes(host) {
  const box = (name) => host.querySelector(`:scope > .composer-zones .composer-zone-${name}`);
  return Object.fromEntries([...SIDES, ...BANDS].map((name) => [name, box(name)]));
}

/* Fills one zone: a row element per configured row, its controls moved into it. Side rows stack
   in a column aligned top, middle or bottom against the bar; band rows wrap or scroll and align
   start, centre or end. */
function fillZone(box, name, zone, mounted, profile, used) {
  if (!box) return;
  destroyCarousels(box);
  box.replaceChildren();
  box.hidden = !zone?.rows?.length;
  if (box.hidden) return;
  const side = SIDES.includes(name);
  if (side) box.dataset.align = ['top', 'middle', 'bottom'].includes(zone.align) ? zone.align : 'bottom';
  for (const row of zone.rows) {
    const line = document.createElement('div');
    line.className = 'composer-zone-row';
    const ids = side ? row : row.controls;
    if (!side) {
      line.dataset.wrap = row.wrap === 'scroll' ? 'scroll' : 'wrap';
      // No align lies at the start too, but only a configured one moves the chips and the box (CSS).
      if (['start', 'center', 'end'].includes(row.align)) line.dataset.align = row.align;
    }
    for (const id of ids) {
      const element = mounted.get(id);
      if (!element || id === 'input' || used.has(id)) continue;
      used.add(id);
      element.hidden = false;
      element.style.gridArea = '';
      element.style.justifySelf = '';
      line.append(element);
    }
    if (line.childElementCount) box.append(line);
    if (!side && row.surface) void paintSurface(line, { style: 'plain', ...row.surface }, profile);
    if (!side && row.wrap === 'scroll' && line.childElementCount) makeCarousel(line);
  }
  if (zone.surface) void paintSurface(box, { style: 'plain', ...zone.surface }, profile);
  box.hidden = !box.childElementCount;
}

/* Places the mounted controls for one state: the bar's grid and the zones around it. A control
   no part of the stage names is hidden. */
function placeControls(grid, profile, state, mounted) {
  const host = grid.closest('.composer-zones')?.parentElement;
  const zones = zonesOf(profile, state);
  const fold = innerWidth < FOLD_BELOW_PX;
  const final = planState(profile, state, mounted, zones, fold);
  grid.style.gridTemplateAreas = final.areas;
  grid.style.gridTemplateColumns = final.columns;
  grid.dataset.composerState = state;
  const used = new Set(final.align.keys());
  for (const [id, element] of mounted) {
    if (!used.has(id)) continue;
    if (element.parentElement !== grid) grid.append(element);
    element.hidden = false;
    element.style.gridArea = id;
    element.style.justifySelf = final.align.get(id) || '';
  }
  const boxes = host ? zoneBoxes(host) : {};
  for (const name of [...SIDES, ...BANDS]) {
    const zone = zones[name];
    const folded = fold && SIDES.includes(name) && zone?.fold !== false;
    fillZone(boxes[name], name, folded ? null : zone, mounted, profile, used);
  }
  for (const [id, element] of mounted) {
    if (used.has(id)) continue;
    element.hidden = true;
    element.style.gridArea = '';
    if (element.parentElement !== grid) grid.append(element);
  }
}

/* Builds the bar once: the surface, the grid and every control. */
async function renderComposer(host, profile, state) {
  const mounted = await mountControls(profile);
  mountOf(host).controls = mounted;
  const grid = document.createElement('div');
  grid.className = 'composer-grid';
  for (const [id, element] of mounted) {
    element.dataset.composerControl = id;
    grid.append(element);
  }
  const surface = document.createElement('div');
  surface.className = 'composer-surface';
  surface.append(grid);
  // The bar unit: the bar and its divider line (applyDivider), stacked with no gap, so the line
  // always sits on the bar's top edge and the zones' gap only spaces the bands around the unit.
  const bar = Object.assign(document.createElement('div'), { className: 'composer-bar' });
  bar.append(surface);
  // The zones frame the bar: rows above, then the left column, the bar and the right column,
  // then rows below. Empty zones are hidden and take no space.
  const zoneBox = (name) => Object.assign(document.createElement('div'), { className: `composer-zone composer-zone-${name}`, hidden: true });
  const frame = Object.assign(document.createElement('div'), { className: 'composer-zones' });
  const middle = Object.assign(document.createElement('div'), { className: 'composer-zones-middle' });
  middle.append(zoneBox('left'), bar, zoneBox('right'));
  frame.append(zoneBox('above'), middle, zoneBox('below'));
  // Strips other modules put in the composer (data-composer-keep: the notices strip) stay above the frame.
  host.replaceChildren(...host.querySelectorAll(':scope > [data-composer-keep]'), frame);
  placeControls(grid, profile, state, mounted);
  applyControlSizes(frame, profile);
  await applySurface(surface, profile);
  mountOf(host).profile = profile;
  host.dataset.composerState = state;
  fitField(host);
  return { surface, grid };
}

/* Switches the composer between its stages: the same controls move to their new places. */
export async function applyComposerState(host, state, options = {}) {
  if (!host) return null;
  const next = stageOf(state);
  if (host.dataset.composerState === next) return null;
  return setComposerState(host, next, options);
}

// Text measuring for the compact stage: one canvas, the field's own font.
let ruler = null;
function textWidth(field, text) {
  ruler ||= document.createElement('canvas').getContext('2d');
  const style = getComputedStyle(field);
  ruler.font = `${style.fontStyle} ${style.fontWeight} ${style.fontSize} ${style.fontFamily}`;
  return ruler.measureText(text).width;
}
function contentWidth(field) {
  const style = getComputedStyle(field);
  return field.clientWidth - parseFloat(style.paddingLeft || 0) - parseFloat(style.paddingRight || 0);
}

// The primary layout comes back to compact only with this much room left on the one line, so the
// bar does not flip between the two at the edge of the field.
const COMPACT_MARGIN_PX = 8;

/* The stage for the field's current use. Idle while it is empty and unfocused. Once engaged
   (text, focus, the mode panel holding it open or a phone keyboard up): compact while the text
   fits on one line of the compact field, primary once it needs a second line. With no compact
   layout there is nothing to measure: an engaged composer is primary, as before. */
function stageFor(host, field) {
  const engaged = host.matches(':focus-within') || host.hasAttribute('data-hold-active') || document.body.classList.contains('kb-open') || field.value.trim() !== '';
  if (!engaged) return 'idle';
  const mount = mountOf(host);
  if (!mount.profile?.compact?.rows) return 'primary';
  const text = field.value;
  if (text.includes('\n')) return 'primary';
  const current = host.dataset.composerState;
  // The compact field's width is read while it is on screen (compact, or idle just before).
  if (current !== 'primary' && field.clientWidth > 0) mount.compactWidth = contentWidth(field);
  const room = mount.compactWidth;
  if (!room) return 'compact';
  const width = textWidth(field, text);
  if (current === 'primary') return width <= room - COMPACT_MARGIN_PX ? 'compact' : 'primary';
  return width > room ? 'primary' : 'compact';
}

/* Follows the field's use: idle, compact or primary (see stageFor). */
function wireComposerState(host) {
  const sync = () => {
    const field = host.querySelector('.composer-input');
    if (!field) return;
    void applyComposerState(host, stageFor(host, field));
  };
  host.addEventListener('focusin', sync);
  host.addEventListener('focusout', () => setTimeout(sync, 0));
  host.addEventListener('input', sync);
  host.addEventListener('input', () => fitField(host, true));
  // Touching anything in the bar but the field keeps the field focused, so the composer stays
  // engaged and the phone's keyboard stays up. A press on a button still clicks; only the focus
  // change is cancelled. A tap on the bar itself (no control) focuses the field. Touch browsers
  // fire mousedown only after the finger lifts, so pointerdown is cancelled too (that suppresses
  // the compatibility mousedown and its focus change, never the click). Send blurs the field
  // itself (chat/session/session.js) so the keyboard drops and the messages show.
  // A field in a panel above the bar (the notices strip) takes the focus as any field does.
  const panelField = (target) => target.closest?.('.chat-footer-notices')
    && target.closest('input:not([type=radio],[type=checkbox],[type=file],[type=range]), textarea, select, [contenteditable]');
  const keepFocus = (event) => {
    const field = host.querySelector('.composer-input');
    if (field && event.target !== field && document.activeElement === field && !panelField(event.target)) event.preventDefault();
  };
  host.addEventListener('pointerdown', keepFocus);
  host.addEventListener('mousedown', keepFocus);
  host.addEventListener('click', (event) => {
    // Panels above the bar (plan, approvals, sign-in) are not the bar: a tap there, even on a
    // "Show more" row, never brings up the keyboard.
    if (event.target.closest('button, a, input, textarea, select, summary, label, .chat-footer-notices')) return;
    host.querySelector('.composer-input')?.focus({ preventScroll: true });
  });
  // The mode panel (controls/mode) holds the composer open and tells it when it lets go.
  new MutationObserver(sync).observe(host, { attributes: true, attributeFilter: ['data-hold-active'] });
  // An open phone keyboard (body.kb-open, set by shell/viewport.js) means the field is being used,
  // whatever focus does during its animation, so the composer stays engaged.
  new MutationObserver(sync).observe(document.body, { attributes: true, attributeFilter: ['class'] });
}

/* Mounts the composer into the region the chat partial provides (#composer). */
export async function mountComposer(host, profileName = 'desktop', agent = '') {
  if (!host) return null;
  mountOf(host).for = { agent, profile: profileName };
  const profile = await loadProfile(mountOf(host).for);
  // An untouched composer starts idle (shown with primary's layout when the config has no idle).
  const requested = host.dataset.composerState;
  const state = STAGES.includes(requested) ? requested : 'idle';
  const mounted = await renderComposer(host, profile, state);
  mountOf(host).profile = profile;
  host.dataset.composerState = state;
  host.dataset.mounted = 'yes';
  wireComposerState(host);
  mountComposerLists(host);
  return { ...mounted, profile };
}

function numberOr(value, fallback) {
  return typeof value === 'number' && Number.isFinite(value) && value > 0 ? value : fallback;
}
function linesOr(value, fallback) {
  return typeof value === 'number' && Number.isFinite(value) && value > 0 ? Math.floor(value) : fallback;
}

/* Sizes the field from controls.input in chat-footer.json by number of lines, not fixed pixels.
   min_lines/max_lines define how many lines of text the field holds per stage (idle, compact,
   primary; a stage without its own limits uses primary's).
   Padding is added on top of that line area (border-box total height = lines*lineHeight + padY),
   so padding never clips text. When line sizing is not configured, the browser's own textarea
   sizing is used (no inline min/max/height forced). */
function fitField(host, animate = false) {
  const field = host.querySelector('.composer-input');
  if (!field) return;
  const raw = mountOf(host).profile?.controls?.input || {};
  const limits = raw[stageOf(host.dataset.composerState)] || raw.primary || {};
  const minLines = linesOr(limits.min_lines, 0);
  const maxLines = linesOr(limits.max_lines, 0);

  const fontSize = numberOr(raw.font_size_px, null);
  if (fontSize) field.style.fontSize = `${fontSize}px`; else field.style.fontSize = '';

  const configuredLine = numberOr(raw.line_height_px, null);
  if (configuredLine) field.style.lineHeight = `${configuredLine}px`; else field.style.lineHeight = '';

  // No configured line sizing: leave the browser's natural textarea sizing.
  if (minLines <= 0 && maxLines <= 0) {
    field.style.minHeight = '';
    field.style.maxHeight = '';
    field.style.height = '';
    field.style.transition = '';
    return;
  }

  const min = minLines > 0 ? minLines : 1;
  const max = Math.max(min, maxLines > 0 ? maxLines : min);

  const pad = (v) => (typeof v === 'number' && Number.isFinite(v) && v >= 0 ? v : 0);
  const padY = pad(raw.padding_top_px) + pad(raw.padding_bottom_px);

  // Measure the actual rendered line height (resolved to px) so line counts match the font.
  let lineHeight = configuredLine;
  if (!lineHeight) {
    const computed = parseFloat(getComputedStyle(field).lineHeight);
    if (Number.isFinite(computed) && computed > 0) lineHeight = computed;
  }
  if (!lineHeight) {
    const computedFont = parseFloat(getComputedStyle(field).fontSize);
    lineHeight = Number.isFinite(computedFont) && computedFont > 0 ? computedFont * 1.35 : 0;
  }
  if (!lineHeight) {
    field.style.minHeight = '';
    field.style.maxHeight = '';
    field.style.height = '';
    field.style.transition = '';
    return;
  }

  const minHeight = min * lineHeight + padY;
  const maxHeight = max * lineHeight + padY;
  field.style.minHeight = `${minHeight}px`;
  field.style.maxHeight = `${maxHeight}px`;

  // The exact height: offsetHeight rounds (32 for 31.6), and replaying that rounded height made every
  // keystroke glide the field, and the bar's top edge, from 32 back to 31.6.
  const previous = field.getBoundingClientRect().height;
  field.style.transition = 'none';
  field.style.height = 'auto';
  const content = Math.max(0, field.scrollHeight - padY);
  // scrollHeight is a whole number rounded up from a fractional line height (20 for 19.6), so allow
  // 1px of slack before counting another line; without padding to absorb it, every keystroke grew a line.
  const wantedLines = Math.min(max, Math.max(min, Math.ceil((content - 1) / lineHeight)));
  const wanted = wantedLines * lineHeight + padY;
  if (animate && previous && Math.abs(previous - wanted) > 0.5) {
    field.style.height = `${previous}px`;
    void field.offsetHeight;
  }
  field.style.transition = animate ? '' : 'none';
  field.style.height = `${wanted}px`;
}

/* Where the bar and each shown control sit on screen, so a state change can slide every
   control from its old place to its new one. */
function measure(host) {
  const surface = host.querySelector('.composer-surface');
  if (!surface) return null;
  const box = surface.getBoundingClientRect();
  const parts = new Map();
  for (const element of (surface.closest('.composer-zones') || surface).querySelectorAll('[data-composer-control]')) {
    if (element.hidden) continue;
    const rect = element.getBoundingClientRect();
    parts.set(element.dataset.composerControl, { x: rect.left, y: rect.top });
  }
  return { height: box.height, parts };
}

/* Glides the new layout in from the old one with the Web Animations API: the bar's height
   grows or shrinks, controls that were shown before slide to their new places, and new ones fade
   in out of a blur. Timing comes from the motion block of chat-footer.json (duration_ms 0
   switches it off); the page's reduced-motion setting always does.
   The bar's height animation also moves its rows on screen. Each control's slide is measured
   against where that animation puts it at its first frame, so on screen a control travels only
   from its old place to its new one, and one whose place is unchanged does not move at all. */
function glide(host, before, motion) {
  const duration = typeof motion?.duration_ms === 'number' ? motion.duration_ms : 0;
  const surface = host.querySelector('.composer-surface');
  if (!before || !surface || duration <= 0 || window.matchMedia('(prefers-reduced-motion: reduce)').matches) return;
  const easing = motion.easing || 'cubic-bezier(0.22, 1, 0.36, 1)';
  const box = surface.getBoundingClientRect();
  const options = { duration, easing, fill: 'backwards' };
  // Where each control ends up, before the bar animation moves the rows.
  const final = new Map([...(surface.closest('.composer-zones') || surface).querySelectorAll('[data-composer-control]')]
    .filter((element) => !element.hidden).map((element) => [element, element.getBoundingClientRect()]));
  // min-height sets the bar's size (composer.css), so the animation lifts it while it runs.
  const bar = Math.abs(before.height - box.height) > 1
    ? surface.animate([
      { height: `${before.height}px`, minHeight: '0px', overflow: 'hidden' },
      { height: `${box.height}px`, minHeight: '0px', overflow: 'hidden' },
    ], options)
    : null;
  // Held at its first frame while the controls are measured there.
  bar?.pause();
  const blur = typeof motion.reveal_blur_px === 'number' ? motion.reveal_blur_px : 0;
  const slides = [];
  for (const element of (surface.closest('.composer-zones') || surface).querySelectorAll('[data-composer-control]')) {
    if (element.hidden) continue;
    const was = before.parts.get(element.dataset.composerControl);
    const rect = element.getBoundingClientRect();
    if (!was) {
      // A new control fades in where it ends up: held there while the bar grows around it.
      const end = final.get(element);
      const hold = `${end.left - rect.left}px ${end.top - rect.top}px`;
      slides.push(() => element.animate([{ translate: hold }, { translate: '0 0' }], options));
      slides.push(() => element.animate([{ opacity: 0, filter: `blur(${blur}px)` }, { opacity: 1, filter: 'blur(0px)' }], { ...options, delay: duration * 0.25 }));
      continue;
    }
    const dx = was.x - rect.left;
    const dy = was.y - rect.top;
    if (Math.abs(dx) >= 0.5 || Math.abs(dy) >= 0.5) slides.push(() => element.animate([{ translate: `${dx}px ${dy}px` }, { translate: '0 0' }], options));
  }
  for (const start of slides) start();
  bar?.play();
}

/* Switches between the stages' geometry from the same config, moving the one set of
   controls and gliding them there. The mount's profile is reused so the change starts on the
   next frame instead of after a config round trip. */
export async function setComposerState(host, state, options = {}) {
  if (!host) return null;
  const mount = mountOf(host);
  const profile = mount.profile || await loadProfile(mount.for);
  const next = stageOf(state);
  const grid = host.querySelector('.composer-grid');
  const surface = host.querySelector('.composer-surface');
  if (!grid || !surface || !mount.controls) return renderComposer(host, profile, next);
  const before = measure(host);
  placeControls(grid, profile, next, mount.controls);
  // Written with the layout, so the dataset never claims a state the DOM has not reached.
  host.dataset.composerState = next;
  fitField(host);
  await applySurface(surface, profile);
  if (options.animate !== false) glide(host, before, profile?.motion);
  return { surface, grid };
}
