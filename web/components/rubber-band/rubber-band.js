// Shared rubber band for every stretchy surface in web/: grab handles, carousels pulled past an
// end, and open drawers or shelves pulled further open. One curve, one spring, tuned app-wide in
// config/web/rubber-band.json; callers pick a profile (handle, edge, overswipe) and never keep
// their own numbers. The same file holds the phone edge-swipe zone (edge_swipe).

const CONFIG = '/config/web/rubber-band.json';

const DEFAULTS = {
  spring: { release_ms: 350, tap_ms: 750, tap_kick_px: 24, easing: 'cubic-bezier(.34,1.56,.64,1)' },
  handle: { linear_px: 80, resistance_px: 40 },
  edge: { linear_px: 0, resistance_px: 60 },
  overswipe: { enabled: true, linear_px: 0, resistance_px: 40 },
  wheel_settle_ms: 2500,
  edge_swipe: { start_zone_px: 24, distance_px: 56, lock_px: 10, horizontal_ratio: 0.7 },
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
 * while stretched, then hands both back to the stylesheet.
 */
export function stretchable(element, { axis = 'x' } = {}) {
  let timer = 0;
  let offset = 0;
  const pull = (raw, profile = 'edge') => {
    clearTimeout(timer);
    offset = band(raw, profile);
    element.style.transition = 'none';
    element.style.transform = axis === 'x' ? `translateX(${offset}px)` : `translateY(${offset}px)`;
  };
  const release = () => {
    if (Math.abs(offset) < 0.5) { element.style.transition = ''; element.style.transform = ''; offset = 0; return; }
    const ms = settings.spring.release_ms;
    element.style.transition = springTransition('transform', ms);
    element.style.transform = '';
    offset = 0;
    clearTimeout(timer);
    timer = setTimeout(() => { element.style.transition = ''; }, ms);
  };
  return { pull, release, get offset() { return offset; } };
}
