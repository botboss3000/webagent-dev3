/* Keeps the landing page smooth on a device that struggles with it. While things move, it times the gaps between frames;
 * when they stay slow it takes the drawings down one level, and never back up during a visit:
 *   1  drawings with fewer pixels, no blur        2  fewer pixels still, every other frame        3  still drawings
 * The demos, their wheel and everything that can be pressed work the same at every level. Nothing is sent anywhere; the
 * level is kept in this browser for a week. hero.js, thread.js and motion.js read it through window.WebAgentMotion. */
(() => {
'use strict';
const KEY = 'webagent-landing-motion', KEEP = 7 * 864e5, WINDOW = 1500, WATCH = 9000;
const calm = matchMedia('(prefers-reduced-motion: reduce)'), root = document.documentElement;
/* fewer pixels: what each level leaves of the usual sharpness, on dense and on ordinary screens */
const DENSE = [2, 1.4, 1, 2], PLAIN = [1, .85, .7, 1];
let level = 0;
const show = () => { if (level) root.dataset.lite = level; };
const motion = window.WebAgentMotion = {
  get level() { return level; },
  /* canvas pixels for each pixel of the page */
  res: () => { const d = Math.min(2, devicePixelRatio || 1); return d > 1 ? Math.min(d, DENSE[level]) : d * PLAIN[level]; },
  /* whether a frame this soon after the last one drawn is left out */
  skip: gap => level === 2 && gap < 28,
  /* the reduced motion setting, or a device that cannot keep up: both hold the drawings still */
  calm: {
    get matches() { return calm.matches || level === 3; },
    addEventListener(kind, act) { calm.addEventListener?.(kind, act); addEventListener('landing-motion', act); },
  },
  set(to) {
    to = Math.min(3, to);
    if (to <= level) return;
    level = to; show();
    try { localStorage.setItem(KEY, JSON.stringify({ level, at: Date.now() })); } catch { /* private window: this visit only */ }
    dispatchEvent(new Event('landing-motion'));
  },
};
/* a very small device starts one level down; one that struggled lately starts where it ended */
if (navigator.deviceMemory <= 2 || navigator.hardwareConcurrency <= 2) level = 1;
try { const last = JSON.parse(localStorage.getItem(KEY)); if (last && Date.now() - last.at < KEEP) level = Math.max(level, Math.min(3, last.level | 0)); } catch { /* no memory of it */ }
show();

/* 'slow' under 40 frames a second and 'very slow' under 17. An even 30 is a limit set by the device (iPhones do that to
 * save battery), not a struggle, so it counts as fine. Exported for the test. */
motion.judge = gaps => {
  if (gaps.length < 5) return gaps.length && gaps.reduce((a, b) => a + b) > WINDOW * .8 ? 2 : 0;
  const s = [...gaps].sort((a, b) => a - b), at = q => s[Math.floor((s.length - 1) * q)], mean = s.reduce((a, b) => a + b) / s.length;
  if (at(.5) >= 30 && at(.5) <= 36 && at(.9) - at(.1) < 5) return 0;
  return mean > 60 && at(.5) > 50 ? 2 : mean > 25 && at(.5) > 20 ? 1 : 0;
};
let id = 0, last = 0, from = 0, until = 0, gaps = [], slow = 0;
const restart = wait => { gaps = []; from = performance.now() + wait; last = 0; };
function frame(now) {
  id = 0;
  if (document.hidden || level === 3 || calm.matches) return;
  if (now >= from) {
    if (last) gaps.push(now - last);
    last = now;
    if (now - from >= WINDOW) {
      const found = motion.judge(gaps);
      slow = found ? slow + 1 : 0;
      restart(0); last = now;
      /* one slow spell can be anything; two in a row are this page */
      if (slow > 1) { slow = 0; motion.set(level + found); restart(800); }
    }
  }
  if (now < until || slow) id = requestAnimationFrame(frame);
}
/* it watches for a while after the page has loaded and whenever it is scrolled or pressed, then rests */
function watch(wait) {
  until = performance.now() + WATCH;
  if (!id && level < 3) { restart(wait); id = requestAnimationFrame(frame); }
}
addEventListener('load', () => watch(1500), { once: true });
document.addEventListener('visibilitychange', () => { slow = 0; if (document.hidden) { cancelAnimationFrame(id); id = 0; } else watch(1000); });
for (const kind of ['scroll', 'pointerdown', 'keydown']) addEventListener(kind, () => { if (document.readyState === 'complete') watch(300); }, { passive: true });
})();
