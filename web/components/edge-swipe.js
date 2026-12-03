// Edge-swipe-to-open touch gesture for the phone layout. A one-finger horizontal drag that
// starts within `edge` px of the left or right screen edge and travels `threshold` px inward
// calls onLeft (from the left edge, moving right) or onRight (from the right edge, moving left).
// A vertical-dominant gesture is ignored. The counterpart of swipe-close.js. Returns a teardown.

export function installEdgeSwipe({ onLeft, onRight, edge = 24, threshold = 56, mobileQuery = '(max-width: 900px)', enabled = () => true } = {}) {
  let side = null;
  let startX = 0;
  let startY = 0;

  const isMobile = () => {
    try { return window.matchMedia(mobileQuery).matches; } catch { return true; }
  };

  const onStart = (event) => {
    side = null;
    if (!isMobile() || !enabled()) return;
    if (!event.touches || event.touches.length !== 1) return;
    const touch = event.touches[0];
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
    if (Math.abs(dy) > Math.abs(dx) && Math.abs(dy) > 8) { side = null; return; }
    const inward = side === 'left' ? dx : -dx;
    if (inward < threshold) return;
    const fire = side === 'left' ? onLeft : onRight;
    side = null;
    fire?.();
  };

  const onEnd = () => { side = null; };

  document.addEventListener('touchstart', onStart, { passive: true });
  document.addEventListener('touchmove', onMove, { passive: true });
  document.addEventListener('touchend', onEnd, { passive: true });
  document.addEventListener('touchcancel', onEnd, { passive: true });

  return () => {
    document.removeEventListener('touchstart', onStart);
    document.removeEventListener('touchmove', onMove);
    document.removeEventListener('touchend', onEnd);
    document.removeEventListener('touchcancel', onEnd);
  };
}
