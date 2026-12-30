// Press effect for every clickable control in web/, modelled on Android's navigation buttons.
// Down: the control shrinks and a wash of its own text colour fades in (a tint step: darker in
// light, lighter in dark), with a short vibration on touch. Release over it: it springs back,
// holds the wash a moment, then fades it out, with a lighter release vibration, and the click
// runs. Moving past the edge (plus a small slop) or scrolling cancels: no action, no vibration,
// and coming back onto it does not press it again. Settings: config/web/press.json.

const CONFIG = '/config/web/press.json';

const DEFAULTS = {
  scale_round: 0.92,
  scale_wide: 0.98,
  wash_opacity: 0.14,
  fade_in_ms: 80,
  hold_ms: 150,
  fade_out_ms: 250,
  release_ms: 150,
  cancel_slop_px: 8,
  vibrate: { enabled: true, down_ms: 10, up_ms: 6 },
};

// Round icon buttons take the full shrink; wide rows and text buttons a slight one.
// Any other element opts in with data-press="round" or data-press="wide".
const ROUND = '.composer-btn, .btn-icon, .icon-button';
const WIDE = '.nav-item, .account-button, .btn';
const TARGET = `[data-press], ${ROUND}, ${WIDE}`;

let settings = DEFAULTS;
let press = null;
let suppress = null;
let installed = false;

function targetOf(node) {
  const element = node instanceof Element ? node.closest(TARGET) : null;
  if (!element || element.matches(':disabled, [aria-disabled="true"]')) return null;
  if (!element.dataset.press) element.dataset.press = element.matches(ROUND) ? 'round' : 'wide';
  return element;
}

// A request, not proof: a missing API, a refusal or an error leaves the press working.
function vibrate(event, ms) {
  if (!settings.vibrate?.enabled || !ms || event.pointerType === 'mouse') return;
  try {
    navigator.vibrate?.(ms);
  } catch {
    // Vibration is optional feedback.
  }
}

function down(element) {
  clearTimeout(Number(element.dataset.pressTimer));
  element.dataset.pressState = 'down';
  element.dataset.pressWash = 'on';
}

// Springs back now; the wash stays until it has fully faded in plus the hold, then fades out.
function release(element, since) {
  delete element.dataset.pressState;
  const wait = Math.max(settings.fade_in_ms - (performance.now() - since), 0) + settings.hold_ms;
  element.dataset.pressTimer = String(setTimeout(() => delete element.dataset.pressWash, wait));
}

// A pointer that slid off stays blocked until the browser ends it: the click can arrive after any
// delay, even when the pointer came back onto the control. The ending is pointerup, or
// pointercancel when a touch becomes a scroll instead. A cancelled touch gets no pointerup.
const AFTER_RELEASE_MS = 1000;
function startExpiry(event) {
  if (suppress && suppress.pointerId === event.pointerId && suppress.until == null) {
    suppress.until = performance.now() + AFTER_RELEASE_MS;
  }
}

function cancel(event) {
  if (event?.type === 'pointercancel') startExpiry(event);
  if (!press) return;
  const { element, pointerId } = press;
  delete element.dataset.pressState;
  delete element.dataset.pressWash;
  const ended = event?.type === 'pointerup' || event?.type === 'pointercancel';
  suppress = { element, pointerId, until: ended ? performance.now() + AFTER_RELEASE_MS : null };
  press = null;
}

function outside(event) {
  const rect = press.element.getBoundingClientRect();
  const slop = settings.cancel_slop_px;
  return (
    event.clientX < rect.left - slop ||
    event.clientX > rect.right + slop ||
    event.clientY < rect.top - slop ||
    event.clientY > rect.bottom + slop
  );
}

function onPointerDown(event) {
  if (event.button !== 0 || !event.isPrimary) return;
  const element = targetOf(event.target);
  if (!element) return;
  suppress = null;
  press = { element, pointerId: event.pointerId, since: performance.now() };
  down(element);
  vibrate(event, settings.vibrate?.down_ms);
}

function onPointerMove(event) {
  if (press && event.pointerId === press.pointerId && outside(event)) cancel(event);
}

function onPointerUp(event) {
  startExpiry(event);
  if (!press || event.pointerId !== press.pointerId) return;
  if (outside(event)) return cancel(event);
  release(press.element, press.since);
  vibrate(event, settings.vibrate?.up_ms);
  press = null;
}

// A cancelled press must not activate, whatever the browser decides about the click.
function onClick(event) {
  if (!suppress) return;
  if (suppress.until != null && performance.now() > suppress.until) {
    suppress = null;
    return;
  }
  if (suppress.element.contains(event.target)) {
    event.preventDefault();
    event.stopImmediatePropagation();
  }
  suppress = null;
}

// Keyboard presses get the same look and no vibration.
function onKeyDown(event) {
  if (event.repeat || (event.key !== 'Enter' && event.key !== ' ')) return;
  const element = targetOf(event.target);
  if (!element) return;
  element.dataset.pressSince = String(performance.now());
  down(element);
}

function onKeyUp(event) {
  if (event.key !== 'Enter' && event.key !== ' ') return;
  const element = event.target instanceof Element ? event.target.closest('[data-press-state]') : null;
  if (element) release(element, Number(element.dataset.pressSince) || 0);
}

function applySettings(root) {
  const set = (name, value) => root.style.setProperty(name, value);
  set('--press-scale-round', String(settings.scale_round));
  set('--press-scale-wide', String(settings.scale_wide));
  set('--press-wash-opacity', String(settings.wash_opacity));
  set('--press-in', `${settings.fade_in_ms}ms`);
  set('--press-out', `${settings.fade_out_ms}ms`);
  set('--press-release', `${settings.release_ms}ms`);
}

async function loadSettings() {
  try {
    const response = await fetch(CONFIG, { headers: { accept: 'application/json' } });
    if (!response.ok) return DEFAULTS;
    const loaded = await response.json();
    return { ...DEFAULTS, ...loaded, vibrate: { ...DEFAULTS.vibrate, ...(loaded.vibrate || {}) } };
  } catch {
    return DEFAULTS;
  }
}

/* Installs the press effect once for the whole document. Listeners capture at the window, so a
   control's own handler or an open confirm dialog that stops propagation cannot skip the effect or
   the cancelled-click guard. */
export async function installPress(root = window) {
  if (installed) return;
  installed = true;
  const options = { capture: true, passive: true };
  root.addEventListener('pointerdown', onPointerDown, options);
  root.addEventListener('pointermove', onPointerMove, options);
  root.addEventListener('pointerup', onPointerUp, options);
  root.addEventListener('pointercancel', cancel, options);
  root.addEventListener('click', onClick, { capture: true });
  root.addEventListener('keydown', onKeyDown, options);
  root.addEventListener('keyup', onKeyUp, options);
  applySettings(document.documentElement);
  settings = await loadSettings();
  applySettings(document.documentElement);
}
