/* The landing page starts simple and wakes up in steps, as far as the visitor's device keeps up:
 *   1  a still street, plain demo slides without large shadows, still drawings further down
 *   2  the silk and each shop's own people move, and the demos turn on their wheel, one slide at a time
 *   3  passers-by, birds and butterflies arrive, and the neighbouring slides and shadows show
 * It times the gaps between frames. Smooth for a moment: one step up. Slow: one step down, and no further tries. Chats,
 * buttons and links work the same at every step. Nothing is sent anywhere; the step a device ended on is kept in this
 * browser for a week. hero.js, motion.js, landing.js and pricing.js read it through window.WebAgentMotion. */
(() => {
'use strict';
const KEY = 'webagent-landing-step', KEEP = 7 * 864e5, WINDOW = 700, WATCH = 9000, TOP = 3;
const reduce = matchMedia('(prefers-reduced-motion: reduce)'), root = document.documentElement;
let level = 1, top = TOP;
const show = () => { root.dataset.motion = level; };
const keep = () => { try { localStorage.setItem(KEY, JSON.stringify({ level, at: Date.now() })); } catch { /* private window: this visit only */ } };
const motion = window.WebAgentMotion = {
  get level() { return level; },
  /* holds drawings still: the reduced motion setting, or the first step */
  calm: {
    get matches() { return reduce.matches || level === 1; },
    addEventListener(kind, act) { reduce.addEventListener?.(kind, act); addEventListener('landing-motion', act); },
  },
  set(to) {
    to = Math.max(1, Math.min(TOP, to));
    if (to === level) return;
    if (to < level) top = to;
    level = to; show();
    if (level === top) keep();
    dispatchEvent(new Event('landing-motion'));
  },
};
/* with reduced motion everything is in place and nothing moves, so there is nothing to time */
if (reduce.matches) level = TOP;
else try { const last = JSON.parse(localStorage.getItem(KEY)); if (last && Date.now() - last.at < KEEP && last.level >= 1 && last.level <= TOP) level = top = last.level | 0; } catch { /* a first visit */ }
show();

/* 1 under 40 frames a second and 2 under 17. An even 30 is a limit set by the device (iPhones do that to save
 * battery), not a struggle, so it counts as fine. */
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
  if (document.hidden || top === 1 || reduce.matches) return;
  if (now >= from) {
    if (last) gaps.push(now - last);
    last = now;
    if (now - from >= WINDOW) {
      const found = motion.judge(gaps);
      slow = found ? slow + found : 0;
      restart(0); last = now;
      if (!found && level < top) { motion.set(level + 1); restart(250); }
      /* one slow spell can be anything; two in a row, or one crawl, are this page */
      else if (slow > 1 && level > 1) { slow = 0; motion.set(level - 1); restart(250); }
      /* not even the first step runs smoothly: no use trying the others on the next visits either */
      else if (slow > 9 && level === 1) { top = 1; keep(); return; }
    }
  }
  if (now < until || slow || level < top) id = requestAnimationFrame(frame);
}
/* it watches for a while after the page has loaded and whenever it is scrolled or pressed, then rests */
function watch(wait) {
  until = performance.now() + WATCH;
  if (!id && top > 1) { restart(wait); id = requestAnimationFrame(frame); }
}
addEventListener('load', () => watch(500), { once: true });
document.addEventListener('visibilitychange', () => { slow = 0; if (document.hidden) { cancelAnimationFrame(id); id = 0; } else watch(1000); });
for (const kind of ['scroll', 'pointerdown', 'keydown']) addEventListener(kind, () => { if (document.readyState === 'complete') watch(300); }, { passive: true });
})();
