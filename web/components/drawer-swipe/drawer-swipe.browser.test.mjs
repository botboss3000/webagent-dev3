// A swipe from the screen's edge over a long, scrollable text, with a real finger: once it is a swipe the
// text stands still however the finger turns, also on a phone that took the first pixels as a scroll, and
// after a page switch fired under the finger. The next ordinary scroll works as before.
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import http from 'node:http';
import path from 'node:path';
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const root = path.resolve(new URL('../../..', import.meta.url).pathname);
const PAGE = `<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1"><style>body{margin:0}</style>
<div id="text" style="position:fixed;inset:0;overflow-y:auto"><div style="height:6000px">Text</div></div>
<div id="drawer" style="position:fixed;inset:0 0 0 auto;width:300px;background:#222;display:none"></div>`;
// In at a slant and then straight up, and ordinary scrolls in the middle and along the edge.
const DRAGS = [
  ['drawer', [[385, 400], [300, 320], [290, 120]], false],
  ['page switch', [[5, 400], [90, 320], [100, 120]], false],
  ['middle', [[200, 600], [200, 300]], true],
  ['along the edge', [[385, 600], [380, 300]], true],
];
// When the browser lets a touch become a scroll (about 15 px here), a later lock comes too late to refuse it.
let lock = 6;
const server = http.createServer(async (req, res) => {
  const { pathname } = new URL(req.url, 'http://localhost');
  if (pathname === '/') { res.setHeader('content-type', 'text/html'); return res.end(PAGE); }
  if (pathname === '/config/web/rubber-band.json') {
    res.setHeader('content-type', 'application/json');
    return res.end(JSON.stringify({ edge_swipe: { start_zone_px: 36, distance_px: 56, lock_px: lock, horizontal_ratio: 1, reverse_px: 8 } }));
  }
  try {
    res.setHeader('content-type', 'text/javascript');
    res.end(await fs.readFile(path.join(root, path.normalize(pathname))));
  } catch { res.statusCode = 404; res.end(); }
});
await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
const browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
try {
  for (lock of [6, 60]) for (const [name, points, scrolls] of DRAGS) {
    const context = await browser.newContext({ hasTouch: true, isMobile: true, viewport: { width: 390, height: 844 } });
    const page = await context.newPage();
    await page.goto('http://127.0.0.1:' + server.address().port + '/');
    await page.evaluate(async () => {
      const { addDrawer } = await import('/web/components/drawer-swipe/drawer-swipe.js');
      const { rubberBand } = await import('/web/components/rubber-band/rubber-band.js');
      window.lockNow = () => rubberBand().edge_swipe.lock_px;
      window.text = document.getElementById('text');
      window.fired = 0;
      window.late = 0;
      const drawer = document.getElementById('drawer');
      let gone = null;
      addDrawer({ side: 'right', open: () => { drawer.style.display = ''; gone = addDrawer({ side: 'right', panel: drawer, close: () => { drawer.style.display = 'none'; gone(); } }); } });
      addDrawer({ side: 'left', trigger: () => { fired += 1; } });
      window.addEventListener('touchmove', (event) => { if (!event.cancelable) late += 1; }, { capture: true, passive: true });
    });
    await page.waitForFunction((want) => lockNow() === want, lock);
    const cdp = await context.newCDPSession(page);
    const touch = (type, x, y) => cdp.send('Input.dispatchTouchEvent', { type, touchPoints: type === 'touchEnd' ? [] : [{ x, y }] });
    const drag = async (points) => {
      const before = await page.evaluate(() => { text.scrollTop = 2000; late = 0; return text.scrollTop; });
      await touch('touchStart', ...points[0]);
      for (let i = 1; i < points.length; i += 1) {
        const [[x0, y0], [x1, y1]] = [points[i - 1], points[i]];
        const steps = Math.ceil(Math.hypot(x1 - x0, y1 - y0) / 6);
        for (let n = 1; n <= steps; n += 1) { await touch('touchMove', x0 + (x1 - x0) * n / steps, y0 + (y1 - y0) * n / steps); await page.waitForTimeout(8); }
      }
      const moved = await page.evaluate((from) => Math.round(text.scrollTop - from), before);
      await touch('touchEnd');
      await page.waitForTimeout(400);
      return moved;
    };
    const moved = Math.abs(await drag(points));
    if (scrolls) assert.ok(moved > 150, `lock ${lock}, ${name}: scrolls as ever, moved ${moved}`);
    else {
      // Until a late lock the text follows the finger; from then on it stands still.
      assert.ok(moved <= lock, `lock ${lock}, ${name}: the text stays, moved ${moved}`);
      assert.equal(await page.evaluate(() => late > 0), lock !== 6, 'only the late lock meets a scroll the browser no longer lets it refuse');
      assert.equal(await page.evaluate(() => fired), name === 'page switch' ? 1 : 0);
    }
    assert.equal(await page.evaluate(() => text.style.overflowY), 'auto', 'the text may scroll again');
    await context.close();
  }
} finally {
  await browser.close();
  server.close();
}
