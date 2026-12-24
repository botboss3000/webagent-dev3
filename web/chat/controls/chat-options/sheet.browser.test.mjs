// The phone's Chat options sheet (panel.js): a view opened in place gets its full height and the
// sheet comes to rest, also when the content grows after it is shown; Back pressed while a view is
// still sliding in leaves only the rows. While the sheet is open the floating chat launcher hides.

import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const root = path.resolve(new URL('../../../..', import.meta.url).pathname);
const TYPES = { '.css': 'text/css; charset=utf-8', '.js': 'text/javascript; charset=utf-8' };
const server = http.createServer(async (req, res) => {
  try {
    const url = new URL(req.url, 'http://localhost');
    if (url.pathname === '/') {
      res.setHeader('content-type', 'text/html');
      res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1"><link rel="stylesheet" href="/web/shell/tokens.css"><link rel="stylesheet" href="/web/shell/shell.css"><link rel="stylesheet" href="/web/chat/widget/window.css"><link rel="stylesheet" href="/web/components/shelf/shelf.css"><link rel="stylesheet" href="/web/chat/chat.css"><link rel="stylesheet" href="/web/chat/panels/panels.css"><body style="margin:0;height:100vh"></body>');
      return;
    }
    const file = path.resolve(root, '.' + url.pathname);
    if (!file.startsWith(root + '/web/')) throw Error('outside');
    res.setHeader('content-type', TYPES[path.extname(file)] || 'application/octet-stream');
    res.end(await fs.readFile(file));
  } catch {
    res.statusCode = 404;
    res.end('missing');
  }
});
await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
let browser;
try {
  browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
  const page = await browser.newPage({ viewport: { width: 390, height: 844 } });
  page.setDefaultTimeout(6000);
  await page.goto('http://127.0.0.1:' + server.address().port + '/');
  await page.evaluate(async () => {
    const { openOptionsPanel, optionRow } = await import('/web/chat/controls/chat-options/panel.js');
    document.body.innerHTML = '<div class="chat-surface" data-chat-mount data-session="main" data-profile="mobile" style="position:relative;height:100%"><div id="composer" style="position:absolute;bottom:8px;left:8px"><button id="open">Chat options</button></div></div>';
    window.view = Object.assign(document.createElement('div'), { id: 'view' });
    window.view.style.height = '300px';
    document.body.append(Object.assign(document.createElement('div'), { className: 'wa-chat-launcher', textContent: 'Launcher' }));
    window.panel = await openOptionsPanel({
      anchor: document.querySelector('#open'), label: 'Chat options',
      build: async (context) => { window.context = context; return [optionRow({ label: 'Actions', onClick: () => context.push('Actions', window.view) })]; },
    });
  });
  await page.waitForTimeout(500);
  const launcher = () => page.locator('.wa-chat-launcher').evaluate((node) => getComputedStyle(node).visibility);
  assert.equal(await launcher(), 'hidden', 'the launcher does not cover the open sheet');
  // How much of the view the sheet cuts off, and how many glides still run on it.
  const rest = () => page.evaluate(() => {
    const sheet = document.querySelector('.chat-options-sheet');
    const body = sheet.querySelector('.chat-options-sheet-body');
    return { cut: body.scrollHeight - body.clientHeight, view: window.view.offsetHeight, glides: sheet.getAnimations().length };
  });
  await page.locator('.chat-options-row').click();
  await page.waitForTimeout(900);
  assert.deepEqual(await rest(), { cut: 0, view: 300, glides: 0 }, 'the opened view is whole and the sheet rests');
  await page.evaluate(() => { window.view.style.height = '420px'; });
  await page.waitForTimeout(900);
  assert.deepEqual(await rest(), { cut: 0, view: 420, glides: 0 }, 'content that grows later is whole too');
  await page.evaluate(() => window.context.back());
  await page.waitForTimeout(600);
  await page.evaluate(async () => {
    window.context.push('Actions', window.view);
    await new Promise((resolve) => setTimeout(resolve, 80));
    await window.context.back();
  });
  await page.waitForTimeout(900);
  assert.equal(await page.locator('.chat-options-view').count(), 1, 'Back during the slide leaves only the rows');
  assert.equal(await page.locator('.chat-options-row').count(), 1);
  await page.evaluate(() => window.panel.close());
  await page.locator('.chat-options-sheet').waitFor({ state: 'detached' });
  assert.equal(await launcher(), 'visible', 'the launcher returns once the sheet is closed');
  await page.evaluate(() => document.body.insertAdjacentHTML('beforeend', '<div role="dialog" aria-modal="true"></div>'));
  assert.equal(await launcher(), 'hidden', 'an open page dialog hides it too');
  console.log('chat options sheet: ok');
} finally {
  await browser?.close();
  server.close();
}
