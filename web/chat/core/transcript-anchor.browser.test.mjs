// Browser fixture: the send animation in real Chromium layout. Mounts the real transcript anchor
// over a right-aligned user bubble and a composer, sends, samples the flying copy every frame and proves:
//   - the copy keeps the final bubble's left edge and width on every frame (it only rises);
//   - it starts at the composer and moves up to the slot;
//   - the view ends at the instant landing position (the bubble 62px below the header), copy removed.
import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..', '..');

const PAGE = `<!doctype html><meta charset="utf-8">
<style>
body{margin:0}
#surface{position:relative;width:390px;height:600px;display:flex;flex-direction:column}
#head{height:0}
#scroller{flex:1;overflow:auto}
#inner{display:flex;flex-direction:column;gap:12px;padding:0 12px var(--v3-anchor-extra,0px)}
.filler{height:120px;background:#eee}
.bubble-row-user{display:flex;justify-content:flex-end}
.bubble{width:180px;height:40px;background:#36c}
#composer textarea{display:block;width:100%;height:60px;box-sizing:border-box}
</style>
<body><div id="surface"><div id="head"></div><div id="scroller"><div id="inner"></div></div>
<div id="composer"><textarea class="composer-input"></textarea></div></div>
<script type="module">
import { mountTranscriptAnchor } from '/web/chat/core/transcript-anchor.js';
const surface = document.querySelector('#surface'), scroller = document.querySelector('#scroller'), inner = document.querySelector('#inner');
for (let i = 0; i < 12; i++) inner.insertAdjacentHTML('beforeend', '<div class="filler"></div>');
const anchor = mountTranscriptAnchor({ scroller, inner, header: document.querySelector('#head'), composer: document.querySelector('#composer'),
  layer: surface, userSelector: '.bubble-row-user[data-public-id]',
  getProfile: () => ({ user_turn_anchor: { send_animation: { duration_ms: 400, max_glide_px: 100000 } } }) });
scroller.scrollTop = scroller.scrollHeight;
window.send = () => new Promise((resolve) => {
  const field = document.querySelector('#composer textarea').getBoundingClientRect();
  inner.insertAdjacentHTML('beforeend', '<div class="bubble-row-user" data-public-id="m1"><div class="bubble"></div></div>');
  const bubble = inner.lastElementChild.querySelector('.bubble');
  anchor.armSend();
  anchor.published({ role: 'user', id: 'm1' });
  const frames = [];
  const started = performance.now();
  const sample = () => {
    const overlay = surface.querySelector(':scope > div[aria-hidden="true"]');
    const ghost = overlay?.firstElementChild;
    if (ghost) { const r = ghost.getBoundingClientRect(); frames.push({ left: r.left, width: r.width, top: r.top }); }
    if ((overlay || performance.now() - started < 100) && performance.now() - started < 3000) return requestAnimationFrame(sample);
    // One more frame for the final landing correction.
    requestAnimationFrame(() => {
      const end = bubble.getBoundingClientRect();
      resolve({ frames, fieldTop: field.top, end: { left: end.left, width: end.width, top: end.top },
        scrollerTop: scroller.getBoundingClientRect().top, overlayLeft: Boolean(surface.querySelector(':scope > div[aria-hidden="true"]')),
        hidden: bubble.style.visibility });
    });
  };
  requestAnimationFrame(sample);
});
// Overlays the composer as the chat does, sets a 16px gap, then grows the composer by 60px at the end or scrolled up.
window.growComposer = async (scrolledUp) => {
  const frames = (n) => new Promise((resolve) => { const step = () => (n-- > 0 ? requestAnimationFrame(step) : resolve()); step(); });
  const composer = document.querySelector('#composer'), field = composer.querySelector('textarea');
  composer.style.cssText = 'position:absolute;left:0;right:0;bottom:0';
  anchor.setBottomGap(16);
  await frames(2);
  scroller.scrollTop = scrolledUp ? 200 : scroller.scrollHeight;
  await frames(2);
  const measure = () => ({ scrollTop: scroller.scrollTop, gap: composer.getBoundingClientRect().top - inner.lastElementChild.getBoundingClientRect().bottom,
    rowTop: inner.children[3].getBoundingClientRect().top });
  const before = measure();
  field.style.height = '120px';
  await frames(3);
  return { before, after: measure() };
};
window.ready = true;
</script>`;

async function withPage(run) {
  const server = createServer(async (request, response) => {
    const url = new URL(request.url, 'http://127.0.0.1');
    if (url.pathname === '/') { response.writeHead(200, { 'content-type': 'text/html; charset=utf-8' }); return response.end(PAGE); }
    try {
      const file = path.join(ROOT, path.normalize(url.pathname));
      if (!file.startsWith(ROOT + path.sep + 'web' + path.sep)) throw new Error('outside');
      const bytes = await readFile(file);
      response.writeHead(200, { 'content-type': file.endsWith('.js') ? 'text/javascript; charset=utf-8' : 'application/octet-stream' });
      response.end(bytes);
    } catch { response.writeHead(404); response.end(); }
  });
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  let browser = null;
  try {
    const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
    browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
    const page = await (await browser.newContext({ viewport: { width: 390, height: 700 } })).newPage();
    const errors = [];
    page.on('pageerror', (error) => errors.push(error.message));
    await page.goto(`http://127.0.0.1:${server.address().port}/`);
    await page.waitForFunction(() => window.ready === true, null, { timeout: 20000 });
    await run(page, errors);
  } finally {
    await browser?.close();
    await new Promise((resolve) => server.close(resolve));
  }
}

test('a sent bubble rises straight up from the composer at its final left edge and width, then lands', async () => {
  await withPage(async (page, errors) => {
    const result = await page.evaluate(() => window.send());
    assert.ok(result.frames.length >= 3, 'the flight drew several frames: ' + result.frames.length);
    for (const frame of result.frames) {
      assert.ok(Math.abs(frame.left - result.end.left) <= 1, `every frame keeps the final left edge (${frame.left} vs ${result.end.left})`);
      assert.ok(Math.abs(frame.width - result.end.width) <= 1, `every frame keeps the final width (${frame.width} vs ${result.end.width})`);
    }
    const first = result.frames[0], last = result.frames.at(-1);
    assert.ok(first.top > last.top, `the copy moves up (${first.top} -> ${last.top})`);
    assert.ok(Math.abs(first.top - result.fieldTop) <= 60, `the copy starts at the composer (${first.top} vs field ${result.fieldTop})`);
    assert.ok(Math.abs(result.end.top - result.scrollerTop - 62) <= 2, `the bubble lands 62px below the header (${result.end.top - result.scrollerTop})`);
    assert.equal(result.overlayLeft, false, 'the flying copy is removed');
    assert.equal(result.hidden, '', 'the real bubble is shown again');
    assert.deepEqual(errors, []);
  });
});

test('at the end, the last message stays the gap above a growing composer', async () => {
  await withPage(async (page, errors) => {
    const { before, after } = await page.evaluate(() => window.growComposer(false));
    assert.ok(Math.abs(before.gap - 16) <= 1, `16px above the composer before (${before.gap})`);
    assert.ok(Math.abs(after.gap - 16) <= 1, `16px above the taller composer (${after.gap})`);
    assert.ok(after.scrollTop > before.scrollTop, 'the view moved up with the composer');
    assert.deepEqual(errors, []);
  });
});

test('scrolled up, a growing composer leaves the view where it is', async () => {
  await withPage(async (page, errors) => {
    const { before, after } = await page.evaluate(() => window.growComposer(true));
    assert.equal(after.scrollTop, before.scrollTop, 'scroll position unchanged');
    assert.ok(Math.abs(after.rowTop - before.rowTop) <= 0.5, `rows stay under the header (${before.rowTop} -> ${after.rowTop})`);
    assert.deepEqual(errors, []);
  });
});
