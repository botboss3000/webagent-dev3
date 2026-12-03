// Edge-swipe-to-open touch gesture for the phone layout. A one-finger horizontal drag that
// starts near the left or right screen edge and travels inward calls onLeft (from the left
// edge, moving right) or onRight (from the right edge, moving left). The zone and distance are
// edge_swipe in config/web/rubber-band.json. Listens in the capture phase so a page or chat handler
// that stops a touch cannot hide it. After a few pixels the swipe's direction is decided once:
// sideways (forgiving a diagonal) is claimed (preventDefault), as a sideways-scrolling table
// claims it, so it neither scrolls nor lets Chrome go back; up-down is left to scroll as usual. The counterpart of
// swipe-close.js. Returns a teardown.

import { rubberBand } from './rubber-band/rubber-band.js';

export function installEdgeSwipe({ onLeft, onRight, mobileQuery = '(max-width: 900px)', enabled = () => true } = {}) {
  let side = null;
  let startX = 0;
  let startY = 0;
  let threshold = 0;
  let locked = false;

  const isMobile = () => {
    try { return window.matchMedia(mobileQuery).matches; } catch { return true; }
  };

  const onStart = (event) => {
    side = null;
    if (!isMobile() || !enabled()) return;
    if (!event.touches || event.touches.length !== 1) return;
    const touch = event.touches[0];
    const { start_zone_px: edge, distance_px: distance } = rubberBand().edge_swipe;
    threshold = distance;
    locked = false;
    if (touch.clientX <= edge) side = 'left';
    else if (touch.clientX >= window.innerWidth - edge) side = 'right';
    else return;
    startX = touch.clientX;
    startY = touch.clientY;
  };

  const onMove = (event) => {
    if (!side) return;
    if (!event.touches || event.touches.length !== 1) { side = null; return; }
    const touch = event.touches[0];
    const dx = touch.clientX - startX;
    const dy = touch.clientY - startY;
    if (!locked) {
      const { lock_px: lock, horizontal_ratio: ratio } = rubberBand().edge_swipe;
      if (Math.max(Math.abs(dx), Math.abs(dy)) < lock) return;
      if (Math.abs(dx) < Math.abs(dy) * ratio) { side = null; return; }
      locked = true;
    }
    if (event.cancelable) event.preventDefault();
    const inward = side === 'left' ? dx : -dx;
    if (inward < threshold) return;
    const fire = side === 'left' ? onLeft : onRight;
    side = null;
    fire?.();
  };

  const onEnd = () => { side = null; };

  const options = { passive: true, capture: true };
  const claiming = { passive: false, capture: true };
  document.addEventListener('touchstart', onStart, options);
  document.addEventListener('touchmove', onMove, claiming);
  document.addEventListener('touchend', onEnd, options);
  document.addEventListener('touchcancel', onEnd, options);

  return () => {
    document.removeEventListener('touchstart', onStart, options);
    document.removeEventListener('touchmove', onMove, claiming);
    document.removeEventListener('touchend', onEnd, options);
    document.removeEventListener('touchcancel', onEnd, options);
  };
}
