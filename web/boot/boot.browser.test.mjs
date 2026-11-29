// The boot curtain (web/boot/boot.js + boot.css): a black scene covers the page until the shell reports
// ready, then lifts (at once under reduced motion) and announces readiness exactly once. Ported from the
// old boot test; the web script differs on purpose: its ten-second safety net always lifts the curtain,
// and a script error or an unhandled rejection reveals the page.

import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const HERE = path.dirname(fileURLToPath(import.meta.url));
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const PAGE = `<!doctype html><link rel="stylesheet" href="/boot.css"><body class="is-booting">
<div id="boot-curtain" role="status" aria-label="Loading"><canvas class="boot-grid"></canvas></div>
<div id="app"><h1>App shell</h1></div><script src="/boot.js"></script>`;

const server = createServer(async (request, response) => {
  const url = new URL(request.url, 'http://127.0.0.1');
  const files = { '/boot.js': ['boot.js', 'text/javascript'], '/boot.css': ['boot.css', 'text/css'] };
  if (url.pathname === '/') {
    response.writeHead(200, { 'content-type': 'text/html' });
    return response.end(PAGE);
  }
  const entry = files[url.pathname];
  if (!entry) { response.writeHead(404); return response.end(); }
  response.writeHead(200, { 'content-type': entry[1] });
  response.end(await readFile(path.join(HERE, entry[0])));
});
await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
const browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
test.after(async () => { await browser.close(); await new Promise((resolve) => server.close(resolve)); });

async function open(t, reducedMotion, { fastTimer = false } = {}) {
  const page = await browser.newPage({ reducedMotion });
  t.after(() => page.close());
  page.setDefaultTimeout(5000);
  const errors = [];
  page.on('pageerror', (error) => errors.push(error.message));
  if (fastTimer) {
    await page.addInitScript(() => {
      const timeout = window.setTimeout.bind(window);
      window.setTimeout = (fn, ms, ...args) => timeout(fn, ms === 10000 ? 50 : ms, ...args);
    });
  }
  await page.addInitScript(() => {
    window.readyEvents = 0;
    window.addEventListener('webagent-app-ready', () => { window.readyEvents++; });
  });
  await page.goto(`http://127.0.0.1:${server.address().port}/`);
  return { page, errors };
}
const curtain = (page) => page.locator('#boot-curtain');

for (const reducedMotion of ['no-preference', 'reduce']) {
  test(`shell ready lifts the curtain, then readiness is announced once (${reducedMotion})`, async (t) => {
    const { page, errors } = await open(t, reducedMotion);
    assert.equal(await curtain(page).isVisible(), true);
    assert.equal(await page.evaluate(() => document.body.classList.contains('is-booting')), true);
    // The app's theme applying mid-boot must not recolour the black scene.
    assert.equal(await page.evaluate(() => { document.body.classList.add('light-mode'); return getComputedStyle(document.getElementById('boot-curtain')).backgroundColor; }), 'rgb(0, 0, 0)');
    await page.evaluate(() => window.__boot.shellReady());
    assert.equal(await page.evaluate(() => document.body.classList.contains('is-booting')), false, 'the app is released under the curtain');
    if (reducedMotion === 'reduce') assert.equal(await curtain(page).count(), 0, 'reduced motion removes it at once');
    else assert.equal(await page.locator('#boot-curtain.is-lifting').count(), 1, 'the curtain fades over the app');
    await curtain(page).waitFor({ state: 'detached', timeout: 2500 });
    assert.equal(await page.evaluate(() => window.readyEvents), 0, 'lifting the curtain is not readiness');
    assert.equal(await page.evaluate(() => window.__boot.revealed), false);
    await page.evaluate(() => { window.__boot.appReady(); window.__boot.appReady(); window.__boot.reveal(); });
    assert.equal(await page.evaluate(() => window.readyEvents), 1);
    assert.equal(await page.evaluate(() => window.__boot.revealed), true);
    assert.deepEqual(errors, []);
  });
}

test('the ten-second safety net lifts a curtain the shell never lifted', async (t) => {
  const { page } = await open(t, 'reduce', { fastTimer: true });
  await curtain(page).waitFor({ state: 'detached' });
  assert.equal(await page.evaluate(() => document.body.classList.contains('is-booting')), false);
});

test('a splash defers readiness until it reports ready', async (t) => {
  const { page } = await open(t, 'reduce');
  await page.evaluate(() => { window.__boot.splashWillShow(); window.__boot.appReady(); });
  assert.equal(await page.evaluate(() => window.readyEvents), 0, 'appReady waits for the splash');
  await page.evaluate(() => window.__boot.splashReady());
  assert.equal(await page.evaluate(() => window.readyEvents), 1);
  assert.equal(await curtain(page).count(), 0);
});

test('a script error reveals the page instead of leaving it black', async (t) => {
  const { page } = await open(t, 'reduce');
  await page.evaluate(() => window.dispatchEvent(new ErrorEvent('error', { message: 'boom' })));
  assert.equal(await curtain(page).count(), 0);
  assert.equal(await page.evaluate(() => window.__boot.revealed), true);
});
