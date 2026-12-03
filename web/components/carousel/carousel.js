// Horizontal carousel: a strip of tabs or chips that scrolls sideways. A mouse wheel scrolls it
// sideways too, and pulling past the first or last item stretches it on the shared rubber band
// (edge profile, config/web/rubber-band.json) and springs it back. Styling: carousel.css, the
// .carousel class hides the scrollbar and stops the browser's own overscroll bounce.
// Returns a teardown.

import { overscroll } from '../rubber-band/rubber-band.js';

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
  // A tab reorder owns the touch while a tab is being dragged.
  const pull = overscroll(strip, { axis: 'x', busy: () => Boolean(strip.querySelector('.dragging')) });

  // Wheel or trackpad: the dominant axis, so a plain mouse wheel scrolls the strip sideways.
  const onWheel = (event) => {
    const dx = Math.abs(event.deltaX) > Math.abs(event.deltaY) ? event.deltaX : event.deltaY;
    if (!dx || pull.wheel(dx, event)) return;
    strip.scrollBy({ left: dx, behavior: 'instant' });
    event.preventDefault();
  };

  strip.addEventListener('wheel', onWheel, { passive: false });
  return () => {
    strip.removeEventListener('wheel', onWheel);
    pull.destroy();
    delete strip.dataset.carousel;
  };
}
