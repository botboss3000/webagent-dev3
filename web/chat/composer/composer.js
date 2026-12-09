// Builds the composer grid: three rows of three cells, each cell listing control ids
// that come from config/web/chat/chat-footer.json, resolved for the mount's profile and agent
// (components/chat-config). A control the config does not name
// is not rendered, and a row with no controls takes no space.

import { paintSurface as paintWithStyles } from '../../components/appearance/appearance.js';
import { agentStylesOf, loadChatConfig } from '../../components/chat-config/chat-config.js';
import { applyControlBoxes, boxHeight } from '../../components/control-box/control-box.js';


const CONTROLS = {
  input: () => import('../controls/input/input.js'),
  attach: () => import('../controls/attach/attach.js'),
  mode: () => import('../controls/mode/mode.js'),
  models: () => import('../controls/models/models.js'),
  'chat-options': () => import('../controls/chat-options/chat-options.js'),
  'context-summary': () => import('../controls/context-summary/context-summary.js'),
  stop: () => import('../controls/stop/stop.js'),
  mic: () => import('../controls/mic/mic.js'),
  send: () => import('../controls/send/send.js'),
};

// The layout used when chat-footer.json cannot be read, so the composer never disappears:
// the field beside its buttons when idle, the field above them when active.
const BUILT_IN = {
  idle: { rows: { '1': { left: ['chat-options'], center: ['input'], right: ['stop', 'mic', 'send'] } } },
  active: {
    rows: {
      '1': { left: [], center: ['input'], right: [] },
      '2': { left: ['chat-options'], center: [], right: ['stop', 'mic', 'send'] },
    },
  },
};

// The single default input configuration. Used only when input config is absent or zeroed out,
// so an unconfigured chat-footer.json still renders a usable single-line composer.
const DEFAULT_INPUT = {
  font_size_px: 16,
  line_height_px: 22,
  padding_top_px: 0,
  padding_right_px: 0,
  padding_bottom_px: 0,
  padding_left_px: 0,
  idle: { min_lines: 1, max_lines: 1 },
  active: { min_lines: 1, max_lines: 4 },
};

// What the bar and any control without its own surface block look like: a solid fill in the
// page background colour, no border, round (the bar a pill, each button a circle), and the
// theme's text colour (black in light, white in dark) for text and icons. The input has no fill
// of its own, so it shows the bar behind it.
const BAR_DEFAULT = { style: 'plain', fill: 'page', ink: 'theme' };
const CONTROL_DEFAULT = { style: 'plain', fill: 'page', ink: 'inherit', radius_px: 'pill' };
const INPUT_DEFAULT = { style: 'plain', fill: null, ink: 'inherit' };

const CELLS = ['left', 'center', 'right'];

// The profile the composer mounted with, reused for state changes: a focus switch must not
// wait on another config fetch, or the bar lags behind the keyboard.
let mountedProfile = null;

// What the composer mounted for, so a state change reads the same document without a fetch.
let mountedFor = { agent: '', profile: 'desktop' };

/* The server resolves common, profile and the agent's overlay into one flat document. */
function loadProfile({ agent, profile }) {
  return loadChatConfig('chat-footer.json', { agent, profile, fallback: BUILT_IN });
}

/* The surface painter: the agent's own style recipes lie over the shared ones. */
const paintSurface = (element, surface, profile) => paintWithStyles(element, surface, agentStylesOf(profile));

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
  // Half the tallest button, not the field: the field grows with its text and must not reshape the bar.
  const buttons = [...surface.querySelectorAll('.composer-btn')].reduce((max, el) => Math.max(max, boxHeight(el)), 0);
  surface.style.setProperty('--composer-radius', `${spec.radius_px ?? buttons / 2}px`);
  surface.style.padding = pxBox(spec.padding_px);
  // The gap between the bar and the panel's edges.
  surface.style.margin = pxBox(spec.margin_px);
  // Paint and ink come from the shared resolver: the colour lands synchronously, then the recipe.
  void paintSurface(surface, spec, profile);
  // Every rendered control is painted: its own surface block, else the transparent default.
  for (const painted of surface.querySelectorAll('.composer-btn, .composer-input')) {
    const id = painted.classList.contains('composer-input')
      ? 'input'
      : [...painted.classList].find((name) => name.startsWith('composer-btn-'))?.slice('composer-btn-'.length);
    void paintSurface(painted, profile?.controls?.[id]?.surface || (id === 'input' ? INPUT_DEFAULT : CONTROL_DEFAULT), profile);
  }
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
  for (const state of ['idle', 'active']) {
    for (const row of rowSpecs(profile?.[state]?.rows)) {
      for (const cell of CELLS) for (const id of row[cell] || []) if (!ids.includes(id)) ids.push(id);
    }
  }
  const mounted = new Map();
  for (const id of ids) {
    const element = await control(id, profile?.controls?.[id] || {});
    if (element) mounted.set(id, element);
  }
  return mounted;
}

/* One state's placement: a grid-template-areas string and column sizes where each control is
   its own named area. Rows line up on shared tracks: left controls take auto tracks from the
   left, right controls from the right, and the centre control spans whatever is between. A row
   with no mounted control is left out and takes no space. */
function planState(profile, state, mounted) {
  const rows = rowSpecs(profile?.[state]?.rows)
    .map((row) => Object.fromEntries(CELLS.map((cell) => [cell, (row[cell] || []).filter((id) => mounted.has(id))])))
    .filter((row) => CELLS.some((cell) => row[cell].length));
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

/* Places the mounted controls for one state and hides the ones it does not use. */
function placeControls(grid, profile, state, mounted) {
  const plan = planState(profile, state, mounted);
  grid.style.gridTemplateAreas = plan.areas;
  grid.style.gridTemplateColumns = plan.columns;
  grid.dataset.composerState = state;
  for (const [id, element] of mounted) {
    const used = plan.align.has(id);
    element.hidden = !used;
    element.style.gridArea = used ? id : '';
    element.style.justifySelf = plan.align.get(id) || '';
  }
}

let mountedControls = null;

/* Builds the bar once: the surface, the grid and every control. */
async function renderComposer(host, profile, state) {
  const mounted = await mountControls(profile);
  mountedControls = mounted;
  const grid = document.createElement('div');
  grid.className = 'composer-grid';
  for (const [id, element] of mounted) {
    element.dataset.composerControl = id;
    grid.append(element);
  }
  placeControls(grid, profile, state, mounted);
  const surface = document.createElement('div');
  surface.className = 'composer-surface';
  surface.append(grid);
  applyControlSizes(surface, profile);
  host.replaceChildren(surface);
  await applySurface(surface, profile);
  mountedProfile = profile;
  host.dataset.composerState = state;
  fitField(host);
  return { surface, grid };
}

/* Switches the composer between idle and active: the same controls move to their new places. */
export async function applyComposerState(host, state) {
  if (!host) return null;
  const next = state === 'idle' ? 'idle' : 'active';
  if (host.dataset.composerState === next) return null;
  return setComposerState(host, next);
}

/* Idle while the field is empty and unfocused; active once it holds text, owns focus or has
   the mode panel open. */
function wireComposerState(host) {
  const sync = () => {
    const field = host.querySelector('.composer-input');
    if (!field) return;
    const engaged = host.matches(':focus-within') || host.hasAttribute('data-hold-active') || document.body.classList.contains('kb-open') || field.value.trim() !== '';
    void applyComposerState(host, engaged ? 'active' : 'idle');
  };
  host.addEventListener('focusin', sync);
  host.addEventListener('focusout', () => setTimeout(sync, 0));
  host.addEventListener('input', sync);
  host.addEventListener('input', () => fitField(host, true));
  // Touching anything in the bar but the field keeps the field focused, so the composer stays
  // active and the phone's keyboard stays up. A press on a button still clicks; only the focus
  // change is cancelled. A tap on the bar itself (no control) focuses the field. Touch browsers
  // fire mousedown only after the finger lifts, so pointerdown is cancelled too (that suppresses
  // the compatibility mousedown and its focus change, never the click). Send blurs the field
  // itself (chat/session/session.js) so the keyboard drops and the messages show.
  const keepFocus = (event) => {
    const field = host.querySelector('.composer-input');
    if (field && event.target !== field && document.activeElement === field) event.preventDefault();
  };
  host.addEventListener('pointerdown', keepFocus);
  host.addEventListener('mousedown', keepFocus);
  host.addEventListener('click', (event) => {
    if (event.target.closest('button, a, input, textarea, select')) return;
    host.querySelector('.composer-input')?.focus({ preventScroll: true });
  });
  // The mode panel (controls/mode) holds the composer open and tells it when it lets go.
  new MutationObserver(sync).observe(host, { attributes: true, attributeFilter: ['data-hold-active'] });
  // An open phone keyboard (body.kb-open, set by shell/viewport.js) means the field is being used,
  // whatever focus does during its animation, so the composer stays in its active shape.
  new MutationObserver(sync).observe(document.body, { attributes: true, attributeFilter: ['class'] });
}

/* Mounts the composer into the region the chat partial provides (#composer). */
export async function mountComposer(host, profileName = 'desktop', agent = '') {
  if (!host) return null;
  mountedFor = { agent, profile: profileName };
  const profile = await loadProfile(mountedFor);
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

function numberOr(value, fallback) {
  return typeof value === 'number' && Number.isFinite(value) && value > 0 ? value : fallback;
}
function linesOr(value, fallback) {
  return typeof value === 'number' && Number.isFinite(value) && value > 0 ? Math.floor(value) : fallback;
}

/* Sizes the field from controls.input in chat-footer.json by number of lines, not fixed pixels.
   min_lines/max_lines define how many lines of text the field holds per state (idle/active).
   Padding is added on top of that line area (border-box total height = lines*lineHeight + padY),
   so padding never clips text. When font/line height are not configured, the rendered (computed)
   line height is measured and used. A zeroed/unconfigured input falls back to DEFAULT_INPUT so a
   single-line composer remains usable. */
function fitField(host, animate = false) {
  const field = host.querySelector('.composer-input');
  if (!field) return;
  const raw = mountedProfile?.controls?.input || {};
  const state = host.dataset.composerState === 'active' ? 'active' : 'idle';
  const limits = raw[state] || {};
  const defaults = DEFAULT_INPUT[state] || DEFAULT_INPUT.idle;
  const minLines = linesOr(limits.min_lines, defaults.min_lines);
  const maxLines = Math.max(minLines, linesOr(limits.max_lines, defaults.max_lines));

  const pad = (v, d) => (typeof v === 'number' && Number.isFinite(v) && v >= 0 ? v : d);
  const padY = pad(raw.padding_top_px, DEFAULT_INPUT.padding_top_px) + pad(raw.padding_bottom_px, DEFAULT_INPUT.padding_bottom_px);

  const fontSize = numberOr(raw.font_size_px, null);
  if (fontSize) field.style.fontSize = `${fontSize}px`; else field.style.fontSize = '';

  const configuredLine = numberOr(raw.line_height_px, null);
  if (configuredLine) field.style.lineHeight = `${configuredLine}px`; else field.style.lineHeight = '';

  // Measure the actual rendered line height (resolved to px) so line counts match the font.
  let lineHeight = configuredLine;
  if (!lineHeight) {
    const computed = parseFloat(getComputedStyle(field).lineHeight);
    if (Number.isFinite(computed) && computed > 0) lineHeight = computed;
  }
  if (!lineHeight) {
    const computedFont = parseFloat(getComputedStyle(field).fontSize);
    lineHeight = Number.isFinite(computedFont) && computedFont > 0 ? computedFont * 1.35 : DEFAULT_INPUT.line_height_px;
  }

  const minHeight = minLines * lineHeight + padY;
  const maxHeight = maxLines * lineHeight + padY;
  field.style.minHeight = `${minHeight}px`;
  field.style.maxHeight = `${maxHeight}px`;

  const previous = field.offsetHeight;
  field.style.transition = 'none';
  field.style.height = 'auto';
  const content = Math.max(0, field.scrollHeight - padY);
  const wantedLines = Math.min(maxLines, Math.max(minLines, Math.ceil(content / lineHeight - 0.01)));
  const wanted = wantedLines * lineHeight + padY;
  if (animate && previous) {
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
  for (const element of surface.querySelectorAll('[data-composer-control]')) {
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
  const final = new Map([...surface.querySelectorAll('[data-composer-control]')]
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
  for (const element of surface.querySelectorAll('[data-composer-control]')) {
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

/* Switches between the active and idle geometry from the same config, moving the one set of
   controls and gliding them there. The mount's profile is reused so the change starts on the
   next frame instead of after a config round trip. */
export async function setComposerState(host, state) {
  if (!host) return null;
  const profile = mountedProfile || await loadProfile(mountedFor);
  const next = state === 'idle' ? 'idle' : 'active';
  const grid = host.querySelector('.composer-grid');
  const surface = host.querySelector('.composer-surface');
  if (!grid || !surface || !mountedControls) return renderComposer(host, profile, next);
  const before = measure(host);
  placeControls(grid, profile, next, mountedControls);
  // Written with the layout, so the dataset never claims a state the DOM has not reached.
  host.dataset.composerState = next;
  fitField(host);
  await applySurface(surface, profile);
  glide(host, before, profile?.motion);
  return { surface, grid };
}
