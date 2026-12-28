// The Chat options Browser row (browser.js) at phone and desktop width: a long agent reason wraps
// inside the list, a pick sends the choice, and choosing Own with no linked browser shows how to
// install the extension instead of using the server browser.

import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const root = path.resolve(new URL('../../../..', import.meta.url).pathname);
const TYPES = { '.css': 'text/css; charset=utf-8', '.js': 'text/javascript; charset=utf-8', '.svg': 'image/svg+xml' };
const server = http.createServer(async (req, res) => {
  try {
    const url = new URL(req.url, 'http://localhost');
    if (url.pathname === '/') {
      res.setHeader('content-type', 'text/html');
      res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1"><link rel="stylesheet" href="/web/shell/tokens.css"><link rel="stylesheet" href="/web/shell/shell.css"><link rel="stylesheet" href="/web/chat/chat.css"><link rel="stylesheet" href="/web/chat/controls/chat-options/chat-options.css"><body style="margin:0;height:100vh"></body>');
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
const REASON = 'The site needs your own sign-in. '.repeat(10).slice(0, 300);
let browser;
try {
  browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
  for (const [name, viewport, profile] of [['phone', { width: 390, height: 844 }, 'mobile'], ['desktop', { width: 1280, height: 800 }, 'desktop']]) {
    const page = await browser.newPage({ viewport, reducedMotion: 'reduce' });
    page.setDefaultTimeout(6000);
    await page.goto('http://127.0.0.1:' + server.address().port + '/');
    await page.evaluate(async ({ profile, reason }) => {
      const { openOptionsPanel } = await import('/web/chat/controls/chat-options/panel.js');
      const { panelItem } = await import('/web/chat/controls/browser/browser.js');
      document.body.innerHTML = `<div class="chat-surface" data-chat-mount data-session="s1" data-profile="${profile}" style="position:relative;height:100%"><div id="composer" style="position:absolute;bottom:8px;left:8px"><button id="open">Chat options</button></div></div>`;
      window.sent = [];
      const surface = document.querySelector('.chat-surface');
      surface.chatClient = {
        controls: async () => ({ browser: { browser: 'server', chosen_by: 'agent', reason } }),
        browser: async (id, body) => { window.sent.push([id, body]); return body; },
        browserDevices: async () => ({ devices: [] }),
      };
      await openOptionsPanel({ anchor: document.querySelector('#open'), label: 'Chat options',
        build: async (context) => [await panelItem(context)].filter(Boolean) });
    }, { profile, reason: REASON });
    await page.waitForTimeout(400);
    const row = page.locator('.chat-options-row', { hasText: 'Browser' });
    assert.match(await row.innerText(), /Server browser \(agent\)/);
    await row.click();
    await page.waitForTimeout(1200);
    const geometry = await page.evaluate(() => {
      const note = [...document.querySelectorAll('.option-note')].find((n) => n.textContent.includes('sign-in'));
      const list = note.closest('.chat-options-list').getBoundingClientRect();
      const r = note.getBoundingClientRect();
      const body = document.querySelector('.chat-options-sheet-body');
      // On the phone sheet the whole list is reachable: nothing is cut off below a scroll.
      const reachable = !body || body.scrollHeight - body.clientHeight <= 0 || getComputedStyle(body).overflowY !== 'hidden';
      return { inside: r.right <= list.right + 0.5 && r.left >= list.left - 0.5, overflow: document.documentElement.scrollWidth > innerWidth, reachable };
    });
    assert.deepEqual(geometry, { inside: true, overflow: false, reachable: true }, name + ': the long reason wraps inside the list');
    await page.screenshot({ path: process.env.SHOTS ? `${process.env.SHOTS}/browser-row-${name}.png` : undefined });
    await page.locator('[data-choice="own"]').click();
    await page.waitForTimeout(400);
    assert.deepEqual(await page.evaluate(() => window.sent), [['s1', { browser: 'own' }]]);
    const note = page.locator('.chat-options-note');
    assert.match(await note.innerText(), /not linked yet/);
    assert.equal(await note.locator('a').getAttribute('href'), '/web/browser-extension/install.html');
    await page.screenshot({ path: process.env.SHOTS ? `${process.env.SHOTS}/browser-own-${name}.png` : undefined });
    await page.close();
  }
  // A device list that cannot be read says nothing about the browser: the panel just goes back.
  {
    const page = await browser.newPage({ viewport: { width: 1280, height: 800 }, reducedMotion: 'reduce' });
    await page.goto('http://127.0.0.1:' + server.address().port + '/');
    await page.evaluate(async () => {
      const { openOptionsPanel } = await import('/web/chat/controls/chat-options/panel.js');
      const { panelItem } = await import('/web/chat/controls/browser/browser.js');
      document.body.innerHTML = '<div class="chat-surface" data-chat-mount data-session="s1" data-profile="desktop" style="position:relative;height:100%"><div style="position:absolute;bottom:8px;left:8px"><button id="open">Chat options</button></div></div>';
      document.querySelector('.chat-surface').chatClient = {
        controls: async () => ({ browser: { browser: 'unknown', chosen_by: null } }),
        browser: async (id, body) => body,
        browserDevices: async () => { throw new Error('unavailable'); },
      };
      await openOptionsPanel({ anchor: document.querySelector('#open'), label: 'Chat options',
        build: async (context) => [await panelItem(context)].filter(Boolean) });
    });
    await page.waitForTimeout(400);
    await page.locator('.chat-options-row', { hasText: 'Browser' }).click();
    await page.waitForTimeout(400);
    await page.locator('[data-choice="own"]').click();
    await page.waitForTimeout(600);
    assert.equal(await page.locator('.chat-options-note').count(), 0, 'no claim about an unread list');
    await page.close();
  }
  console.log('chat options browser row: ok');
} finally {
  await browser?.close();
  server.close();
}
