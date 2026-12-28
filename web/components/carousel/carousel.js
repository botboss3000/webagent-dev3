// Horizontal carousel: a strip of tabs or chips that scrolls sideways. A mouse wheel scrolls it
// sideways too, and pulling past the first or last item stretches it on the shared rubber band
// (edge profile, config/web/rubber-band.json) and springs it back, clipped to the strip's own edges.
// While items are hidden past an edge, a chevron stands there and a press on it scrolls that way.
// The chevrons are drawn by carousel.css (::before and ::after, taking no room), so the strip's
// children stay the caller's own; `chevrons: false` is for a page with its own scroll buttons.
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

// How far in from an edge (px) a press on the strip itself counts as its chevron.
const CHEVRON_PX = 34;
// A press on a chevron scrolls this share of the strip's width.
const STEP = 0.75;

export function makeCarousel(strip, { chevrons = true } = {}) {
  if (!strip || strip.dataset.carousel) return () => {};
  strip.dataset.carousel = '1';
  strip.classList.add('carousel');
  addStyle();
  // A tab reorder owns the touch while a tab is being dragged.
  const pull = overscroll(strip, { axis: 'x', confine: true, busy: () => Boolean(strip.querySelector('.dragging')) });

  // Wheel or trackpad: the dominant axis, so a plain mouse wheel scrolls the strip sideways.
  const onWheel = (event) => {
    const dx = Math.abs(event.deltaX) > Math.abs(event.deltaY) ? event.deltaX : event.deltaY;
    if (!dx || pull.wheel(dx, event)) return;
    strip.scrollBy({ left: dx, behavior: 'instant' });
    event.preventDefault();
  };

  strip.addEventListener('wheel', onWheel, { passive: false });
  const stopChevrons = chevrons ? addChevrons(strip) : () => {};
  return () => {
    strip.removeEventListener('wheel', onWheel);
    stopChevrons();
    pull.destroy();
    delete strip.dataset.carousel;
  };
}

function addChevrons(strip) {
  let frame = 0;
  const paint = () => {
    frame = 0;
    const left = strip.scrollLeft > 2;
    const right = strip.scrollLeft < strip.scrollWidth - strip.clientWidth - 2;
    // The items' own spacing, which the chevrons take back so that they add no width.
    if (left || right) strip.style.setProperty('--carousel-gap', getComputedStyle(strip).columnGap.replace('normal', '0px'));
    strip.classList.toggle('can-scroll-left', left);
    strip.classList.toggle('can-scroll-right', right);
  };
  const later = () => { frame ||= requestAnimationFrame(paint); };
  // The chevrons are the strip's own drawing, so a press on one has the strip itself as its target.
  const onClick = (event) => {
    if (event.target !== strip) return;
    const box = strip.getBoundingClientRect();
    const way = strip.classList.contains('can-scroll-left') && event.clientX < box.left + CHEVRON_PX ? -1
      : strip.classList.contains('can-scroll-right') && event.clientX > box.right - CHEVRON_PX ? 1 : 0;
    if (!way) return;
    event.stopPropagation();
    const still = matchMedia('(prefers-reduced-motion: reduce)').matches;
    strip.scrollBy({ left: way * strip.clientWidth * STEP, behavior: still ? 'instant' : 'smooth' });
  };
  const size = new ResizeObserver(later);
  size.observe(strip);
  const items = new MutationObserver(later);
  items.observe(strip, { childList: true, subtree: true, characterData: true });
  strip.addEventListener('scroll', later, { passive: true });
  strip.addEventListener('click', onClick);
  later();
  return () => {
    cancelAnimationFrame(frame);
    size.disconnect();
    items.disconnect();
    strip.removeEventListener('scroll', later);
    strip.removeEventListener('click', onClick);
    strip.classList.remove('can-scroll-left', 'can-scroll-right');
  };
}
