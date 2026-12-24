// A colour change sweeps across the app instead of switching at once: the new colours spread as a
// soft-edged circle from where the change began (the chat panel, or the theme button pressed).
// The browser's view transition holds a picture of the old colours under the live page, so no
// element animates its own colour. Without that support, with reduced motion, in a hidden tab or
// while the app boots, the change is instant.

const DURATION_MS = 700;
// Width of the circle's faded edge; tokens.css draws the mask with the same number.
const EDGE_PX = 220;

let running = null;

/** Runs `change` (which repaints the page) behind a wave from `origin` `{ x, y }`, the top centre when absent. */
export function waveColours(change, origin = null) {
  const root = document.documentElement;
  if (!document.startViewTransition || document.hidden || document.body.classList.contains('is-booting')
    || matchMedia('(prefers-reduced-motion: reduce)').matches) {
    change();
    return;
  }
  const { x, y } = origin || { x: innerWidth / 2, y: 0 };
  root.style.setProperty('--wave-x', `${Math.round(x)}px`);
  root.style.setProperty('--wave-y', `${Math.round(y)}px`);
  root.dataset.colourWave = '';
  const wave = document.startViewTransition(change);
  running = wave;
  wave.ready.then(() => {
    const reach = Math.hypot(Math.max(x, innerWidth - x), Math.max(y, innerHeight - y)) + EDGE_PX;
    root.animate({ '--wave-radius': ['0px', `${Math.ceil(reach)}px`] },
      { duration: DURATION_MS, easing: 'cubic-bezier(0.4, 0, 0.2, 1)', fill: 'both', pseudoElement: '::view-transition-new(root)' });
  }).catch(() => { /* skipped: the colours are already in place */ });
  // A newer wave takes over the page from this one and clears up after itself.
  wave.finished.catch(() => {}).then(() => {
    if (running !== wave) return;
    running = null;
    delete root.dataset.colourWave;
  });
}
