// Swipe-to-close touch gesture for drawers/panels that slide in from an edge.
// Used in mobile mode for the sidebar drawer and the chat shelves. A horizontal
// drag in the close direction past the threshold closes the surface; a shorter
// or vertical-dominant gesture snaps back. Returns a teardown function.
//
//   direction: 'left'  -> close when the finger moves left  (left-edge drawer)
//              'right' -> close when the finger moves right (right-edge shelf)
//
// Pulled the other way (further open) the surface stretches on the shared rubber band's
// overswipe profile (config/web/rubber-band.json) and springs back on release.

import { band, rubberBand, springTransition } from './rubber-band/rubber-band.js';

export function installSwipeClose(element, close, { direction = 'right', threshold = 44, mobileQuery = '(max-width: 900px)' } = {}) {
  if (!element) return () => {};
  let startX = 0;
  let startY = 0;
  let lastX = 0;
  let tracking = false;
  let dragging = false;

  const isMobile = () => {
    try { return window.matchMedia(mobileQuery).matches; } catch { return true; }
  };

  const onStart = (event) => {
    if (!isMobile()) return;
    if (!event.touches || event.touches.length !== 1) return;
    const touch = event.touches[0];
    tracking = true;
    dragging = false;
    startX = touch.clientX;
    startY = touch.clientY;
    lastX = startX;
  };

  const onMove = (event) => {
    if (!tracking || !isMobile()) return;
    if (!event.touches || event.touches.length !== 1) return;
    const touch = event.touches[0];
    const dx = touch.clientX - startX;
    const dy = touch.clientY - startY;
    if (!dragging) {
      if (Math.abs(dx) < 8) return;
      if (Math.abs(dy) > Math.abs(dx)) { tracking = false; return; }
      dragging = true;
      element.style.transition = 'none';
    }
    lastX = touch.clientX;
    const delta = touch.clientX - startX;
    const closing = direction === 'left' ? delta < 0 : delta > 0;
    const stretch = rubberBand().overswipe.enabled ? band(delta, 'overswipe') : 0;
    const offset = closing ? delta : stretch;
    element.style.transform = `translateX(${offset}px)`;
    if (event.cancelable) event.preventDefault();
  };

  const onEnd = () => {
    if (!tracking) return;
    const dx = lastX - startX;
    tracking = false;
    if (dragging) {
      const shouldClose = direction === 'left' ? dx <= -threshold : dx >= threshold;
      // A stretch further open springs back; a short close drag returns as before.
      const stretched = direction === 'left' ? dx > 0 : dx < 0;
      element.style.transition = stretched ? springTransition() : '';
      element.style.transform = '';
      if (stretched) setTimeout(() => { element.style.transition = ''; }, rubberBand().spring.release_ms);
      if (shouldClose) close();
    } else {
      element.style.transition = '';
      element.style.transform = '';
    }
    dragging = false;
  };

  element.addEventListener('touchstart', onStart, { passive: true });
  element.addEventListener('touchmove', onMove, { passive: false });
  element.addEventListener('touchend', onEnd, { passive: true });
  element.addEventListener('touchcancel', onEnd, { passive: true });

  return () => {
    element.removeEventListener('touchstart', onStart);
    element.removeEventListener('touchmove', onMove);
    element.removeEventListener('touchend', onEnd);
    element.removeEventListener('touchcancel', onEnd);
  };
}