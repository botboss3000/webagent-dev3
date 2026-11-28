// Builds the composer grid: three rows of three cells, each cell listing control ids
// that come from config/web/chat/chat-footer.json. A control the config does not name
// is not rendered, and a row with no controls takes no space.

import { paintSurface } from '../../components/appearance/appearance.js';
import { applyControlBoxes, boxHeight } from '../../components/control-box/control-box.js';

const CONFIG = '/config/web/chat/chat-footer.json';

const CONTROLS = {
  input: () => import('../controls/input/input.js'),
  attach: () => import('../controls/attach/attach.js'),
  mode: () => import('../controls/mode/mode.js'),
  stop: () => import('../controls/stop/stop.js'),
  mic: () => import('../controls/mic/mic.js'),
  send: () => import('../controls/send/send.js'),
};

// The layout used when chat-footer.json cannot be read, so the composer never disappears:
// the field beside its buttons when idle, the field above them when active.
const BUILT_IN = {
  common: {
    idle: { rows: { '1': { left: ['attach'], center: ['input'], right: ['stop', 'mic', 'send'] } } },
    active: {
      rows: {
        '1': { left: [], center: ['input'], right: [] },
        '2': { left: ['attach'], center: [], right: ['stop', 'mic', 'send'] },
      },
    },
  },
};

// What the bar and any control without its own surface block look like: a solid fill in the
// page background colour, no border, round (the bar a pill, each button a circle), and the
// theme's text colour (black in light, white in dark) for text and icons. The input has no fill
// of its own, so it shows the bar behind it.
const BAR_DEFAULT = { style: 'plain', fill: 'page', ink: 'theme' };
const CONTROL_DEFAULT = { style: 'plain', fill: 'page', ink: 'inherit', radius_px: 'pill' };
const INPUT_DEFAULT = { style: 'plain', fill: null, ink: 'inherit' };

const ROWS = 3;
const CELLS = ['left', 'center', 'right'];

// The profile the composer mounted with, reused for state changes: a focus switch must not
// wait on another config fetch, or the bar lags behind the keyboard.
let mountedProfile = null;

/* Objects merge, arrays replace, null inherits — the rule the config documents. */
function merge(base, override) {
  if (override === null || override === undefined) return base;
  if (Array.isArray(override)) return override;
  if (typeof override !== 'object') return override;
  const merged = { ...(base || {}) };
  for (const [key, value] of Object.entries(override)) {
    merged[key] = merge(base?.[key], value);
  }
  return merged;
}

async function loadConfig() {
  try {
    const response = await fetch(CONFIG, { headers: { accept: 'application/json' } });
    if (response.ok) return await response.json();
    console.warn(`composer: ${CONFIG} answered ${response.status}; using the built-in layout`);
  } catch (error) {
    console.warn(`composer: ${CONFIG} unreadable; using the built-in layout`, error);
  }
  return BUILT_IN;
}

function composerProfile(config) {
  const common = config?.common || {};
  const narrow = window.matchMedia('(max-width: 800px)').matches;
  return merge(common, config?.[narrow ? 'mobile' : 'desktop'] || {});
}

/* Mounts one control with the settings config gives it. A control switched off in config
   is not rendered, so a slot can be retired without editing the rows. */
async function control(id, settings = {}) {
  if (settings.enabled === false) return null;
  const load = CONTROLS[id];
  if (!load) return null;
  try {
    const module = await load();
    return module.create ? module.create(settings) : null;
  } catch {
    return null;
  }
}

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
  const spec = { ...BAR_DEFAULT, ...(profile?.surface || {}) };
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
  // the same pill ends as a one-row one, so the shape does not change between idle and active.
  surface.style.setProperty('--composer-radius', `${spec.radius_px ?? tallest / 2}px`);
  surface.style.padding = pxBox(spec.padding_px);
  // The gap between the bar and the panel's edges.
  surface.style.margin = pxBox(spec.margin_px);
  // Paint and ink come from the shared resolver: the colour lands synchronously, then the recipe.
  void paintSurface(surface, spec);
  // Every rendered control is painted: its own surface block, else the transparent default.
  for (const painted of surface.querySelectorAll('.composer-btn, .composer-input')) {
    const id = painted.classList.contains('composer-input')
      ? 'input'
      : [...painted.classList].find((name) => name.startsWith('composer-btn-'))?.slice('composer-btn-'.length);
    void paintSurface(painted, profile?.controls?.[id]?.surface || (id === 'input' ? INPUT_DEFAULT : CONTROL_DEFAULT));
  }
}

/* Rows are keyed by number, so a profile can override one row and inherit the rest. */
function rowSpecs(rows) {
  if (!rows || typeof rows !== 'object') return [];
  return Object.keys(rows)
    .sort((a, b) => Number(a) - Number(b))
    .map((key) => rows[key] || {});
}

/* Renders one state (active or idle) into a fresh bar: the surface plus its grid. */
async function renderComposer(host, profile, state) {
  const rows = rowSpecs(profile?.[state]?.rows);
  const grid = document.createElement('div');
  grid.className = 'composer-grid';
  grid.dataset.composerState = state;

  for (let index = 0; index < Math.max(ROWS, rows.length); index += 1) {
    const spec = rows[index] || {};
    const row = document.createElement('div');
    row.className = 'composer-row';
    row.dataset.composerRow = String(index + 1);
    let filled = 0;
    for (const cellName of CELLS) {
      const cell = document.createElement('div');
      cell.className = `composer-cell composer-cell-${cellName}`;
      cell.dataset.composerCell = cellName;
      for (const id of spec[cellName] || []) {
        const element = await control(id, profile?.controls?.[id] || {});
        if (element) {
          cell.append(element);
          filled += 1;
        }
      }
      row.append(cell);
    }
    if (filled > 0) grid.append(row);
  }

  const surface = document.createElement('div');
  surface.className = 'composer-surface';
  surface.append(grid);
  applyControlSizes(surface, profile);
  host.replaceChildren(surface);
  await applySurface(surface, profile);
  return { surface, grid };
}

/* Keeps what the field holds, where its caret sits and whether it owns focus, so a state
   change can rebuild the grid without interrupting typing. */
function snapshotField(host) {
  const field = host.querySelector('.composer-input');
  if (!field) return null;
  return {
    value: field.value,
    start: field.selectionStart,
    end: field.selectionEnd,
    focused: document.activeElement === field,
  };
}

function restoreField(host, saved) {
  if (!saved) return;
  const field = host.querySelector('.composer-input');
  if (!field) return;
  field.value = saved.value;
  if (typeof saved.start === 'number' && typeof field.setSelectionRange === 'function') {
    try {
      field.setSelectionRange(saved.start, saved.end);
    } catch {
      // A field that cannot take a selection keeps its value; the caret lands at the end.
    }
  }
  if (saved.focused) field.focus({ preventScroll: true });
}

/* Switches the composer between idle and active without losing the draft, caret or focus. */
export async function applyComposerState(host, state) {
  if (!host) return null;
  const next = state === 'idle' ? 'idle' : 'active';
  if (host.dataset.composerState === next) return null;
  const saved = snapshotField(host);
  const mounted = await setComposerState(host, next);
  restoreField(host, saved);
  return mounted;
}

/* Idle while the field is empty and unfocused; active once it holds text or owns focus. */
function wireComposerState(host) {
  const sync = () => {
    const field = host.querySelector('.composer-input');
    if (!field) return;
    const engaged = host.matches(':focus-within') || host.hasAttribute('data-hold-active') || field.value.trim() !== '';
    void applyComposerState(host, engaged ? 'active' : 'idle');
  };
  host.addEventListener('focusin', sync);
  host.addEventListener('focusout', () => setTimeout(sync, 0));
  host.addEventListener('input', sync);
  // The mode panel (controls/mode) holds the composer open and tells it when it lets go.
  new MutationObserver(sync).observe(host, { attributes: true, attributeFilter: ['data-hold-active'] });
}

/* Mounts the composer into the region the chat partial provides (#composer). */
export async function mountComposer(host) {
  if (!host) return null;
  const config = await loadConfig();
  const profile = composerProfile(config);
  // An untouched composer starts idle: one row, the field beside its buttons. A mount whose
  // config carries no idle shape stays active, because idle would render nothing at all.
  const requested = host.dataset.composerState;
  const state =
    requested === 'active' || requested === 'idle'
      ? requested
      : profile?.idle?.rows
        ? 'idle'
        : 'active';
  const mounted = await renderComposer(host, profile, state);
  mountedProfile = profile;
  host.dataset.composerState = state;
  host.dataset.mounted = 'yes';
  wireComposerState(host);
  return { ...mounted, profile };
}

/* Where the bar and each control sit, relative to the bar's own top left, so a state change can
   slide every control from its old place to its new one. */
function measure(host) {
  const surface = host.querySelector('.composer-surface');
  if (!surface) return null;
  const box = surface.getBoundingClientRect();
  const parts = new Map();
  for (const element of surface.querySelectorAll('.composer-btn, .composer-input')) {
    const rect = element.getBoundingClientRect();
    parts.set(element.classList.contains('composer-input') ? 'input' : [...element.classList].find((name) => name.startsWith('composer-btn-')), { x: rect.left - box.left, y: rect.top - box.top, w: rect.width });
  }
  return { height: box.height, parts };
}

/* Glides the new layout in from the old one with the Web Animations API: the bar's height
   grows or shrinks, controls that existed before slide to their new cells, and new ones fade
   in out of a blur. Timing comes from the motion block of chat-footer.json (duration_ms 0
   switches it off); the page's reduced-motion setting always does. */
function glide(host, before, motion) {
  const duration = typeof motion?.duration_ms === 'number' ? motion.duration_ms : 0;
  const surface = host.querySelector('.composer-surface');
  if (!before || !surface || duration <= 0 || window.matchMedia('(prefers-reduced-motion: reduce)').matches) return;
  const easing = motion.easing || 'cubic-bezier(0.22, 1, 0.36, 1)';
  const box = surface.getBoundingClientRect();
  const options = { duration, easing, fill: 'backwards' };
  if (Math.abs(before.height - box.height) > 1) {
    surface.animate([{ height: `${before.height}px`, overflow: 'hidden' }, { height: `${box.height}px`, overflow: 'hidden' }], options);
  }
  const blur = typeof motion.reveal_blur_px === 'number' ? motion.reveal_blur_px : 0;
  for (const element of surface.querySelectorAll('.composer-btn, .composer-input')) {
    const key = element.classList.contains('composer-input') ? 'input' : [...element.classList].find((name) => name.startsWith('composer-btn-'));
    const was = before.parts.get(key);
    const rect = element.getBoundingClientRect();
    if (was) {
      const dx = was.x - (rect.left - box.left);
      const dy = was.y - (rect.top - box.top);
      if (dx || dy) element.animate([{ translate: `${dx}px ${dy}px` }, { translate: '0 0' }], options);
    } else {
      element.animate([{ opacity: 0, filter: `blur(${blur}px)` }, { opacity: 1, filter: 'blur(0px)' }], { ...options, delay: duration * 0.25 });
    }
  }
}

/* Switches between the active and idle geometry from the same config. The mount's profile is
   reused so the change lands on the next frame instead of after a config round trip. */
export async function setComposerState(host, state) {
  if (!host) return null;
  const profile = mountedProfile || composerProfile(await loadConfig());
  const next = state === 'idle' ? 'idle' : 'active';
  const before = measure(host);
  const mounted = await renderComposer(host, profile, next);
  glide(host, before, profile?.motion);
  // Written after the grid exists, so the dataset never claims a state the DOM has not reached.
  host.dataset.composerState = next;
  return mounted;
}
