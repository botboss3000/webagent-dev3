// Horizontal carousel: a strip of tabs or chips that scrolls sideways. Horizontal wheel and
// trackpad gestures scroll it sideways and pulling past the first or last item stretches it on the
// shared rubber band (edge profile, config/web/rubber-band.json) and springs it back, clipped to
// the strip's own edges. Vertical wheel and trackpad gestures pass through to the page. While
// items are hidden past an edge, an alpha mask fades that side and a transparent chevron button
// stands over the faded edge; pressing it scrolls that way. `fade: false` and `chevrons: false`
// turn either off independently. The buttons live in a wrapper beside the strip, outside the
// mask, and take no width from the strip. Returns a teardown.

import { overscroll } from '../rubber-band/rubber-band.js';
import { icon } from '../icon/icon.js';

const STYLE = new URL('./carousel.css', import.meta.url).href;
const stops = new WeakMap();

function addStyle() {
  if (document.querySelector(`link[href="${STYLE}"]`)) return;
  const link = document.createElement('link');
  link.rel = 'stylesheet';
  link.href = STYLE;
  document.head.append(link);
}

// A press on a chevron scrolls this share of the strip's width.
const STEP = 0.75;

/** The element a caller should append when the carousel wrapped its strip for overlay buttons. */
export function carouselHost(strip) {
  return strip?.parentElement?.hasAttribute?.('data-carousel-host') ? strip.parentElement : strip;
}

/** Tears down every carousel inside a subtree (or the element itself) before its DOM is replaced. */
export function destroyCarousels(root) {
  if (!root?.querySelectorAll) return;
  const strips = root.matches?.('[data-carousel]') ? [root, ...root.querySelectorAll('[data-carousel]')] : [...root.querySelectorAll('[data-carousel]')];
  for (const strip of strips) stops.get(strip)?.();
}

export function makeCarousel(strip, { fade = true, chevrons = true } = {}) {
  if (!strip || strip.dataset.carousel) return () => {};
  strip.dataset.carousel = '1';
  strip.classList.add('carousel');
  addStyle();
  // A tab reorder owns the touch while a tab is being dragged.
  const pull = overscroll(strip, { axis: 'x', confine: true, busy: () => Boolean(strip.querySelector('.dragging')) });

  // Only horizontal-dominant wheel or trackpad gestures belong to the strip. A purely vertical
  // gesture returns without preventing default; a vertical-dominant diagonal is sent to the nearest
  // vertical scroller, because the browser would otherwise apply its horizontal component here.
  const onWheel = (event) => {
    const dx = event.deltaX, dy = event.deltaY;
    if (!dx) return;
    if (Math.abs(dx) > Math.abs(dy)) {
      if (pull.wheel(dx, event)) return;
      strip.scrollBy({ left: dx, behavior: 'instant' });
      event.preventDefault();
      return;
    }
    if (!dy) return;
    event.preventDefault();
    const scale = event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? window.innerHeight : 1;
    const by = dy * scale;
    for (let el = strip.parentElement; el && el !== document.body && el !== document.documentElement; el = el.parentElement) {
      const overflow = getComputedStyle(el).overflowY;
      if (!/(auto|scroll)/.test(overflow) || el.scrollHeight <= el.clientHeight + 1) continue;
      const next = Math.max(0, Math.min(el.scrollHeight - el.clientHeight, el.scrollTop + by));
      if (next !== el.scrollTop) { el.scrollTop = next; return; }
    }
    window.scrollBy(0, by);
  };

  strip.addEventListener('wheel', onWheel, { passive: false });

  let host = null;
  if (chevrons) {
    host = document.createElement('div');
    host.className = 'carousel-host';
    host.dataset.carouselHost = '';
    const parent = strip.parentNode;
    if (parent) parent.insertBefore(host, strip);
    host.append(strip);
  }

  const stopPaint = fade || chevrons ? addPaint(strip, { host, fade, chevrons }) : () => {};
  let stopped = false;
  const stop = () => {
    if (stopped) return;
    stopped = true;
    strip.removeEventListener('wheel', onWheel);
    stopPaint();
    pull.destroy();
    delete strip.dataset.carousel;
    strip.classList.remove('carousel', 'carousel-fade-left', 'carousel-fade-right');
    if (host) {
      if (strip.parentNode === host) {
        if (host.parentNode) host.replaceWith(strip);
        else host.removeChild(strip);
      }
      host.remove();
    }
    stops.delete(strip);
  };
  stops.set(strip, stop);
  return stop;
}

function addPaint(strip, { host, fade, chevrons }) {
  const buttons = [];
  let left = null, right = null;
  if (chevrons) {
    for (const [side, label] of [['left', 'Scroll left'], ['right', 'Scroll right']]) {
      const button = document.createElement('button');
      button.type = 'button';
      button.className = 'carousel-chevron carousel-chevron-' + side;
      button.setAttribute('aria-label', label);
      button.title = label;
      button.innerHTML = icon(side === 'left' ? 'chevron-left' : 'chevron', 22);
      button.hidden = true;
      button.addEventListener('click', (event) => {
        event.stopPropagation();
        const way = side === 'left' ? -1 : 1;
        const still = matchMedia('(prefers-reduced-motion: reduce)').matches;
        strip.scrollBy({ left: way * strip.clientWidth * STEP, behavior: still ? 'instant' : 'smooth' });
      });
      host.append(button);
      buttons.push(button);
      if (side === 'left') left = button; else right = button;
    }
  }
  let frame = 0;
  const paint = () => {
    frame = 0;
    const canLeft = strip.scrollLeft > 2;
    const canRight = strip.scrollLeft < strip.scrollWidth - strip.clientWidth - 2;
    if (fade) {
      strip.classList.toggle('carousel-fade-left', canLeft);
      strip.classList.toggle('carousel-fade-right', canRight);
    }
    if (chevrons) {
      const height = Math.round(strip.getBoundingClientRect().height);
      host.style.setProperty('--carousel-chevron-box', Math.max(28, Math.min(44, height || 32)) + 'px');
      left.hidden = !canLeft;
      right.hidden = !canRight;
    }
  };
  const later = () => { frame ||= requestAnimationFrame(paint); };
  const size = new ResizeObserver(later);
  size.observe(strip);
  const items = new MutationObserver(later);
  items.observe(strip, { childList: true, subtree: true, characterData: true });
  strip.addEventListener('scroll', later, { passive: true });
  later();
  return () => {
    cancelAnimationFrame(frame);
    size.disconnect();
    items.disconnect();
    strip.removeEventListener('scroll', later);
    for (const button of buttons) button.remove();
    strip.classList.remove('carousel-fade-left', 'carousel-fade-right');
  };
}
