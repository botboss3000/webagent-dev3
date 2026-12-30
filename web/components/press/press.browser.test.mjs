// Browser fixture for the press effect, on the Components page's press specimen: a full press shrinks,
// washes, activates once and fades back; a drag-off cancels with no click; touch vibrates on
// down and release, and only on down when cancelled.

import test from 'node:test';
import assert from 'node:assert/strict';
import { openCategory, openComponentsPage, startServer } from '../../admin/pages/components/__fixtures__/page-fixture.mjs';

// The server has no config/web/press.json, so the effect runs with the defaults in press.js.
const ROUND = '[data-component="press"] .btn-icon';
const WIDE = '[data-component="press"] .btn:not(.btn-icon)';

test('press: shrink and wash on down, activate once, cancel on drag-off, vibrate on touch', async () => {
  const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
  const { server, origin } = await startServer();
  const browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
  try {
    const context = await browser.newContext({ viewport: { width: 1280, height: 900 }, hasTouch: true });
    const page = await context.newPage();
    const errors = [];
    page.on('pageerror', (error) => errors.push(String(error)));
    // A navigation resets the recorded pulses, so failures name any after the first load.
    const navigations = [];
    page.on('framenavigated', (frame) => frame === page.mainFrame() && navigations.push(frame.url()));
    page.setDefaultTimeout(8000);
    await page.addInitScript(() => {
      window.__pulses = [];
      navigator.vibrate = (ms) => (window.__pulses.push(ms), true);
      window.__clicks = 0;
      window.__cancels = 0;
      document.addEventListener('pointercancel', () => { window.__cancels += 1; }, true);
      document.addEventListener('click', (event) => {
        if (event.target.closest?.('[data-component="press"]')) window.__clicks += 1;
      });
    });
    await openComponentsPage(page, origin);
    await openCategory(page, 'behaviours', ROUND);
    // A sideways touch drag at a page that cannot scroll sideways is Chromium's back swipe: on a
    // busy runner it navigated back to about:blank and cleared the recorded pulses.
    await page.addStyleTag({ content: 'html, body { overscroll-behavior: none; }' });
    await page.waitForSelector(ROUND);
    // Each card's list of where it is used is filled in once the app's files are read, and makes it taller.
    await page.waitForFunction(() => !document.querySelector('.spl-detail-body').textContent.includes('checking the app…'), null, { timeout: 30000 });
    // Specimens above load on their own time and push the buttons down: wait until the page has kept
    // one height for a second, so a measured place stays right.
    await page.waitForFunction(() => {
      const height = document.getElementById('page-body').scrollHeight;
      if (window.__height !== height) { window.__height = height; window.__steadySince = performance.now(); }
      return performance.now() - window.__steadySince > 1000;
    }, null, { polling: 100, timeout: 20000 });

    const look = (selector) =>
      page.$eval(selector, (node) => ({
        state: node.dataset.pressState ?? null,
        wash: Number(getComputedStyle(node, '::before').opacity),
        scale: getComputedStyle(node).scale,
      }));
    // Transitions are awaited per frame in the page rather than by fixed waits, which a busy
    // runner can outlast or fall short of.
    const settled = (selector, scale) =>
      page.waitForFunction(
        ([target, value]) => getComputedStyle(document.querySelector(target)).scale === value,
        [selector, scale],
        { polling: 'raf' },
      );
    const centre = async (selector) => {
      await page.locator(selector).scrollIntoViewIfNeeded();
      const box = await page.locator(selector).boundingBox();
      return { x: box.x + box.width / 2, y: box.y + box.height / 2 };
    };

    // Full mouse press on the round button: shrinks to 0.92 with the wash fully in.
    let round = await centre(ROUND);
    await page.mouse.move(round.x, round.y);
    await page.mouse.down();
    await settled(ROUND, '0.92');
    await page.waitForTimeout(100);
    const held = await look(ROUND);
    assert.equal(held.state, 'down', 'the control is pressed');
    assert.equal(held.scale, '0.92', `round controls shrink to scale_round ${JSON.stringify(held)}`);
    assert.ok(Math.abs(held.wash - 0.14) < 0.01, `the wash fades in to wash_opacity ${JSON.stringify(held)}`);
    await page.mouse.up();
    // Checked on every frame in the page: a fixed wait plus a read-back can outlast hold_ms
    // on a busy runner and see the wash already fading.
    await page.waitForFunction(
      (selector) => {
        const node = document.querySelector(selector);
        return !node.dataset.pressState && Number(getComputedStyle(node, '::before').opacity) > 0.1;
      },
      ROUND,
      { polling: 'raf' },
    );
    await page.waitForFunction(
      (selector) => Number(getComputedStyle(document.querySelector(selector), '::before').opacity) === 0,
      ROUND,
      { polling: 'raf' },
    );
    assert.equal(await page.evaluate(() => window.__clicks), 1, 'a full press activates once');
    assert.deepEqual(await page.evaluate(() => window.__pulses), [], 'a mouse never vibrates');

    // Wide controls take the slight shrink.
    const wide = await centre(WIDE);
    await page.mouse.move(wide.x, wide.y);
    await page.mouse.down();
    await settled(WIDE, '0.98');

    // Drag off past the slop and release: cancelled, no click, and coming back does not re-press.
    await page.mouse.move(wide.x, wide.y + 120, { steps: 4 });
    await page.mouse.move(wide.x, wide.y, { steps: 4 });
    assert.equal((await look(WIDE)).state, null, 're-entry stays cancelled');
    await page.mouse.up();
    await page.waitForTimeout(100);
    assert.equal(await page.evaluate(() => window.__clicks), 1, 'a cancelled press does not activate');

    // Touch: a tap vibrates on down and release; a touch dragged off only on down.
    const cdp = await context.newCDPSession(page);
    const touch = (type, point) =>
      cdp.send('Input.dispatchTouchEvent', { type, touchPoints: point ? [{ x: point.x, y: point.y }] : [] });
    round = await centre(ROUND);
    await touch('touchStart', round);
    await page.waitForFunction(() => window.__pulses.length === 1);
    await touch('touchEnd');
    await page.waitForFunction(() => window.__pulses.length === 2);
    assert.deepEqual(await page.evaluate(() => window.__pulses), [10, 6], 'a tap pulses on down and release');
    assert.equal(await page.evaluate(() => window.__clicks), 2, 'a tap activates');
    await page.evaluate(() => (window.__pulses = []));
    await touch('touchStart', round);
    await page.waitForFunction(() => window.__pulses.length === 1);
    await touch('touchMove', { x: round.x + 80, y: round.y });
    await touch('touchEnd');
    await page.waitForTimeout(400);
    assert.deepEqual(
      await page.evaluate(() => window.__pulses),
      [10],
      `a cancelled touch pulses only on down (main-frame navigations: ${JSON.stringify(navigations)})`,
    );
    assert.equal(await page.evaluate(() => window.__clicks), 2, 'a cancelled touch does not activate');

    // A touch that slides off and is then taken over by the browser (pointercancel, no pointerup)
    // still ends its block, so the button can be activated again later.
    await page.evaluate(() => { window.__pulses = []; window.__cancels = 0; });
    round = await centre(ROUND);
    await touch('touchStart', round);
    await page.waitForFunction(() => window.__pulses.length === 1);
    await touch('touchMove', { x: round.x + 80, y: round.y });
    await touch('touchCancel');
    await page.waitForFunction(() => window.__cancels > 0, null, { polling: 'raf' });
    await page.waitForTimeout(1100);
    await page.$eval(ROUND, (button) => button.click());
    await page.waitForFunction(() => window.__clicks === 3, null, { polling: 'raf' });

    // Stay off the button for over a second before coming back: the release must still be cancelled.
    const slow = await centre(WIDE);
    await page.mouse.move(slow.x, slow.y);
    await page.mouse.down();
    await settled(WIDE, '0.98');
    await page.mouse.move(slow.x, slow.y + 120, { steps: 4 });
    await page.waitForTimeout(1300);
    await page.mouse.move(slow.x, slow.y, { steps: 4 });
    await page.mouse.up();
    await page.waitForTimeout(100);
    assert.equal(await page.evaluate(() => window.__clicks), 3, 'a slow slide-off does not activate');
    // A new press right after the cancelled one works at once.
    await page.mouse.move(slow.x, slow.y);
    await page.mouse.down();
    await page.mouse.up();
    await page.waitForFunction(() => window.__clicks === 4, null, { polling: 'raf' });

    assert.deepEqual(errors, [], `no page errors: ${errors.join(' | ')}`);
    await context.close();
  } finally {
    await browser.close();
    server.close();
  }
});
