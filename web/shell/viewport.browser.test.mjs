// The shell's viewport tracker (web/shell/viewport.js): --app-height follows the visual viewport, the
// phone's soft keyboard sets body.kb-open while an editor holds focus, and a keyboard closed from the
// OS blurs the composer and stays dismissed until the user engages an editor again. Browser chrome,
// zoom, rotation and desktop resizing never count as a dismissal. Ported from the old shell-layout
// keyboard checks and the composer-layout dismissal tests, which ran against the old script.

import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const WEB = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const PAGE = `<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1,interactive-widget=resizes-content">
<style>body{margin:0}#app{height:var(--app-height,100vh)}textarea{font-size:16px}</style>
<div id="app"><textarea class="composer-input" id="composer" aria-label="Message"></textarea><button id="other">Other</button></div>`;

const server = createServer(async (request, response) => {
  const url = new URL(request.url, 'http://127.0.0.1');
  if (url.pathname === '/') {
    response.writeHead(200, { 'content-type': 'text/html' });
    return response.end(PAGE);
  }
  try {
    const file = path.resolve(WEB, '..', '.' + url.pathname);
    if (!file.startsWith(WEB + path.sep)) throw Error('outside');
    response.writeHead(200, { 'content-type': 'text/javascript' });
    response.end(await readFile(file));
  } catch {
    response.writeHead(404);
    response.end('missing');
  }
});
await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
const browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
test.after(async () => { await browser.close(); await new Promise((resolve) => server.close(resolve)); });

/** A phone page whose visual viewport height and zoom the test controls, with the tracker installed. */
async function phone(t, { width = 390, height = 844 } = {}) {
  const context = await browser.newContext({ viewport: { width, height }, isMobile: width <= 800, hasTouch: true });
  t.after(() => context.close());
  const page = await context.newPage();
  page.setDefaultTimeout(6000);
  const errors = [];
  page.on('pageerror', (error) => errors.push(error.message));
  await page.goto(`http://127.0.0.1:${server.address().port}/`);
  await page.evaluate(async () => {
    window.vh = window.innerHeight;
    window.scale = 1;
    Object.defineProperty(window.visualViewport, 'height', { configurable: true, get: () => window.vh });
    Object.defineProperty(window.visualViewport, 'scale', { configurable: true, get: () => window.scale });
    const { installViewport } = await import('/web/shell/viewport.js');
    installViewport();
    window.resizeTo = (value) => { window.vh = value; window.visualViewport.dispatchEvent(new Event('resize')); };
  });
  return { page, errors };
}
const settle = (page) => page.evaluate(() => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))));
const kb = (page) => page.evaluate(() => document.body.classList.contains('kb-open'));
const focused = (page) => page.evaluate(() => document.activeElement === document.getElementById('composer'));
const appHeight = (page) => page.evaluate(() => document.documentElement.style.getPropertyValue('--app-height'));

test('the app height follows the visual viewport and returns when the keyboard closes', async (t) => {
  const { page, errors } = await phone(t);
  assert.equal(await appHeight(page), '844px');
  await page.evaluate(() => document.getElementById('composer').focus());
  await page.evaluate(() => resizeTo(500));
  await settle(page);
  assert.equal(await appHeight(page), '500px');
  assert.equal(await page.locator('#app').evaluate((node) => node.getBoundingClientRect().height), 500);
  assert.equal(await kb(page), true, 'a shrunken viewport with a focused editor is the keyboard');
  await page.evaluate(() => resizeTo(844));
  await settle(page);
  assert.equal(await appHeight(page), '844px');
  assert.equal(await page.locator('#app').evaluate((node) => node.getBoundingClientRect().height), 844);
  assert.deepEqual(errors, []);
});

test('a shrunken viewport without a focused editor is not a keyboard', async (t) => {
  const { page } = await phone(t);
  await page.evaluate(() => resizeTo(500));
  await settle(page);
  assert.equal(await kb(page), false);
});

test('closing the keyboard from the OS blurs the composer and keeps it dismissed until the user taps it', async (t) => {
  const { page } = await phone(t);
  await page.evaluate(() => document.getElementById('composer').focus());
  await page.evaluate(() => resizeTo(500));
  assert.equal(await kb(page), true);
  await page.evaluate(() => resizeTo(844));
  await settle(page);
  assert.equal(await focused(page), false, 'the composer is blurred when the keyboard goes away');
  assert.equal(await kb(page), false);
  // Programmatic focus plus a jittering viewport does not reopen it.
  await page.evaluate(() => {
    document.getElementById('composer').focus();
    resizeTo(500);
    document.dispatchEvent(new FocusEvent('focusin', { bubbles: true }));
  });
  assert.equal(await kb(page), false, 'dismissal survives programmatic focus');
  await page.locator('#composer').tap();
  assert.equal(await kb(page), true, 'a real tap on the editor re-engages it');
});

test('browser chrome, zoom, rotation and desktop resizing do not dismiss the composer', async (t) => {
  const { page } = await phone(t);
  await page.locator('#composer').focus();
  await page.evaluate(() => resizeTo(780));
  assert.equal(await focused(page), true, 'browser chrome shrinking the viewport');
  await page.evaluate(() => resizeTo(844));
  assert.equal(await focused(page), true, 'and growing it back');
  await page.evaluate(() => resizeTo(500));
  assert.equal(await kb(page), true);
  await page.evaluate(() => { window.scale = 1.5; window.vh = 330; visualViewport.dispatchEvent(new Event('resize')); });
  assert.equal(await focused(page), true, 'pinch zoom while the keyboard is open');
  await page.setViewportSize({ width: 740, height: 390 });
  await page.evaluate(() => resizeTo(390));
  await page.evaluate(() => { window.scale = 1; visualViewport.dispatchEvent(new Event('resize')); });
  assert.equal(await focused(page), true, 'rotation and the end of the zoom');
  await page.setViewportSize({ width: 1200, height: 844 });
  await page.evaluate(() => resizeTo(844));
  await page.evaluate(() => resizeTo(500));
  assert.equal(await focused(page), true, 'a desktop-width window never dismisses');
  assert.equal(await kb(page), false, 'and never counts as a phone keyboard');
});

test('a non-editor focus never raises the keyboard flag', async (t) => {
  const { page } = await phone(t);
  await page.locator('#other').focus();
  await page.evaluate(() => resizeTo(500));
  assert.equal(await kb(page), false);
});
