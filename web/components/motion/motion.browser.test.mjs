// A row that opens in place (unfold): it grows from nothing to its full height, its state is the new one at
// once, a closing body stays out of reach and leaves no style behind, a press halfway turns it round, and
// nothing moves with reduced motion. The settings file reaches the styles.
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import http from 'node:http';
import path from 'node:path';
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const root = path.resolve(new URL('../../..', import.meta.url).pathname);
const PAGE = `<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1"><link rel="stylesheet" href="/web/shell/tokens.css"><link rel="stylesheet" href="/web/components/list/list.css">
<div class="list"><div class="list-item"><div class="list-row">Row</div><div class="list-body"><div style="height:200px">Content</div></div></div></div>`;
const server = http.createServer(async (req, res) => {
  const { pathname } = new URL(req.url, 'http://localhost');
  if (pathname === '/') { res.setHeader('content-type', 'text/html'); return res.end(PAGE); }
  if (pathname === '/config/web/motion.json') { res.setHeader('content-type', 'application/json'); return res.end('{"speed_ms":400,"closing_faster_percent":50}'); }
  try {
    res.setHeader('content-type', pathname.endsWith('.css') ? 'text/css' : 'text/javascript');
    res.end(await fs.readFile(path.join(root, path.normalize(pathname))));
  } catch { res.statusCode = 404; res.end(); }
});
await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
const browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
try {
  for (const reducedMotion of ['no-preference', 'reduce']) {
    const page = await browser.newPage({ viewport: { width: 390, height: 844 }, reducedMotion });
    await page.goto('http://127.0.0.1:' + server.address().port + '/');
    const seen = await page.evaluate(async () => {
      const { installMotion, unfold } = await import('/web/components/motion/motion.js');
      await installMotion();
      const style = getComputedStyle(document.documentElement);
      const item = document.querySelector('.list-item');
      const body = document.querySelector('.list-body');
      const set = (open) => { item.classList.toggle('expanded', open); unfold(body, open); };
      // The body's height at a share of its motion, or null when nothing moves.
      const at = (share) => {
        const [run] = body.getAnimations();
        if (!run) return null;
        run.pause();
        run.currentTime = run.effect.getTiming().duration * share;
        return body.offsetHeight;
      };
      const out = { vars: [style.getPropertyValue('--motion-open'), style.getPropertyValue('--motion-close')] };
      set(true);
      out.opening = [at(0), at(0.3), at(0.999)];
      body.getAnimations()[0]?.finish();
      await new Promise((resolve) => setTimeout(resolve, 50));
      set(false);
      out.closing = [at(0), at(0.999)];
      out.half = at(0.1);
      out.reach = getComputedStyle(body).pointerEvents;
      set(true);
      out.again = [at(0), body.style.display];
      body.getAnimations()[0]?.finish();
      await new Promise((resolve) => setTimeout(resolve, 50));
      out.full = body.offsetHeight;
      out.left = body.getAttribute('style') || '';
      set(false);
      body.getAnimations()[0]?.finish();
      await new Promise((resolve) => setTimeout(resolve, 50));
      out.shut = [body.offsetHeight, body.getAttribute('style') || ''];
      return out;
    });
    assert.deepEqual(seen.vars, reducedMotion === 'reduce' ? ['0ms', '0ms'] : ['400ms', '200ms'], 'the styles get the settings, or no time at all');
    assert.ok(seen.full > 200);
    assert.deepEqual([seen.left, seen.shut], ['', [0, '']], 'no style stays behind');
    if (reducedMotion === 'reduce') assert.deepEqual([seen.opening, seen.closing], [[null, null, null], [null, null]]);
    else {
      assert.ok(seen.opening[0] <= 2 && seen.opening[1] > 2 && seen.opening[1] < seen.full && seen.opening[2] >= seen.full - 2, JSON.stringify(seen));
      assert.ok(seen.closing[0] >= seen.full - 2 && seen.closing[1] <= 2, JSON.stringify(seen));
      assert.equal(seen.reach, 'none');
      assert.ok(seen.half > 2 && Math.abs(seen.again[0] - seen.half) <= 2 && seen.again[1] === '', JSON.stringify(seen));
    }
    await page.close();
  }
} finally {
  await browser.close();
  server.close();
}
