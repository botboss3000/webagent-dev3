// Silk lines: five threads that cross the page under a heading and stop to draw a key, a plug, a price
// tag or a speech bubble, in one unbroken line. They grow in, sway, part under a pointer and beat when
// tapped. Decoration only. Made for the landing page (thread.js); the Plans page uses the same ones.
//
//   mountSilkLines(heading, { drawing: 'tag', spot, text })
//
// `heading` gets the canvas behind it, `spot` is the empty element the drawing stands in, and `text` the
// element whose width the threads run straight under (the heading itself by default).

import { canvasStage } from '../canvas-stage/canvas-stage.js';

const { PI, sin, cos, abs, hypot, floor, max, min } = Math;
const clamp = (v, a = 0, b = 1) => max(a, min(b, v));
const mix = (a, b, t) => a + (b - a) * t;
const smooth = (t) => { t = clamp(t); return t * t * (3 - 2 * t); };
const rgb = (hex) => [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16));
const blend = (a, b, t) => a.map((v, i) => Math.round(mix(v, b[i], t)));
const css = (c, a = 1) => `rgba(${c.join(',')},${a})`;
const WHITE = [255, 255, 255];
const ENDS = { light: [rgb('#2f5bff'), rgb('#8954e2')], dark: [rgb('#8ea6ff'), rgb('#e8a0ff')] };

/* Each drawing is one line on a 100 by 100 sheet with the ground at 90. It comes in along the ground from
   the right and leaves along it to the left. M and L are straight, C is a curve. `move(x, y, t, beat)` is
   its own small life: how far a point is from its place; `beat` is 1 when tapped, then fades. */
const fade = (v, a, b) => smooth((v - a) / (b - a));
export const DRAWINGS = {
  bubble: { ink: '#6546dc', soft: '#ded3ff',
    path: 'M100 90 C86 90 90 45 78 45 C71 45 70 36 65 36 C57 36 57 56 63 56 C69 56 68 36 58 36 C49 36 49 56 55 56 C61 56 60 36 50 36 C41 36 41 56 47 56 C53 56 50 40 40 42 C28 45 40 64 25 69 C13 63 8 53 8 42 C8 21 26 8 50 8 C75 8 92 22 92 43 C92 64 74 78 50 78 C45 78 41 77.500 37 76.500 C31 83 23 88 12 90 L0 90',
    move: (x, y, t, b) => (x > 30 && x < 72 && y > 33 && y < 59 ? [0, sin(t * 3.4 - x * 0.17) * (1.1 + b * 3)] : [0, 0]) },
  key: { ink: '#3b4c8c', soft: '#d6def8',
    path: 'M100 90 L57 90 L57 84 L67 84 L67 76 L57 76 L57 70 L65 70 L65 62 L57 62 L57 50 C72 48 80 38 78 26 C76 14 64 7 50 7 C36 7 24 14 22 26 C20 38 30 48 44 50 L50 50 L50 34 C43 34 43 22 50 22 C57 22 57 34 50 34 L50 50 L44 50 L44 84 L38 90 L0 90',
    move: (x, y, t, b) => [(90 - y) * (0.02 * sin(t * 1.1) + b * 0.18 * sin(b * 7)) * fade(90 - y, 0, 16), 0] },
  plug: { ink: '#0d877e', soft: '#c2eee6',
    path: 'M100 90 C78 90 84 70 68 72 C56 74 52 82 50 66 C38 66 29 56 29 40 L38 40 L38 17 C38 13 44 13 44 17 L44 40 L56 40 L56 17 C56 13 62 13 62 17 L62 40 L71 40 C71 56 62 66 50 66 C47 84 32 90 16 90 L0 90',
    move: (x, y, t, b) => [y > 66 ? 0 : sin(t * 1.3), -fade(b, 0, 1) * 5 * abs(sin(b * 7)) * fade(80 - y, 0, 16)] },
  tag: { ink: '#cf4f1d', soft: '#ffdcc0',
    path: 'M100 90 L73 90 L73 44 L50 23 C54 8 72 0 78 10 C84 24 60 24 50 39 C42 39 42 50 50 50 C58 50 58 39 50 39 L50 23 L27 44 L27 90 L73 90 L0 90',
    move: (x, y, t, b) => [fade(24 - y, 0, 14) * (sin(t * 1.4) * 2.4 + b * 5 * sin(t * 13)), 0] },
};

/* Points along the thread: BEFORE from the right edge to the drawing, DRAWN on it, AFTER to the left edge. */
const BEFORE = 154, DRAWN = 360, AFTER = 64, N = BEFORE + DRAWN + AFTER, END = BEFORE + DRAWN, STRANDS = 5;

/* Turns a drawing into DRAWN evenly spaced points. */
function trace(path) {
  const points = [], tokens = path.match(/[MLC]|-?[\d.]+/g);
  let i = 0, kind = '', x = 0, y = 0;
  const next = () => +tokens[i++];
  while (i < tokens.length) {
    if (/[MLC]/.test(tokens[i])) kind = tokens[i++];
    if (kind === 'C') {
      const [a, b, c, d, X, Y] = [next(), next(), next(), next(), next(), next()];
      for (let j = 1; j <= 26; j++) {
        const u = j / 26, v = 1 - u;
        points.push([v * v * v * x + 3 * v * v * u * a + 3 * v * u * u * c + u * u * u * X, v * v * v * y + 3 * v * v * u * b + 3 * v * u * u * d + u * u * u * Y]);
      }
      x = X; y = Y;
    } else {
      const X = next(), Y = next();
      if (kind === 'M') points.push([X, Y]);
      else for (let j = 1; j <= 8; j++) points.push([x + (X - x) * j / 8, y + (Y - y) * j / 8]);
      x = X; y = Y;
    }
  }
  const along = [0];
  for (let j = 1; j < points.length; j++) along.push(along[j - 1] + hypot(points[j][0] - points[j - 1][0], points[j][1] - points[j - 1][1]));
  const out = new Float32Array(DRAWN * 2);
  for (let q = 0, j = 0; q < DRAWN; q++) {
    const at = q / (DRAWN - 1) * along.at(-1);
    while (j < along.length - 2 && along[j + 1] < at) j++;
    const u = (at - along[j]) / (along[j + 1] - along[j] || 1);
    out[q * 2] = mix(points[j][0], points[j + 1][0], u); out[q * 2 + 1] = mix(points[j][1], points[j + 1][1], u);
  }
  return out;
}

/* How wide the threads spread at each drawn point: little along the ground, full where they draw. */
function weigh(sheet) {
  let f = Array.from({ length: DRAWN }, (_, i) => (sheet[i * 2 + 1] > 88.5 ? 0.3 : 1));
  for (let q = 0; q < 4; q++) f = f.map((_, i) => { let a = 0; for (let j = -4; j <= 4; j++) a += f[clamp(i + j, 0, DRAWN - 1)]; return a / 9; });
  return f.map((v, i) => v * smooth(min(i, DRAWN - 1 - i) / 14));
}

export function mountSilkLines(heading, { drawing = 'bubble', spot, text = heading, calm } = {}) {
  const art = DRAWINGS[drawing], sheet = trace(art.path), heavy = weigh(sheet), c = rgb(art.ink), soft = rgb(art.soft);
  const canvas = document.createElement('canvas');
  canvas.className = 'silk-lines-canvas'; canvas.setAttribute('aria-hidden', 'true');
  heading.classList.add('silk-lines'); heading.prepend(canvas);

  const field = () => new Float32Array(N);
  const baseX = field(), baseY = field(), loose = field(), X = field(), Y = field(), nx = field(), ny = field();
  const dx = field(), dy = field(), vx = field(), vy = field(), part = field(), pen = field();
  for (let i = 0; i < DRAWN; i++) pen[BEFORE + i] = heavy[i];
  let dark = false, small = false, size = 100, left = 0, top = 0, lines = null, grow = 0, beat = 0, leanX = 0, leanY = 0;
  let px = null, py = null, pushX = 0, pushY = 0;

  function measure({ w, h, dark: night }) {
    dark = night;
    const box = canvas.getBoundingClientRect(), words = text.getBoundingClientRect(), stand = spot.getBoundingClientRect();
    small = words.width < 760;
    size = small ? 96 : min(116, 96 + max(0, innerHeight - 760) * 0.14);
    left = stand.left - box.left + (stand.width - size) / 2; top = h - 36 - size * 0.9;
    const from = words.left - box.left, to = words.right - box.left, ground = top + size * 0.9;
    // Straight under the words, and loose in the margins on either side.
    const put = (i, x) => {
      const f = x < from ? smooth((from - x) / (from + 70)) : x > to ? smooth((x - to) / (w + 70 - to)) : 0, a = min(46, (x < from ? from : w - to) * 0.3 + 8);
      baseX[i] = x; baseY[i] = ground - f * a * 0.3; loose[i] = f * a;
    };
    for (let i = 0; i < BEFORE; i++) put(i, mix(w + 70, left + size, i / (BEFORE - 1)));
    for (let i = 0; i < AFTER; i++) put(END + i, mix(left, -70, (i + 1) / AFTER));
    // Blue in from the left, the drawing's own colour under the words, violet out to the right.
    const [first, last] = ENDS[dark ? 'dark' : 'light'], ink = dark ? blend(c, WHITE, 0.5) : c;
    const a = left / w, b = (left + size) / w, e = 12 / w;
    lines = canvas.getContext('2d').createLinearGradient(0, 0, w, 0);
    lines.addColorStop(0, css(first));
    // A little fainter where it draws.
    for (const [p, v] of [[min(0.35, a - e * 2), 1], [a - e, 1], [a + e, 0.9], [b - e, 0.9], [b + e, 1]]) lines.addColorStop(clamp(p, 0, 0.999), css(ink, v));
    lines.addColorStop(1, css(last));
  }

  function step(dt) {
    // They draw themselves in as the heading comes up the screen.
    const want = clamp((innerHeight * 0.98 - canvas.getBoundingClientRect().top) / (innerHeight * 0.5)), was = grow;
    grow += (want - grow) * (1 - Math.exp(-dt * 4.5));
    if (was < 0.97 && grow >= 0.97) beat = 1;
    beat *= Math.exp(-dt * 1.5);
    const on = px !== null, reach = small ? 62 : 86, ease = 1 - Math.exp(-dt * 2.4);
    leanX += ((on ? clamp((px - left - size / 2) / size, -1, 1) : 0) * size * 0.06 - leanX) * ease;
    leanY += ((on ? clamp((py - top - size / 2) / size, -1, 1) : 0) * size * 0.05 - leanY) * ease;
    for (let i = 1; i < N - 1; i++) {
      const pin = i < BEFORE || i >= END ? 16 : 30;
      let ax = (dx[i - 1] + dx[i + 1] - 2 * dx[i]) * 420 - dx[i] * pin, ay = (dy[i - 1] + dy[i + 1] - 2 * dy[i]) * 420 - dy[i] * pin, near = 0;
      if (on) {
        const ex = X[i] - px, ey = Y[i] - py, d = hypot(ex, ey) || 1;
        if (d < reach) { near = 1 - d / reach; const f = near * near * 1500; ax += ex / d * f + pushX * near * 5; ay += ey / d * f + pushY * near * 5; }
      }
      part[i] += (near * near - part[i]) * (1 - Math.exp(-dt * (near ? 9 : 3.2)));
      vx[i] = (vx[i] + ax * dt) * (1 - 3.4 * dt); vy[i] = (vy[i] + ay * dt) * (1 - 3.4 * dt);
    }
    for (let i = 1; i < N - 1; i++) { dx[i] = clamp(dx[i] + vx[i] * dt, -60, 60); dy[i] = clamp(dy[i] + vy[i] * dt, -60, 60); }
    pushX *= 1 - 6 * dt; pushY *= 1 - 6 * dt;
  }

  function place(t) {
    const s = size / 100;
    for (let i = 0; i < N; i++) {
      let x = baseX[i], y = baseY[i];
      if (i >= BEFORE && i < END) {
        const k = (i - BEFORE) * 2, u = sheet[k], v = sheet[k + 1], [mx, my] = art.move(u, v, t, beat);
        x = left + (u + mx) * s + sin(t * 0.7 + i * 0.021) * size * 0.004; y = top + (v + my) * s + cos(t * 0.6 + i * 0.026) * size * 0.005;
      } else y += sin(t * 0.55 + i * 0.09) * loose[i] * 0.2;
      X[i] = x + dx[i]; Y[i] = y + dy[i];
    }
    for (let i = 0; i < N; i++) {
      const p = max(0, i - 2), q = min(N - 1, i + 2), ex = X[q] - X[p], ey = Y[q] - Y[p], l = hypot(ex, ey) || 1;
      nx[i] = -ey / l; ny[i] = ex / l;
      // The side must not flip at sharp corners, or the threads would cross there.
      if (i) { nx[i] = mix(nx[i], nx[i - 1], 0.45); ny[i] = mix(ny[i], ny[i - 1], 0.45); }
    }
  }

  function frame(g, { w, h, dt, t, still }) {
    if (still) { grow = 1; beat = 0; } else step(dt);
    place(t); g.clearRect(0, 0, w, h);
    const shown = smooth(grow);
    // One soft shape behind the drawing.
    const r0 = size * 0.37 * mix(0.6, 1, shown) * (1 + beat * 0.05), ox = left + size * 0.56 - leanX, oy = top + size * 0.55 - leanY;
    g.beginPath();
    for (let i = 0; i <= 72; i++) {
      const a = i / 36 * PI, r = r0 * (1 + 0.13 * sin(a * 2 + t * 0.12) + 0.08 * sin(a * 3 - t * 0.17) + 0.03 * sin(a * 5 + t * 0.3));
      g[i ? 'lineTo' : 'moveTo'](ox + cos(a) * r * 1.14, oy + sin(a) * r);
    }
    const fill = g.createLinearGradient(ox - r0, oy - r0, ox + r0, oy + r0);
    fill.addColorStop(0, css(dark ? blend(c, WHITE, 0.12) : blend(soft, WHITE, 0.35), (dark ? 0.36 : 0.95) * shown));
    fill.addColorStop(1, css(dark ? c : blend(soft, c, 0.16), (dark ? 0.2 : 0.95) * shown));
    g.fillStyle = fill; g.fill();
    // The threads: one fine line each, side by side where they draw, loose where they run free.
    const start = floor((1 - shown) * N), spread = max(3.6, size * 0.024), qx = cos(-0.62), qy = sin(-0.62);
    if (N - start < 3) return;
    g.lineCap = g.lineJoin = 'round'; g.lineWidth = 1; g.strokeStyle = lines; g.globalAlpha = dark ? 0.85 : 0.8;
    for (let j = 0; j < STRANDS; j++) {
      const o = j / (STRANDS - 1) * 2 - 1;
      let lx = 0, ly = 0;
      g.beginPath();
      for (let i = start; i < N; i++) {
        const free = loose[i] * cos(i * 0.052 + t * 0.33 + o * 0.35) * o + part[i] * (small ? 11 : 15) * o, side = spread * o * max(pen[i], 1 - min(1, loose[i] / 14));
        const x = X[i] + nx[i] * (free + side * 0.3) + qx * side * 0.8, y = Y[i] + ny[i] * (free + side * 0.3) + qy * side * 0.8;
        if (i === start) g.moveTo(x, y);
        else if (i === start + 1) g.lineTo((lx + x) / 2, (ly + y) / 2);
        else g.quadraticCurveTo(lx, ly, (lx + x) / 2, (ly + y) / 2);
        lx = x; ly = y;
      }
      g.lineTo(lx, ly); g.stroke();
    }
    g.globalAlpha = 1;
  }

  const stage = canvasStage(canvas, { measure, frame, watch: [heading, spot], calm });
  const at = (event) => {
    const box = canvas.getBoundingClientRect(), x = event.clientX - box.left, y = event.clientY - box.top;
    if (px !== null) { pushX = clamp((x - px) * 30, -450, 450); pushY = clamp((y - py) * 30, -450, 450); }
    px = x; py = y;
  };
  const off = () => { px = py = null; };
  const press = (event) => {
    at(event); beat = 1;
    let near = 0, best = Infinity;
    for (let i = 0; i < N; i++) { const d = (X[i] - px) ** 2 + (Y[i] - py) ** 2; if (d < best) { best = d; near = i; } }
    for (let j = max(1, near - 14); j < min(N - 1, near + 14); j++) vy[j] += 300 * (0.5 + 0.5 * cos((j - near) / 14 * PI));
  };
  const lift = (event) => { if (event.pointerType !== 'mouse') off(); };
  const events = { pointermove: at, pointerdown: press, pointerleave: off, pointercancel: off, pointerup: lift };
  for (const [name, run] of Object.entries(events)) heading.addEventListener(name, run, { passive: true });
  return { dispose() { stage.dispose(); canvas.remove(); for (const [name, run] of Object.entries(events)) heading.removeEventListener(name, run); } };
}
