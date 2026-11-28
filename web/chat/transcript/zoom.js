// Zoom for the transcript: a two-finger pinch, or Ctrl+wheel (a trackpad pinch or Ctrl+scroll),
// scales the message text only, never the app. The level is CSS zoom on the transcript's rows, so
// the header and composer clearance stay put while scrolling follows the content; it is kept in
// this browser. A small chip under the header shows the level with - / + / reset and fades away.
// Both gestures are damped: a 2x finger spread zooms about 1.12x, a trackpad notch about 10%.
import { icon } from '../../components/icon/icon.js';

const KEY = 'chatZoomLevel';
const PINCH_SENSITIVITY = 0.12;
const WHEEL_SENSITIVITY = 0.001;

/** Level for a pinch whose finger distance is `ratio` times its starting distance. */
export const pinchZoom = (start, ratio, clamp) => clamp(start * (1 + PINCH_SENSITIVITY * (ratio - 1)));
/** Level after a Ctrl+wheel event; line and page deltas are normalised to pixels. */
export const wheelZoom = (zoom, deltaY, deltaMode, clamp) => clamp(zoom * Math.exp(-(deltaMode === 1 ? deltaY * 16 : deltaMode === 2 ? deltaY * 100 : deltaY) * WHEEL_SENSITIVITY));

/** Mounts zoom on `scroller`/`inner`; the chip sits in `root` below `header`. Returns the disposer. */
export function mountZoom({ root, scroller, inner, header, config = {} }) {
  // Without layout-affecting CSS zoom a transform would scale pixels but not scroll geometry.
  if (config.enabled === false || !('zoom' in document.documentElement.style)) return () => {};
  const min = typeof config.min === 'number' ? config.min : 0.7;
  const max = typeof config.max === 'number' ? config.max : 2.5;
  const step = typeof config.step === 'number' ? config.step : 0.1;
  const hideMs = typeof config.chip_hide_ms === 'number' ? config.chip_hide_ms : 2000;
  const clamp = (value) => Math.min(max, Math.max(min, value));
  const abort = new AbortController();
  const { signal } = abort;
  let zoom = 1;
  let chip = null;
  let level = null;
  let hideTimer = 0;
  let startDistance = 0;
  let startZoom = 1;
  try { const saved = parseFloat(localStorage.getItem(KEY)); if (Number.isFinite(saved)) zoom = clamp(saved); } catch { /* Zoom still works without memory. */ }
  const apply = () => (zoom === 1 ? inner.style.removeProperty('--v3-chat-zoom') : inner.style.setProperty('--v3-chat-zoom', String(zoom)));

  function showChip() {
    if (!chip) {
      chip = document.createElement('div');
      chip.className = 'chat-zoom-chip';
      chip.setAttribute('role', 'group');
      chip.setAttribute('aria-label', 'Chat zoom');
      const button = (action, label, name) => {
        const node = Object.assign(document.createElement('button'), { type: 'button', className: 'chat-zoom-btn', title: label });
        node.dataset.zoom = action;
        node.setAttribute('aria-label', label);
        node.innerHTML = icon(name, 15);
        return node;
      };
      level = Object.assign(document.createElement('span'), { className: 'chat-zoom-level' });
      level.setAttribute('aria-live', 'polite');
      chip.append(button('out', 'Zoom out', 'minus'), level, button('in', 'Zoom in', 'plus'), button('reset', 'Reset to 100%', 'reset'));
      chip.addEventListener('click', (event) => {
        const action = event.target.closest('button[data-zoom]')?.dataset.zoom;
        if (action) set(action === 'in' ? zoom + step : action === 'out' ? zoom - step : 1);
      });
      root.append(chip);
    }
    chip.style.top = `${Math.round((header?.getBoundingClientRect().height || 0) + 8)}px`;
    level.textContent = `${Math.round(zoom * 100)}%`;
    chip.hidden = false;
    chip.classList.remove('is-fading');
    clearTimeout(hideTimer);
    hideTimer = setTimeout(() => chip.classList.add('is-fading'), hideMs);
  }
  function set(next) {
    next = clamp(next);
    if (Math.abs(next - zoom) < 1e-6) return;
    zoom = next;
    apply();
    showChip();
    try { localStorage.setItem(KEY, String(zoom)); } catch { /* Not remembered. */ }
  }

  scroller.addEventListener('wheel', (event) => {
    if (!event.ctrlKey) return;
    event.preventDefault();
    set(wheelZoom(zoom, event.deltaY, event.deltaMode, clamp));
  }, { passive: false, signal });
  const distance = (touches) => Math.hypot(touches[0].clientX - touches[1].clientX, touches[0].clientY - touches[1].clientY);
  scroller.addEventListener('touchstart', (event) => {
    if (event.touches.length < 2) return;
    // The browser's own page pinch must not run on top of this one.
    if (event.cancelable) event.preventDefault();
    startDistance = distance(event.touches);
    startZoom = zoom;
  }, { passive: false, signal });
  scroller.addEventListener('touchmove', (event) => {
    if (event.touches.length < 2 || !startDistance) return;
    if (event.cancelable) event.preventDefault();
    const current = distance(event.touches);
    if (current) set(pinchZoom(startZoom, current / startDistance, clamp));
  }, { passive: false, signal });
  for (const type of ['touchend', 'touchcancel']) scroller.addEventListener(type, () => { startDistance = 0; }, { passive: true, signal });
  apply();
  return () => { abort.abort(); clearTimeout(hideTimer); chip?.remove(); inner.style.removeProperty('--v3-chat-zoom'); };
}
