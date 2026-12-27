// A decorative canvas that costs nothing while nobody sees it: it is sized to its box (sharp up to 2x),
// runs only while it is on screen and the tab is shown, holds still for reduced motion, and says when the
// theme changed. The silk lines and the chat bubbles are drawn on it.

const reduced = matchMedia('(prefers-reduced-motion: reduce)');

/** Whether `element` is drawn in the dark theme, whatever switched it (a body class, an attribute, the system). */
export const isDark = (element) => /dark/.test(getComputedStyle(element).colorScheme);

/**
 * Runs `frame(context, {w, h, dt, t})` on `canvas` and returns {redraw, dispose}.
 * `measure({w, h, dark})` runs before the first frame and after every change of size or theme.
 * `calm` is what holds it still: a media query, or anything else with `matches` and addEventListener
 * (the landing page passes its own, which also waits for a slow device).
 */
export function canvasStage(canvas, { measure, frame, watch = [], calm = reduced }) {
  const g = canvas.getContext('2d');
  let w = 0, h = 0, seen = false, id = 0, last = 0, stale = true;

  function fit() {
    stale = false;
    w = canvas.clientWidth; h = canvas.clientHeight;
    if (!w || !h) return;
    const scale = Math.min(2, devicePixelRatio || 1);
    canvas.width = Math.round(w * scale); canvas.height = Math.round(h * scale);
    g.setTransform(scale, 0, 0, scale, 0, 0);
    measure({ w, h, dark: isDark(canvas) });
  }
  function tick(now) {
    id = 0;
    if (!seen || document.hidden) return;
    if (stale) fit();
    // A busy device can hand over a frame dated before the start.
    const dt = Math.min(0.034, Math.max(0, (now - last) / 1000)) || 0.016;
    last = now;
    if (w && h) frame(g, { w, h, dt, t: now / 1000, still: calm.matches });
    if (!calm.matches) id = requestAnimationFrame(tick);
  }
  const wake = () => { if (!id && seen && !document.hidden) { last = performance.now(); id = requestAnimationFrame(tick); } };
  const redraw = () => { stale = true; wake(); };

  const inView = new IntersectionObserver((entries) => { seen = entries.at(-1).isIntersecting; wake(); }, { rootMargin: '40px' });
  inView.observe(canvas);
  const sizes = new ResizeObserver(redraw);
  for (const element of [canvas, ...watch]) sizes.observe(element);
  // The theme is a class or data attribute on <html> or <body>, or the system's own.
  const theme = new MutationObserver(redraw);
  for (const element of [document.documentElement, document.body]) theme.observe(element, { attributes: true, attributeFilter: ['class', 'data-theme', 'data-theme-mode'] });
  const system = matchMedia('(prefers-color-scheme: dark)');
  system.addEventListener('change', redraw);
  calm.addEventListener?.('change', redraw);
  document.addEventListener('visibilitychange', wake);

  return {
    redraw,
    dispose() {
      seen = false; cancelAnimationFrame(id);
      inView.disconnect(); sizes.disconnect(); theme.disconnect();
      system.removeEventListener('change', redraw); calm.removeEventListener?.('change', redraw);
      document.removeEventListener('visibilitychange', wake);
    },
  };
}
