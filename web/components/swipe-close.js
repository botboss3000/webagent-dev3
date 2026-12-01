// Swipe-to-close touch gesture for drawers/panels that slide in from an edge.
// Used in mobile mode for the sidebar drawer and the chat shelves. A horizontal
// drag in the close direction past the threshold closes the surface; a shorter
// or vertical-dominant gesture snaps back. Returns a teardown function.
//
//   direction: 'left'  -> close when the finger moves left  (left-edge drawer)
//              'right' -> close when the finger moves right (right-edge shelf)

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
    const offset = direction === 'left' ? Math.min(0, delta) : Math.max(0, delta);
    element.style.transform = `translateX(${offset}px)`;
    if (event.cancelable) event.preventDefault();
  };

  const onEnd = () => {
    if (!tracking) return;
    const dx = lastX - startX;
    tracking = false;
    if (dragging) {
      const shouldClose = direction === 'left' ? dx <= -threshold : dx >= threshold;
      element.style.transition = '';
      element.style.transform = '';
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