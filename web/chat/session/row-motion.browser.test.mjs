// A section opened while its heading travels up the list: its rows start at the heading, unseen, and stay
// below it all the way; closed again, they go back to it in the shorter time.
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import http from 'node:http';
import path from 'node:path';
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const root = path.resolve(new URL('../../..', import.meta.url).pathname);
const server = http.createServer(async (req, res) => {
  const { pathname } = new URL(req.url, 'http://localhost');
  if (pathname === '/') { res.setHeader('content-type', 'text/html'); return res.end('<!doctype html><div id="list" style="position:relative;height:700px;overflow:hidden"></div>'); }
  try {
    res.setHeader('content-type', 'text/javascript');
    res.end(await fs.readFile(path.join(root, path.normalize(pathname))));
  } catch { res.statusCode = 404; res.end(); }
});
await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
const browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
try {
  const page = await browser.newPage({ viewport: { width: 390, height: 844 } });
  await page.goto('http://127.0.0.1:' + server.address().port + '/');
  const seen = await page.evaluate(async () => {
    const { watchPlaces } = await import('/web/chat/session/row-motion.js');
    const list = document.getElementById('list');
    const line = (place, height) => `<div data-place="${place}" style="height:${height}px"></div>`;
    // Closed, the heading rests at the foot of the list; open, at its top with its rows below it.
    const draw = (open) => { list.innerHTML = open ? line('section:waiting', 40) + line('a', 60) + line('b', 60) : line('other', 400) + line('section:waiting', 40); };
    const into = (place) => (place === 'a' || place === 'b' ? 'section:waiting' : null);
    const middle = (el) => { const box = el.getBoundingClientRect(); return box.top + box.height / 2; };
    draw(false);
    const play = watchPlaces(list);
    draw(true);
    play({ into, opened: 'section:waiting' });
    const moving = list.getAnimations({ subtree: true });
    for (const one of moving) one.pause();
    const gaps = [0, 20, 60, 120, 249].map((at) => {
      for (const one of moving) one.currentTime = at;
      const head = middle(list.querySelector('[data-place="section:waiting"]'));
      return ['a', 'b'].map((place) => Math.round(middle(list.querySelector(`[data-place="${place}"]`)) - head));
    });
    const times = moving.map((one) => one.effect.getTiming().duration);
    for (const one of moving) one.finish();
    const back = watchPlaces(list);
    draw(false);
    back({ into });
    return { gaps, times, closing: list.getAnimations({ subtree: true }).map((one) => one.effect.getTiming().duration) };
  });
  assert.deepEqual(seen.times, [250, 250, 250]);
  assert.deepEqual(seen.gaps[0], [0, 0], 'the rows start at their heading');
  for (const [a, b] of seen.gaps.slice(1)) assert.ok(a > 0 && b > a, 'the rows stay below their heading, in order: ' + JSON.stringify(seen.gaps));
  assert.ok(seen.closing.filter((ms) => ms === 200).length >= 3, 'heading and rows close in the shorter time: ' + seen.closing);
} finally {
  await browser.close();
  server.close();
}
