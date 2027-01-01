// Shared rubber band for every stretchy surface in web/: grab handles, carousels pulled past an
// end, and open drawers or shelves pulled further open. One curve, one spring, tuned app-wide in
// config/web/rubber-band.json; callers pick a profile (handle, edge, overswipe) and never keep
// their own numbers. The same file holds the phone drawer swipe's numbers (edge_swipe).

const CONFIG = '/config/web/rubber-band.json';
// Averaged wheel step (px) above which a pull counts as a flick that momentum will follow.
const MOMENTUM_PX = 8;
// How close to an end (px) counts as at it.
const EDGE_SLACK_PX = 1.5;

const DEFAULTS = {
  spring: { release_ms: 350, tap_ms: 750, tap_kick_px: 24, easing: 'cubic-bezier(.34,1.56,.64,1)' },
  handle: { linear_px: 80, resistance_px: 40 },
  edge: { linear_px: 0, resistance_px: 60 },
  overswipe: { enabled: true, linear_px: 0, resistance_px: 40 },
  wheel_settle_ms: 100,
  edge_swipe: { start_zone_px: 36, distance_px: 56, lock_px: 10, horizontal_ratio: 1, reverse_px: 8 },
};

let settings = DEFAULTS;
let loading = null;

// Fetched once, on first use (a drag or pull), so pages that never stretch never ask for it;
// until it lands (or if it fails) the defaults above apply.
function load() {
  loading ??= fetch(CONFIG, { headers: { accept: 'application/json' } })
    .then((response) => (response.ok ? response.json() : null))
    .then((data) => {
      if (!data) return;
      const merged = { ...DEFAULTS };
      for (const key of Object.keys(DEFAULTS)) {
        const value = data[key];
        if (value === undefined) continue;
        merged[key] = typeof DEFAULTS[key] === 'object' ? { ...DEFAULTS[key], ...value } : value;
      }
      settings = merged;
    })
    .catch(() => {});
  return loading;
}

/** The current settings (defaults until the file has loaded). */
export function rubberBand() {
  void load();
  return settings;
}

/** Asymptotic band: 1:1 up to the profile's linear_px, then ever slower, never a dead stop. */
export function band(value, profile = 'handle') {
  void load();
  const { linear_px: linear, resistance_px: resist } = settings[profile] || DEFAULTS.handle;
  const abs = Math.abs(value);
  if (abs <= linear) return value;
  const over = abs - linear;
  return Math.sign(value) * (linear + (over * resist) / (over + resist));
}

/** The spring's CSS transition for `property` over `ms` (release_ms by default). */
export function springTransition(property = 'transform', ms = settings.spring.release_ms) {
  return `${property} ${ms}ms ${settings.spring.easing}`;
}

/**
 * A stretchable element: pull(raw, profile) moves it by the banded offset along `axis`
 * (instantly), release() springs it back home. Writes inline transform and transition only
 * while stretched, then hands both back to the stylesheet. With `confine` the element is clipped
 * to where its box rests, so a stretched strip never shows past its own edges.
 */
export function stretchable(element, { axis = 'x', confine = false } = {}) {
  let timer = 0;
  let offset = 0;
  // Moves with the element, so shifting it back by the same amount keeps it still. Across the axis it leaves room for outlines.
  const clip = (by) => { if (confine) element.style.clipPath = axis === 'x' ? `inset(-20px ${by}px -20px ${-by}px)` : `inset(${-by}px -20px ${by}px -20px)`; };
  const pull = (raw, profile = 'edge') => {
    clearTimeout(timer);
    offset = band(raw, profile);
    element.style.transition = 'none';
    element.style.transform = axis === 'x' ? `translateX(${offset}px)` : `translateY(${offset}px)`;
    clip(offset);
  };
  const release = () => {
    if (Math.abs(offset) < 0.5) { element.style.transition = ''; element.style.transform = ''; if (confine) element.style.clipPath = ''; offset = 0; return; }
    const ms = settings.spring.release_ms;
    element.style.transition = springTransition('transform', ms) + (confine ? ', ' + springTransition('clip-path', ms) : '');
    element.style.transform = '';
    clip(0);
    offset = 0;
    clearTimeout(timer);
    timer = setTimeout(() => { element.style.transition = ''; if (confine) element.style.clipPath = ''; }, ms);
  };
  return { pull, release, get offset() { return offset; } };
}

/** Whether an element between `target` and `scroller` can still scroll by `delta` along `axis`:
 *  then the gesture belongs to that inner panel, and only reaches `scroller` once it is at an edge. */
export function innerScrolls(target, scroller, delta, axis = 'y') {
  const x = axis === 'x';
  for (let node = target instanceof Element ? target : target?.parentElement; node && node !== scroller; node = node.parentElement) {
    const overflow = getComputedStyle(node)[x ? 'overflowX' : 'overflowY'];
    if (overflow !== 'auto' && overflow !== 'scroll') continue;
    const position = x ? node.scrollLeft : node.scrollTop;
    const max = x ? node.scrollWidth - node.clientWidth : node.scrollHeight - node.clientHeight;
    if (max > EDGE_SLACK_PX && ((delta < 0 && position > EDGE_SLACK_PX) || (delta > 0 && position < max - EDGE_SLACK_PX))) return true;
  }
  return false;
}

// Tells a touchpad scroll from a mouse wheel notch: mouse wheels report line or page steps, or
// pixel steps whose legacy wheelDelta is a whole multiple of 120; touchpads send fine pixel steps.
export function isTouchpadWheel(event) {
  if (event.deltaMode) return false;
  const legacy = event.wheelDeltaY || event.wheelDeltaX || event.wheelDelta;
  return !(legacy && legacy % 120 === 0);
}

/**
 * Overscroll on a scroll container: a touch drag (or wheel, through wheel()) past either end of
 * `scroller` along `axis` stretches `target` on the edge profile and springs it back on release.
 * `confine` clips the stretched target to its own resting box.
 * `busy()` true leaves the touch to someone else. Returns { wheel(delta, event), destroy() };
 * wheel() returns true when it took the delta as a pull, false when the scroller should scroll;
 * touchpad scrolls never pull (their stream of tiny momentum steps made the band jumpy).
 */
export function overscroll(scroller, { axis = 'y', target = scroller, confine = false, busy = () => false } = {}) {
  const stretch = stretchable(target, { axis, confine });
  const x = axis === 'x';
  // Raw distance pulled past an end: positive pulls the content away from the start.
  let pulled = 0;
  let wheelTimer = 0;
  let settling = false;
  let settleTimer = 0;
  let smooth = 0;
  let peak = 0;
  let tail = 0;
  let last = 0;
  let other = 0;
  let touching = false;

  const pastEnd = (delta) => {
    const position = x ? scroller.scrollLeft : scroller.scrollTop;
    const max = x ? scroller.scrollWidth - scroller.clientWidth : scroller.scrollHeight - scroller.clientHeight;
    // Scaled displays can leave a wheel scroll a fraction of a pixel short of either end.
    const atStart = position <= EDGE_SLACK_PX;
    const atEnd = position >= max - EDGE_SLACK_PX;
    return (atStart && delta < 0) || (atEnd && delta > 0) || (pulled > 0 && delta < 0) || (pulled < 0 && delta > 0);
  };
  const release = () => {
    pulled = 0;
    stretch.release();
  };

  // Trackpad momentum: a fast pull (averaged step at least MOMENTUM_PX) whose averaged step has
  // fallen to half its peak springs back at once, and the rest of that tail is ignored until the
  // wheel turns away from the end, pauses for wheel_settle_ms or a new flick starts. Averaging keeps one noisy step
  // from releasing a pull; slow pulls release when the wheel stops for 120 ms.
  const wheel = (delta, event) => {
    if (isTouchpadWheel(event)) { if (pulled) release(); return false; }
    const size = Math.abs(delta);
    if (settling) {
      clearTimeout(settleTimer);
      // A fast step well above the dying tail is a new flick; slow tail steps never are.
      const fresh = size >= MOMENTUM_PX && size > tail * 2;
      tail = tail * 0.6 + size * 0.4;
      if (pastEnd(delta) && !fresh) {
        settleTimer = setTimeout(() => { settling = false; }, rubberBand().wheel_settle_ms);
        event.preventDefault();
        return true;
      }
      settling = false;
    }
    if (!pastEnd(delta)) { if (pulled) release(); return false; }
    event.preventDefault();
    clearTimeout(wheelTimer);
    smooth = pulled ? smooth * 0.6 + size * 0.4 : size;
    peak = pulled ? Math.max(peak, smooth) : smooth;
    if (pulled && peak >= MOMENTUM_PX && smooth < peak / 2) {
      release();
      settling = true;
      tail = smooth;
      settleTimer = setTimeout(() => { settling = false; }, rubberBand().wheel_settle_ms);
      return true;
    }
    pulled -= delta;
    stretch.pull(pulled, 'edge');
    wheelTimer = setTimeout(release, 120);
    return true;
  };

  const onTouchStart = (event) => {
    if (event.touches.length !== 1) return;
    last = x ? event.touches[0].clientX : event.touches[0].clientY;
    other = x ? event.touches[0].clientY : event.touches[0].clientX;
    touching = true;
  };
  const onTouchMove = (event) => {
    if (!touching || busy()) return;
    // Claimed by someone else, as a swipe from the screen's edge is: not ours until the next touch.
    if (event.defaultPrevented) { onTouchEnd(); return; }
    const touch = event.touches[0];
    if (!touch) return;
    const now = x ? touch.clientX : touch.clientY;
    const cross = x ? touch.clientY : touch.clientX;
    const delta = last - now; // positive = finger moving toward the start
    const drift = Math.abs(cross - other);
    last = now;
    other = cross;
    if (!pulled && drift > Math.abs(delta)) return; // mostly across the axis: not ours
    if (!pulled && innerScrolls(event.target, scroller, delta, axis)) return; // an inner panel scrolls first
    if (pastEnd(delta)) {
      pulled -= delta;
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

  scroller.addEventListener('touchstart', onTouchStart, { passive: true });
  scroller.addEventListener('touchmove', onTouchMove, { passive: false });
  scroller.addEventListener('touchend', onTouchEnd, { passive: true });
  scroller.addEventListener('touchcancel', onTouchEnd, { passive: true });
  return {
    wheel,
    destroy() {
      scroller.removeEventListener('touchstart', onTouchStart);
      scroller.removeEventListener('touchmove', onTouchMove);
      scroller.removeEventListener('touchend', onTouchEnd);
      scroller.removeEventListener('touchcancel', onTouchEnd);
    },
  };
}
