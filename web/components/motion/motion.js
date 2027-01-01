// The one motion of everything that opens, slides or unfolds: shelves, bottom sheets, the sidebar,
// section headings and rows that open in place. Tuned in config/web/motion.json. Styles use
// --motion-open, --motion-close and --motion-ease (their defaults are in shell/tokens.css); scripts
// that animate by hand ask motion().

const CONFIG = '/config/web/motion.json';
const DEFAULTS = { speed_ms: 250, closing_faster_percent: 20, start_percent: 0, stop_percent: 90 };
const LIMITS = { speed_ms: 2000, closing_faster_percent: 100, start_percent: 100, stop_percent: 100 };

/** Durations and curve for these settings; a missing or impossible value keeps its default. */
export function motionFrom(data) {
  const at = (key) => (Number.isFinite(data?.[key]) && data[key] >= 0 && data[key] <= LIMITS[key] ? data[key] : DEFAULTS[key]);
  const start = at('start_percent') / 100;
  const stop = at('stop_percent') / 100;
  // Both handles stay inside the curve's box, so nothing overshoots.
  const points = [0.1 + 0.5 * start, 0.9 * (1 - start), 1 - 0.75 * stop, 1].map((n) => Number(n.toFixed(3)));
  return {
    openMs: at('speed_ms'),
    closeMs: Math.round(at('speed_ms') * (1 - at('closing_faster_percent') / 100)),
    easing: `cubic-bezier(${points.join(', ')})`,
  };
}

let current = motionFrom(DEFAULTS);
let loading = null;

/** The motion now: { openMs, closeMs, easing } (the defaults until the file has loaded). */
export const motion = () => current;

/** Reads the settings once and hands them to the styles. */
export function installMotion() {
  loading ??= fetch(CONFIG, { headers: { accept: 'application/json' } })
    .then((response) => (response.ok ? response.json() : null))
    .then((data) => {
      if (!data) return;
      current = motionFrom(data);
      const { style } = document.documentElement;
      style.setProperty('--motion-open', `${current.openMs}ms`);
      style.setProperty('--motion-close', `${current.closeMs}ms`);
      style.setProperty('--motion-ease', current.easing);
    })
    .catch(() => {});
  return loading;
}

const moving = new WeakMap();
// How each body lays out its content while open, for its way out.
const layouts = new WeakMap();

/**
 * Lets `body` grow open or shrink closed. Call it after the change itself: the page's state is then
 * already the new one, and a closing body only stays in view, out of reach, until it has shrunk.
 * Resolves once it rests, at once when nothing moves: what a closed body held can go then.
 */
export function unfold(body, open) {
  // Turned round halfway, it goes on from where it is.
  let from = null;
  if (moving.has(body)) {
    const { height, paddingTop, paddingBottom, opacity } = getComputedStyle(body);
    from = { height, paddingTop, paddingBottom, opacity };
    moving.get(body)();
  }
  if (!body.isConnected || matchMedia('(prefers-reduced-motion: reduce)').matches) return Promise.resolve();
  const { display } = getComputedStyle(body);
  if (display !== 'none') layouts.set(body, display);
  if (!open) { body.style.setProperty('display', layouts.get(body) || 'block', 'important'); body.style.pointerEvents = 'none'; body.inert = true; }
  const clear = () => { if (open) return; Object.assign(body.style, { display: '', pointerEvents: '' }); body.inert = false; };
  if (!body.offsetHeight) { clear(); return Promise.resolve(); }
  // `auto` follows content that arrives while the body grows; older browsers get its height now.
  const follows = CSS.supports('interpolate-size', 'allow-keywords');
  if (follows) body.style.interpolateSize = 'allow-keywords';
  const { height: now, paddingTop, paddingBottom } = getComputedStyle(body);
  // Clipped is not scrolling: in a column of flexible boxes only an explicit minimum lets it shrink.
  const clipped = { minHeight: '0px', overflow: 'clip' };
  const shut = { ...clipped, height: '0px', paddingTop: '0px', paddingBottom: '0px', opacity: 0 };
  const full = { ...clipped, height: follows ? 'auto' : now, paddingTop, paddingBottom, opacity: 1 };
  const run = body.animate(open ? [{ ...shut, ...from }, full] : [{ ...full, ...from }, shut], { duration: open ? current.openMs : current.closeMs, easing: current.easing });
  const stop = () => {
    if (moving.get(body) !== stop) return;
    moving.delete(body);
    run.cancel();
    body.style.interpolateSize = '';
    clear();
  };
  moving.set(body, stop);
  return run.finished.then(stop, () => {});
}
