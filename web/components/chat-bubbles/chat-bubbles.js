// Chat bubbles: pale speech bubbles that float behind a card's words. setCount() brings more in or lets
// some go; they step aside for the pointer and scatter on a tap. Decoration only. Made for the landing
// page's chat slider (motion.js); the Plans page uses the same ones.

import { canvasStage } from '../canvas-stage/canvas-stage.js';

const clamp = (v, a = 0, b = 1) => Math.max(a, Math.min(b, v));
/* Blue, violet, green and rose, a step away from the card. A card on another ground names its own four in
   --chat-bubbles, separated by commas. */
const COLOURS = { light: ['#eaefff', '#f0f3ff', '#e6f5f3', '#ffeef3'], dark: ['#272d44', '#2b2a45', '#22343a', '#3a2935'] };
// The same scatter every time, so a slider moved back shows the bubbles it showed before.
const scatter = (i, k) => { const v = Math.sin(i * 12.9898 + k * 78.233) * 43758.5453; return v - Math.floor(v); };

export function mountChatBubbles(card, { count = 13, calm } = {}) {
  const canvas = document.createElement('canvas');
  canvas.className = 'chat-bubbles-canvas'; canvas.setAttribute('aria-hidden', 'true');
  card.classList.add('chat-bubbles'); card.prepend(canvas);
  const all = [];
  let w = 1, h = 1, colours = COLOURS.light, want = 0, due = 0, px = null, py = null;

  const add = (i) => all.push({
    x: w * (0.06 + 0.88 * ((i * 0.618) % 1)), y: h + 20 + scatter(i, 4) * 30, vx: 0, vy: 0, size: 0, grow: 0, leaving: false,
    homeX: 0.01 + 0.98 * clamp((i * 0.618034) % 1 + (scatter(i, 1) - 0.5) * 0.09), homeY: 0.06 + 0.88 * clamp((i * 0.7548777) % 1 + (scatter(i, 2) - 0.5) * 0.3),
    r: (9 + (i * 37) % 11) * (w < 600 ? 0.85 : 1), colour: Math.floor(scatter(i, 3) * 4), phase: i * 1.7,
  });
  // A small card gets fewer, so it is never crowded.
  const fill = () => { want = Math.round(count * clamp(w * h / 88000, 0.45, 1)); };

  function step(dt, t) {
    for (due += dt; due > 0.022; due -= 0.022) {
      const live = all.filter((b) => !b.leaving).length;
      if (live < want) add(all.length); else if (live > want) all.findLast((b) => !b.leaving).leaving = true;
    }
    for (const b of all) {
      let fx = (b.homeX * w + Math.sin(t * 0.5 + b.phase) * 9 - b.x) * 16, fy = (b.homeY * h + Math.cos(t * 0.62 + b.phase * 1.3) * 7 - b.y) * 16;
      if (px !== null) { const dx = b.x - px, dy = b.y - py, d = Math.hypot(dx, dy) || 1; if (d < 84) { fx += dx / d * (84 - d) * 30; fy += dy / d * (84 - d) * 30; } }
      b.vx += (fx - b.vx * 4.4) * dt; b.vy += (fy - b.vy * 4.4) * dt; b.x += b.vx * dt; b.y += b.vy * dt;
      b.grow += (((b.leaving ? 0 : 1) - b.size) * 130 - b.grow * 13) * dt; b.size += b.grow * dt;
    }
    for (let i = all.length; i--;) if (all[i].leaving && all[i].size < 0.04) all.splice(i, 1);
  }
  function settle() {
    while (all.length < want) add(all.length);
    all.length = want;
    for (const b of all) { b.x = b.homeX * w; b.y = b.homeY * h; b.size = 1; b.leaving = false; }
  }
  function draw(g) {
    g.clearRect(0, 0, w, h);
    for (const b of all) {
      const r = b.r * clamp(b.size, 0, 1.3);
      if (r < 0.4) continue;
      g.save(); g.translate(b.x, b.y); g.rotate(clamp(b.vx * 0.004, -0.4, 0.4)); g.fillStyle = colours[b.colour];
      g.beginPath(); g.moveTo(-r * 0.55, r * 0.5); g.quadraticCurveTo(-r * 0.7, r * 1.25, -r * 1.15, r * 1.2); g.quadraticCurveTo(-r * 1.05, r * 0.8, -r * 1.1, r * 0.2);
      g.ellipse(0, 0, r * 1.18, r * 0.92, 0, Math.PI * 0.93, Math.PI * 2.72); g.closePath();
      // A hair of space round each and three dots cut out, so a crowd never gets darker.
      g.globalCompositeOperation = 'destination-out'; g.lineWidth = 2.5; g.stroke();
      g.globalCompositeOperation = 'source-over'; g.fill();
      g.globalCompositeOperation = 'destination-out';
      for (let k = -1; k < 2; k++) { g.beginPath(); g.arc(k * r * 0.42, 0, r * 0.1, 0, Math.PI * 2); g.fill(); }
      g.restore();
    }
  }

  const stage = canvasStage(canvas, {
    calm,
    measure(box) { ({ w, h } = box); const own = getComputedStyle(card).getPropertyValue('--chat-bubbles').trim(); colours = own ? own.split(',') : COLOURS[box.dark ? 'dark' : 'light']; fill(); },
    frame(g, { dt, t, still }) { if (still) settle(); else step(dt, t); draw(g); },
  });
  const at = (event) => { const box = canvas.getBoundingClientRect(); px = event.clientX - box.left; py = event.clientY - box.top; };
  const off = () => { px = null; };
  card.addEventListener('pointermove', at, { passive: true });
  for (const name of ['pointerleave', 'pointercancel']) card.addEventListener(name, off);
  card.addEventListener('pointerup', (event) => { if (event.pointerType !== 'mouse') off(); });
  card.addEventListener('click', (event) => {
    const box = canvas.getBoundingClientRect(), x = event.clientX - box.left, y = event.clientY - box.top;
    for (const b of all) { const dx = b.x - x, dy = b.y - y, d = Math.hypot(dx, dy) || 1, f = Math.max(0, 1 - d / 190) * 620; b.vx += dx / d * f; b.vy += dy / d * f; }
  });
  return { setCount(next) { count = next; fill(); stage.redraw(); }, dispose() { stage.dispose(); canvas.remove(); } };
}
