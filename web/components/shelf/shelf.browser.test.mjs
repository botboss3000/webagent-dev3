// Browser fixture for the shared slide-in shelf: one panel and its backdrop slide in from a
// left, right or bottom edge inside the card that contains it (a bottom shelf closes when its
// grip is dragged down and springs back from a short drag), inherit that card's clip and corners,
// return to their home slots (persistent) or are removed (ephemeral) after closing, and stay
// immediate under reduced motion.

import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const WEB = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const TYPES = {
  '.html': 'text/html; charset=utf-8',
  '.css': 'text/css; charset=utf-8',
  '.js': 'text/javascript; charset=utf-8',
};

const PAGE = `<!doctype html>
<meta name="viewport" content="width=device-width,initial-scale=1">
<link rel="stylesheet" href="/web/shell/tokens.css">
<link rel="stylesheet" href="/web/components/shelf/shelf.css">
<style>
  body { margin: 0; background: rgb(16, 16, 16); }
  #stage { position: relative; width: 360px; height: 520px; margin: 24px; border: 2px solid rgb(12, 34, 56); border-radius: 27px; overflow: clip; background: rgb(24, 24, 24); }
  #home { margin: 24px; width: 360px; height: 300px; position: relative; overflow: hidden; }
  .probe-panel { width: 180px; height: 100%; background: rgb(42, 58, 80); box-sizing: border-box; }
</style>
<div id="home"><span id="slot-before"></span><div id="persist-panel" class="probe-panel"></div><span id="slot-mark"></span><div id="persist-backdrop"></div></div>
<div id="stage"></div>`;

function startServer() {
  const server = createServer(async (request, response) => {
    const url = new URL(request.url, 'http://127.0.0.1');
    if (url.pathname === '/') {
      response.writeHead(200, { 'content-type': TYPES['.html'], 'cache-control': 'no-store' });
      response.end(PAGE);
      return;
    }
    try {
      if (!url.pathname.startsWith('/web/')) throw new Error('outside');
      const file = path.resolve(WEB, url.pathname.slice('/web/'.length));
      if (!file.startsWith(WEB + path.sep)) throw new Error('outside');
      const body = await readFile(file);
      response.writeHead(200, {
        'content-type': TYPES[path.extname(file)] || 'application/octet-stream',
        'cache-control': 'no-store',
      });
      response.end(body);
    } catch {
      response.writeHead(404, { 'content-type': 'text/plain; charset=utf-8' });
      response.end('missing');
    }
  });
  return new Promise((resolve) => {
    server.listen(0, '127.0.0.1', () => resolve({ server, origin: `http://127.0.0.1:${server.address().port}` }));
  });
}

async function openPage(browser, origin, options = {}) {
  const context = await browser.newContext({ viewport: { width: 800, height: 700 }, ...options });
  const page = await context.newPage();
  const errors = [];
  page.on('pageerror', (error) => errors.push(String(error)));
  page.setDefaultTimeout(8000);
  await page.goto(origin, { waitUntil: 'load' });
  await page.evaluate(async () => {
    const { createShelf } = await import('/web/components/shelf/shelf.js');
    window.__shelfRuns = [];
    document.addEventListener('transitionrun', (event) => {
      const panel = event.target.closest?.('.shelf');
      if (panel) window.__shelfRuns.push({ id: panel.id, property: event.propertyName });
      if (event.target.classList?.contains('shelf-backdrop')) {
        window.__shelfRuns.push({ id: event.target.id, property: event.propertyName });
      }
    }, true);
    window.__createShelf = (shelfOptions) => createShelf(shelfOptions);
  });
  return { context, page, errors };
}

test('shared shelf slides left and right inside a clipped card and removes ephemeral nodes after closing', async () => {
  const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
  const { server, origin } = await startServer();
  const browser = await chromium.launch({
    headless: true,
    executablePath: process.env.CHROMIUM_PATH,
    args: ['--no-sandbox'],
  });
  try {
    const { context, page, errors } = await openPage(browser, origin);
    for (const side of ['left', 'right']) {
      await page.evaluate((side) => {
        const panel = document.createElement('aside');
        panel.id = 'panel-' + side;
        panel.className = 'probe-panel';
        const backdrop = document.createElement('div');
        backdrop.id = 'backdrop-' + side;
        const shelf = window.__createShelf({ side, panel, backdrop });
        window.__shelf = shelf;
        window.__panel = panel;
        window.__backdrop = backdrop;
        shelf.open(document.getElementById('stage'));
      }, side);
      await page.waitForFunction((side) => {
        const runs = window.__shelfRuns;
        return runs.some((run) => run.id === 'panel-' + side && run.property === 'transform')
          && runs.some((run) => run.id === 'backdrop-' + side && run.property === 'opacity');
      }, side);
      await page.waitForFunction(() => getComputedStyle(window.__panel).transform === 'none');
      const opened = await page.evaluate(() => {
        const stage = document.getElementById('stage');
        const panel = window.__panel;
        const backdrop = window.__backdrop;
        const stageStyle = getComputedStyle(stage);
        const panelStyle = getComputedStyle(panel);
        const backdropStyle = getComputedStyle(backdrop);
        const stageBox = stage.getBoundingClientRect();
        const panelBox = panel.getBoundingClientRect();
        const backdropBox = backdrop.getBoundingClientRect();
        const border = parseFloat(stageStyle.borderLeftWidth);
        return {
          panelInStage: panel.parentElement === stage,
          backdropInStage: backdrop.parentElement === stage,
          panelClasses: [...panel.classList],
          backdropClasses: [...backdrop.classList],
          panelSide: panel.dataset.shelfSide,
          stageOverflow: stageStyle.overflow,
          stageRadius: stageStyle.borderTopLeftRadius,
          stageBorder: stageStyle.borderTopWidth,
          panelPosition: panelStyle.position,
          panelTransition: panelStyle.transitionDuration,
          panelRadius: panelStyle.borderTopLeftRadius,
          panelBox: { left: panelBox.left, top: panelBox.top, right: panelBox.right, bottom: panelBox.bottom, width: panelBox.width },
          backdropBox: { left: backdropBox.left, top: backdropBox.top, right: backdropBox.right, bottom: backdropBox.bottom },
          inner: { left: stageBox.left + border, top: stageBox.top + border, right: stageBox.right - border, bottom: stageBox.bottom - border },
          backdropPosition: backdropStyle.position,
          backdropTransition: backdropStyle.transitionDuration,
          backdropOpacity: backdropStyle.opacity,
          isOpen: window.__shelf.isOpen(),
        };
      });
      const label = `${side} shelf`;
      assert.equal(opened.panelInStage, true, `${label} opens inside its container`);
      assert.equal(opened.backdropInStage, true, `${label} backdrop opens inside its container`);
      assert.ok(opened.panelClasses.includes('shelf') && opened.panelClasses.includes('is-contained') && opened.panelClasses.includes('is-open'), `${label} carries shared shelf classes ${JSON.stringify(opened.panelClasses)}`);
      assert.equal(opened.panelSide, side, `${label} records its side`);
      assert.ok(opened.backdropClasses.includes('shelf-backdrop') && opened.backdropClasses.includes('is-contained') && opened.backdropClasses.includes('is-open'), `${label} backdrop carries shared classes ${JSON.stringify(opened.backdropClasses)}`);
      assert.equal(opened.stageOverflow, 'clip', 'the container clips its shelf');
      assert.equal(opened.stageRadius, '27px', 'the container keeps its configured corners');
      assert.equal(opened.stageBorder, '2px', 'the container keeps its configured border');
      assert.equal(opened.panelPosition, 'absolute', `${label} is contained by the card`);
      assert.equal(opened.panelTransition, '0.25s', `${label} carries the slide transition`);
      assert.equal(opened.backdropTransition, '0.25s', 'the backdrop carries its fade transition');
      assert.equal(opened.panelRadius, '0px', `${label} draws no radius of its own`);
      assert.equal(opened.backdropPosition, 'absolute');
      assert.equal(opened.backdropOpacity, '1');
      assert.equal(opened.isOpen, true);
      if (side === 'left') {
        assert.ok(Math.abs(opened.panelBox.left - opened.inner.left) <= 1, `${label} rests on the card's left edge`);
      } else {
        assert.ok(Math.abs(opened.panelBox.right - opened.inner.right) <= 1, `${label} rests on the card's right edge`);
      }
      assert.ok(Math.abs(opened.panelBox.top - opened.inner.top) <= 1 && Math.abs(opened.panelBox.bottom - opened.inner.bottom) <= 1, `${label} spans the card height`);
      assert.ok(opened.panelBox.width <= opened.inner.right - opened.inner.left, `${label} stays inside the card width`);
      for (const edge of ['left', 'top', 'right', 'bottom']) {
        assert.ok(Math.abs(opened.backdropBox[edge] - opened.inner[edge]) <= 1, `backdrop covers the card (${edge})`);
      }

      const closeStart = await page.evaluate(() => {
        window.__afterCount = 0;
        const start = window.__shelfRuns.length;
        window.__shelf.close({ after: () => { window.__afterCount += 1; } });
        return start;
      });
      await page.waitForFunction(() => window.__afterCount === 1);
      const closed = await page.evaluate((start) => ({
        events: window.__shelfRuns.slice(start),
        panelConnected: window.__panel.isConnected,
        backdropConnected: window.__backdrop.isConnected,
        isOpen: window.__shelf.isOpen(),
      }), closeStart);
      assert.equal(closed.events.some((run) => run.id === 'panel-' + side && run.property === 'transform'), true, `${label} slides out over its transition`);
      assert.equal(closed.events.some((run) => run.id === 'backdrop-' + side && run.property === 'opacity'), true, 'the backdrop fades out');
      assert.equal(closed.panelConnected, false, `${label} is removed after closing`);
      assert.equal(closed.backdropConnected, false, 'the backdrop is removed after closing');
      assert.equal(closed.isOpen, false);
    }
    assert.deepEqual(errors, []);
    await context.close();
  } finally {
    await browser.close();
    await new Promise((resolve) => server.close(resolve));
  }
});

test('a bottom shelf rises inside the card, springs back from a short drag and closes from a long one', async () => {
  const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
  const { server, origin } = await startServer();
  const browser = await chromium.launch({
    headless: true,
    executablePath: process.env.CHROMIUM_PATH,
    args: ['--no-sandbox'],
  });
  try {
    const { context, page, errors } = await openPage(browser, origin);
    const openSheet = () => page.evaluate(() => {
      const panel = document.createElement('section');
      panel.id = 'panel-bottom';
      panel.style.cssText = 'height: 240px; background: rgb(42, 58, 80);';
      const grip = document.createElement('div');
      grip.id = 'grip-bottom';
      grip.style.cssText = 'height: 28px;';
      panel.append(grip);
      const backdrop = document.createElement('div');
      backdrop.id = 'backdrop-bottom';
      window.__dragClosed = 0;
      const shelf = window.__createShelf({ side: 'bottom', panel, backdrop, grip, onDragClose: () => { window.__dragClosed += 1; shelf.close(); } });
      window.__shelf = shelf;
      window.__panel = panel;
      shelf.open(document.getElementById('stage'));
    });
    await openSheet();
    await page.waitForFunction(() => getComputedStyle(window.__panel).transform === 'none');
    const opened = await page.evaluate(() => {
      const stage = document.getElementById('stage');
      const border = parseFloat(getComputedStyle(stage).borderLeftWidth);
      const stageBox = stage.getBoundingClientRect();
      const box = window.__panel.getBoundingClientRect();
      return {
        side: window.__panel.dataset.shelfSide,
        bottomGap: Math.abs(box.bottom - (stageBox.bottom - border)),
        width: box.width,
        inner: stageBox.width - 2 * border,
        duration: getComputedStyle(window.__panel).transitionDuration,
        border: getComputedStyle(window.__panel).borderTopWidth,
        corner: getComputedStyle(window.__panel).borderTopLeftRadius,
      };
    });
    assert.equal(opened.side, 'bottom');
    assert.deepEqual([opened.border, opened.corner], ['0px', '20px'], 'its own look has no border and a round top');
    assert.ok(opened.bottomGap <= 1, 'the sheet rests on the card\'s lower edge');
    assert.ok(Math.abs(opened.width - opened.inner) <= 1, 'the sheet spans the card\'s width');
    assert.equal(opened.duration, '0.25s', 'the sheet rises at the shared motion');

    const grip = await page.locator('#grip-bottom').boundingBox();
    const x = grip.x + grip.width / 2;
    const y = grip.y + grip.height / 2;
    // A short, slow drag springs back.
    await page.mouse.move(x, y);
    await page.mouse.down();
    for (let step = 1; step <= 6; step += 1) { await page.mouse.move(x, y + step * 6); await page.waitForTimeout(40); }
    await page.mouse.up();
    await page.waitForTimeout(500);
    const sprung = await page.evaluate(() => ({ open: window.__shelf.isOpen(), transform: window.__panel.style.transform, closed: window.__dragClosed }));
    assert.deepEqual(sprung, { open: true, transform: '', closed: 0 }, 'a short drag leaves the sheet open');

    // A long drag closes it through onDragClose and removes it.
    await page.mouse.move(x, y);
    await page.mouse.down();
    for (let step = 1; step <= 10; step += 1) { await page.mouse.move(x, y + step * 16); await page.waitForTimeout(16); }
    await page.mouse.up();
    await page.waitForFunction(() => !window.__panel.isConnected);
    const closed = await page.evaluate(() => ({ open: window.__shelf.isOpen(), closed: window.__dragClosed, backdrop: !!document.getElementById('backdrop-bottom') }));
    assert.deepEqual(closed, { open: false, closed: 1, backdrop: false }, 'a long drag closes the sheet');
    assert.deepEqual(errors, []);
    await context.close();
  } finally {
    await browser.close();
    await new Promise((resolve) => server.close(resolve));
  }
});

test('shared shelf returns a persistent panel and backdrop to their home slots', async () => {
  const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
  const { server, origin } = await startServer();
  const browser = await chromium.launch({
    headless: true,
    executablePath: process.env.CHROMIUM_PATH,
    args: ['--no-sandbox'],
  });
  try {
    const { context, page, errors } = await openPage(browser, origin);
    const before = await page.evaluate(() => {
      const panel = document.getElementById('persist-panel');
      const backdrop = document.getElementById('persist-backdrop');
      const home = {
        panel: { parent: panel.parentNode, next: panel.nextSibling },
        backdrop: { parent: backdrop.parentNode, next: backdrop.nextSibling },
      };
      window.__homeShelf = window.__createShelf({ side: 'left', panel, backdrop, home });
      return {
        panelClass: panel.classList.contains('shelf'),
        backdropClass: backdrop.classList.contains('shelf-backdrop'),
        parent: panel.parentElement.id,
        next: panel.nextElementSibling.id,
      };
    });
    assert.deepEqual(before, { panelClass: false, backdropClass: false, parent: 'home', next: 'slot-mark' }, 'a persistent shelf stays in its resting layout until opened');

    await page.evaluate(() => {
      window.__homeShelf.open(document.getElementById('stage'));
    });
    await page.waitForFunction(() => {
      const panel = document.getElementById('persist-panel');
      const stage = document.getElementById('stage');
      if (panel.parentElement !== stage) return false;
      const stageBox = stage.getBoundingClientRect();
      const panelBox = panel.getBoundingClientRect();
      const border = parseFloat(getComputedStyle(stage).borderLeftWidth);
      return Math.abs(panelBox.left - (stageBox.left + border)) <= 1;
    });
    const opened = await page.evaluate(() => {
      const panel = document.getElementById('persist-panel');
      const backdrop = document.getElementById('persist-backdrop');
      return {
        panelClass: panel.classList.contains('shelf'),
        side: panel.dataset.shelfSide,
        contained: panel.classList.contains('is-contained'),
        backdropClass: backdrop.classList.contains('shelf-backdrop'),
        backdropContained: backdrop.classList.contains('is-contained'),
        panelParent: panel.parentElement.id,
        backdropParent: backdrop.parentElement.id,
      };
    });
    assert.deepEqual(opened, {
      panelClass: true,
      side: 'left',
      contained: true,
      backdropClass: true,
      backdropContained: true,
      panelParent: 'stage',
      backdropParent: 'stage',
    }, 'opening moves the persistent shelf and backdrop into the container');

    const closeStart = await page.evaluate(() => {
      window.__homeAfter = 0;
      const start = window.__shelfRuns.length;
      window.__homeShelf.close({ after: () => { window.__homeAfter += 1; } });
      return start;
    });
    await page.waitForFunction(() => window.__homeAfter === 1);
    const after = await page.evaluate((start) => {
      const panel = document.getElementById('persist-panel');
      const backdrop = document.getElementById('persist-backdrop');
      return {
        events: window.__shelfRuns.slice(start),
        panelParent: panel.parentElement.id,
        backdropParent: backdrop.parentElement.id,
        panelNext: panel.nextElementSibling?.id,
        panelClass: panel.classList.contains('shelf'),
        backdropClass: backdrop.classList.contains('shelf-backdrop'),
        panelContained: panel.classList.contains('is-contained'),
        backdropContained: backdrop.classList.contains('is-contained'),
        sideAttr: panel.hasAttribute('data-shelf-side'),
        isOpen: window.__homeShelf.isOpen(),
      };
    }, closeStart);
    assert.equal(after.events.some((run) => run.id === 'persist-panel' && run.property === 'transform'), true, 'the persistent shelf slides out');
    assert.equal(after.panelParent, 'home', 'the panel returns to its home');
    assert.equal(after.backdropParent, 'home', 'the backdrop returns to its home');
    assert.equal(after.panelNext, 'slot-mark', 'the panel returns before the same sibling');
    assert.equal(after.panelClass, false, 'the shelf class is removed after closing');
    assert.equal(after.backdropClass, false, 'the backdrop class is removed after closing');
    assert.equal(after.panelContained, false);
    assert.equal(after.backdropContained, false);
    assert.equal(after.sideAttr, false);
    assert.equal(after.isOpen, false);
    assert.deepEqual(errors, []);
    await context.close();
  } finally {
    await browser.close();
    await new Promise((resolve) => server.close(resolve));
  }
});

test('shared shelf is immediate under reduced motion and rejects unsupported sides', async () => {
  const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
  const { server, origin } = await startServer();
  const browser = await chromium.launch({
    headless: true,
    executablePath: process.env.CHROMIUM_PATH,
    args: ['--no-sandbox'],
  });
  try {
    const { context, page, errors } = await openPage(browser, origin);
    await page.emulateMedia({ reducedMotion: 'reduce' });
    const result = await page.evaluate(() => {
      const panel = document.createElement('aside');
      panel.id = 'reduced-panel';
      panel.className = 'probe-panel';
      const backdrop = document.createElement('div');
      backdrop.id = 'reduced-backdrop';
      let error = null;
      try {
        window.__createShelf({ side: 'top', panel: document.createElement('div') });
      } catch (caught) {
        error = caught.message;
      }
      const shelf = window.__createShelf({ side: 'right', panel, backdrop });
      shelf.open(document.getElementById('stage'));
      const duration = getComputedStyle(panel).transitionDuration;
      const backdropDuration = getComputedStyle(backdrop).transitionDuration;
      let afterCount = 0;
      shelf.close({ after: () => { afterCount += 1; } });
      return {
        error,
        duration,
        backdropDuration,
        afterCount,
        panelConnected: panel.isConnected,
        backdropConnected: backdrop.isConnected,
        isOpen: shelf.isOpen(),
      };
    });
    assert.match(result.error ?? '', /not supported yet/, 'only implemented sides are accepted');
    assert.equal(result.duration, '0s', 'reduced motion turns off the slide');
    assert.equal(result.backdropDuration, '0s', 'reduced motion turns off the backdrop fade');
    assert.equal(result.afterCount, 1, 'the close completes immediately');
    assert.equal(result.panelConnected, false);
    assert.equal(result.backdropConnected, false);
    assert.equal(result.isOpen, false);
    assert.deepEqual(errors, []);
    await context.close();
  } finally {
    await browser.close();
    await new Promise((resolve) => server.close(resolve));
  }
});
