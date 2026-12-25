// The landing page moves one whole view for each press of Down or Up, and on a computer every
// section below the demos fills the screen exactly, with nothing left to scroll after Pricing.
import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const WEB = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const TYPES = { '.html': 'text/html', '.js': 'text/javascript', '.css': 'text/css', '.svg': 'image/svg+xml' };
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const server = createServer(async (request, response) => {
  const { pathname } = new URL(request.url, 'http://127.0.0.1');
  try {
    const file = path.resolve(WEB, '..', '.' + ({ '/': '/web/landing/landing.html', '/app': '/web/index.html' }[pathname] || pathname));
    if (!file.startsWith(WEB + path.sep)) throw Error('outside');
    const body = await readFile(file);
    response.writeHead(200, { 'content-type': TYPES[path.extname(file)] || 'application/octet-stream' });
    response.end(body);
  } catch { response.writeHead(404); response.end(); }
});
await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
const browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
test.after(async () => { await browser.close(); await new Promise((resolve) => server.close(resolve)); });

const VIEWS = ['street',
  ...['Musician', 'Restaurant', 'Vet clinic', 'Tutoring', 'Local shop', 'Hair salon', 'Admin'].flatMap((name) => [name, `${name}, minimized`]),
  'More demos', 'safety', 'setup', 'faq', 'pricing'];

async function open(width, height) {
  const page = await browser.newPage({ viewport: { width, height } });
  await page.goto(`http://127.0.0.1:${server.address().port}/`);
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

async function walk(page, key, views) {
  for (const view of views) {
    await page.keyboard.press(key);
    await page.waitForFunction((name) => {
      const same = window.lastY === scrollY && window.viewNow() === name;
      window.lastY = scrollY;
      window.stillFor = same ? (window.stillFor || 0) + 1 : 0;
      return window.stillFor > 2 && !document.getAnimations().some((animation) => animation.effect?.target?.matches?.('body > section'));
    }, view, { timeout: 15000, polling: 60 }).catch(async () => {
      assert.equal(await page.evaluate(() => window.viewNow()), view, `${key} should show ${view}`);
      assert.fail(`${key}: ${view} never came to rest`);
    });
  }
}

const [WIDTH, HEIGHT] = (process.env.LANDING_SIZE || '1440x900').split('x').map(Number);
test('Down and Up move one whole view at a time through the page', { timeout: 150000 }, async () => {
  const page = await open(WIDTH, HEIGHT);
  await walk(page, 'ArrowDown', VIEWS.slice(1));
  await walk(page, 'ArrowUp', VIEWS.slice(-9, -1).reverse());
  await page.close();
});

test('A demo stands square on with its chat open and with it minimized', { timeout: 60000 }, async () => {
  const page = await open(1440, 900);
  for (const view of VIEWS.slice(1, 5)) {
    await walk(page, 'ArrowDown', [view]);
    // The wheel eases into place for a moment after the page has stopped.
    await page.waitForTimeout(900);
    const turn = await page.evaluate(() => [...document.querySelectorAll('.slide')].find((slide) => !slide.inert).style.transform);
    assert.match(turn, /^translate3d\(0px, 0px, 0px\) rotate\(0deg\)/, `${view} is not turned`);
  }
  await page.close();
});

test('The app is fetched ahead in the background, without running it', { timeout: 40000 }, async () => {
  const page = await browser.newPage(), asked = [], failed = [];
  page.on('response', (response) => {
    const { pathname } = new URL(response.url());
    asked.push(pathname);
    if (!response.ok()) failed.push(pathname);
  });
  await page.goto(`http://127.0.0.1:${server.address().port}/`);
  assert.ok(!asked.includes('/app'), 'the landing page comes first');
  // A visitor about to press the button does not wait for the pause.
  await page.hover('.nav a[href="/app"]');
  for (let count = -1; count !== asked.length || !asked.includes('/web/chat/chat.js');) {
    count = asked.length;
    await page.waitForTimeout(700);
  }
  for (const path of ['/web/shell/shell.js', '/web/shell/shell.css', '/web/chat/session/session.js', '/web/pages/sessions/js/sessions-page.js']) {
    assert.ok(asked.includes(path), `${path} is fetched`);
  }
  assert.equal(asked.filter((path) => path === '/web/shell/shell.js').length, 1, 'each file once');
  assert.deepEqual(asked.filter((path) => path.startsWith('/api/')), [], 'the app does not run');
  assert.deepEqual(failed.filter((path) => path.startsWith('/web/')), [], 'every named file exists');
  await page.close();
});

test('A visitor who saves data is not sent the app until they ask', { timeout: 30000 }, async () => {
  const page = await browser.newPage(), asked = [];
  page.on('request', (request) => asked.push(new URL(request.url()).pathname));
  await page.addInitScript(() => Object.defineProperty(navigator, 'connection', { value: { saveData: true, effectiveType: '4g' } }));
  await page.goto(`http://127.0.0.1:${server.address().port}/`);
  await page.waitForTimeout(4500);
  assert.ok(!asked.includes('/app'));
  await page.close();
});

test('The keys keep their own job in a text box and on a slider', { timeout: 30000 }, async () => {
  const page = await open(1440, 900);
  await page.evaluate(() => document.querySelector('#pricing').scrollIntoView({ behavior: 'instant' }));
  const slider = page.locator('#conv');
  await slider.focus();
  const before = await page.evaluate(() => [scrollY, +document.querySelector('#conv').value]);
  await page.keyboard.press('ArrowUp');
  const after = await page.evaluate(() => [scrollY, +document.querySelector('#conv').value]);
  assert.deepEqual(after, [before[0], before[1] + 1]);
  await page.locator('#fq-ask input').fill('is it safe');
  const at = await page.evaluate(() => scrollY);
  await page.keyboard.press('ArrowDown');
  await page.waitForTimeout(300);
  assert.equal(await page.evaluate(() => scrollY), at);
  await page.close();
});

for (const [width, height] of [[1366, 768], [1920, 1080], [2560, 1440]]) {
  test(`Each section fills a ${width}x${height} screen exactly`, { timeout: 30000 }, async () => {
    const page = await open(width, height);
    for (const id of ['safety', 'setup', 'faq', 'pricing']) {
      const fit = await page.evaluate(async (name) => {
        const section = document.getElementById(name), header = document.querySelector('.nav').offsetHeight;
        scrollTo({ top: section.getBoundingClientRect().top + scrollY - header, behavior: 'instant' });
        await new Promise((resolve) => setTimeout(resolve, 150));
        const parts = [...section.querySelector('.wrap').children].map((part) => part.getBoundingClientRect().bottom);
        const handle = document.querySelector('#rail .th').getBoundingClientRect();
        return { view: window.viewNow(), line: document.querySelector('#rail').getBoundingClientRect().bottom - handle.top - handle.height / 2, whole: Math.max(...parts) <= innerHeight,
          left: document.documentElement.scrollHeight - innerHeight - Math.round(scrollY) };
      }, id);
      assert.equal(fit.view, id, 'no other section shows');
      assert.ok(fit.whole, `${id} shows whole`);
      if (id !== 'pricing') continue;
      assert.ok(fit.left <= 1, `nothing to scroll after Pricing, found ${fit.left}px`);
      assert.ok(Math.abs(fit.line) <= 1, `the scroll rail ends at Pricing, found ${fit.line}px of line below the handle`);
    }
    await page.close();
  });
}
