// What the landing page's browser tests share: a server for the page's own files, a browser, and open().
// The tests are in several files, so each stays well inside the release's 240 s for one file.
import test from 'node:test';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import { ANSWERS } from '../components/plan-cards/plan-fixture.mjs';

export const WEB = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const TYPES = { '.html': 'text/html', '.js': 'text/javascript', '.css': 'text/css', '.svg': 'image/svg+xml' };
let plansDown = false;
/** Makes the public plans fail (true) or answer again (false). */
export const setPlansDown = (down) => { plansDown = down; };
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
export const server = createServer(async (request, response) => {
  const { pathname } = new URL(request.url, 'http://127.0.0.1');
  if (ANSWERS[pathname] && !(plansDown && pathname === '/api/v3/plans')) { response.writeHead(200, { 'content-type': 'application/json' }); response.end(JSON.stringify(ANSWERS[pathname])); return; }
  try {
    const file = path.resolve(WEB, '..', '.' + ({ '/': '/web/landing/landing.html', '/app': '/web/index.html' }[pathname] || pathname));
    if (!file.startsWith(WEB + path.sep)) throw Error('outside');
    const body = await readFile(file);
    response.writeHead(200, { 'content-type': TYPES[path.extname(file)] || 'application/octet-stream' });
    response.end(body);
  } catch { response.writeHead(404); response.end(); }
});
await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
export const browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
test.after(async () => { await browser.close(); await new Promise((resolve) => server.close(resolve)); });

export async function open(width, height, context) {
  const page = context ? await context.newPage() : await browser.newPage({ viewport: { width, height } });
  page.failed = [];
  page.on('pageerror', (error) => page.failed.push(String(error)));
  await page.goto(`http://127.0.0.1:${server.address().port}/`);
  await page.waitForSelector('#plans .plan-card, #plans a');
  // Names what fills the screen; two names joined by + mean that two views show at once.
  await page.evaluate(() => {
    window.viewNow = () => {
      const header = document.querySelector('.nav').offsetHeight;
      const names = [...document.querySelectorAll('body > section')].filter((section) => {
        const box = section.getBoundingClientRect();
        return box.bottom > header + 2 && box.top < innerHeight - 2;
      }).map((section) => section.id || 'street');
      if (names.join() !== 'demos') return names.join('+');
      return [...document.querySelectorAll('.slide:not(.xtra):not(.gone)')]
        .filter((slide) => !slide.inert)
        .map((slide) => slide.dataset.name + (slide.querySelector('.sl.min') ? ', minimized' : '')).join('+');
    };
  });
  return page;
}

// A real finger: the browser makes the pointer events, and sends pointercancel only when it scrolls by itself.
export async function phone(width, height) {
  const context = await browser.newContext({ viewport: { width, height }, hasTouch: true, isMobile: true }), page = await open(width, height, context);
  const wire = await context.newCDPSession(page);
  page.drag = async (x, y, far, steps = 8, pause = 16) => {
    await wire.send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [{ x, y }] });
    for (let i = 1; i <= steps; i += 1) {
      await wire.send('Input.dispatchTouchEvent', { type: 'touchMove', touchPoints: [{ x, y: y - (far * i) / steps }] });
      await page.waitForTimeout(pause);
    }
    await wire.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] });
  };
  page.zoom = (scale) => wire.send('Emulation.setPageScaleFactor', { pageScaleFactor: scale });
  page.done = () => context.close();
  return page;
}
