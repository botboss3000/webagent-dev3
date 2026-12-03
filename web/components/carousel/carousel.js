// Horizontal carousel: a strip of tabs or chips that scrolls sideways. A mouse wheel scrolls it
// sideways too, and pulling past the first or last item stretches it on the shared rubber band
// (edge profile, config/web/rubber-band.json) and springs it back. Styling: carousel.css, the
// .carousel class hides the scrollbar and stops the browser's own overscroll bounce.
// Returns a teardown.

import { rubberBand, stretchable } from '../rubber-band/rubber-band.js';

const STYLE = new URL('./carousel.css', import.meta.url).href;

function addStyle() {
  if (document.querySelector(`link[href="${STYLE}"]`)) return;
  const link = document.createElement('link');
  link.rel = 'stylesheet';
  link.href = STYLE;
  document.head.append(link);
}

export function makeCarousel(strip) {
  if (!strip || strip.dataset.carousel) return () => {};
  strip.dataset.carousel = '1';
  strip.classList.add('carousel');
  addStyle();
  const stretch = stretchable(strip);
  const ends = () => {
    const max = strip.scrollWidth - strip.clientWidth;
    return { atStart: strip.scrollLeft <= 0, atEnd: strip.scrollLeft >= max - 0.5 };
  };
  // Raw distance pulled past an end: positive pulls the strip right (past the start).
  let pulled = 0;
  let wheelTimer = 0;
  let settling = false;
  let settleTimer = 0;
  let touchX = 0;
  let touching = false;

  const pastEnd = (dx) => {
    const { atStart, atEnd } = ends();
    return (atStart && dx < 0) || (atEnd && dx > 0) || (pulled > 0 && dx < 0) || (pulled < 0 && dx > 0);
  };
  const release = () => {
    pulled = 0;
    stretch.release();
  };

  // Wheel or trackpad: the dominant axis, so a plain mouse wheel scrolls the strip sideways.
  const onWheel = (event) => {
    const dx = Math.abs(event.deltaX) > Math.abs(event.deltaY) ? event.deltaX : event.deltaY;
    if (!dx) return;
    if (settling) { if (pastEnd(dx)) event.preventDefault(); return; }
    if (pastEnd(dx)) {
      event.preventDefault();
      pulled -= dx;
      stretch.pull(pulled, 'edge');
      clearTimeout(wheelTimer);
      // Trackpad momentum can run for seconds: once sprung back, ignore the tail.
      wheelTimer = setTimeout(() => {
        release();
        settling = true;
        clearTimeout(settleTimer);
        settleTimer = setTimeout(() => { settling = false; }, rubberBand().wheel_settle_ms);
      }, 120);
      return;
    }
    if (pulled) release();
    strip.scrollBy({ left: dx, behavior: 'instant' });
    event.preventDefault();
  };

  const onTouchStart = (event) => {
    if (event.touches.length !== 1) return;
    touchX = event.touches[0].clientX;
    touching = true;
  };
  const onTouchMove = (event) => {
    if (!touching || strip.querySelector('.dragging')) return; // a tab reorder owns the touch
    const x = event.touches[0]?.clientX;
    if (x === undefined) return;
    const dx = touchX - x; // positive = finger moving left
    touchX = x;
    if (pastEnd(dx)) {
      pulled -= dx;
      stretch.pull(pulled, 'edge');
      if (event.cancelable) event.preventDefault();
    } else if (pulled) {
      release();
    }
  };
  const onTouchEnd = () => {
    touching = false;
    if (pulled) release();
  };

  strip.addEventListener('wheel', onWheel, { passive: false });
  strip.addEventListener('touchstart', onTouchStart, { passive: true });
  strip.addEventListener('touchmove', onTouchMove, { passive: false });
  strip.addEventListener('touchend', onTouchEnd, { passive: true });
  strip.addEventListener('touchcancel', onTouchEnd, { passive: true });
  return () => {
    strip.removeEventListener('wheel', onWheel);
    strip.removeEventListener('touchstart', onTouchStart);
    strip.removeEventListener('touchmove', onTouchMove);
    strip.removeEventListener('touchend', onTouchEnd);
    strip.removeEventListener('touchcancel', onTouchEnd);
    delete strip.dataset.carousel;
  };
}
