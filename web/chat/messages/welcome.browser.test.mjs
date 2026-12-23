// Browser fixture: the owner's welcome is plain text with links off. It mounts the real
// welcome.js in Chromium with markup, a Markdown link, a bare address and a script-looking
// starter; none may become an element, and every word stays visible as text.

import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const WEB = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
const PAGE = `<!doctype html><meta charset="utf-8"><body><div id="chat-messages"></div>
<script type="module">
import { mountWelcome } from '/web/chat/messages/welcome.js';
window.mountWelcome = mountWelcome;
window.ready = true;
</script>`;

test('welcome text and starters stay plain text with no links', async () => {
  const server = createServer(async (request, response) => {
    const url = new URL(request.url, 'http://127.0.0.1');
    if (url.pathname === '/') { response.writeHead(200, { 'content-type': 'text/html; charset=utf-8' }); return response.end(PAGE); }
    try {
      const file = path.join(WEB, '..', path.normalize(url.pathname));
      if (!file.startsWith(WEB)) throw new Error('outside');
      const body = await readFile(file);
      response.writeHead(200, { 'content-type': file.endsWith('.js') ? 'text/javascript; charset=utf-8' : 'text/css' });
      response.end(body);
    } catch { response.writeHead(404); response.end(''); }
  });
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
  const browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
  try {
    const page = await browser.newPage();
    await page.goto(`http://127.0.0.1:${server.address().port}/`);
    await page.waitForFunction(() => window.ready === true);
    const text = 'Hi <b>there</b> <a href="https://evil.example">click</a> [docs](https://evil.example) https://evil.example';
    const result = await page.evaluate((text) => {
      window.__pwned = 0;
      const host = document.querySelector('#chat-messages');
      window.mountWelcome(host, { text, starters: ['<img src=x onerror="window.__pwned=1">Prices?'] }, 'app', { chips: true });
      const card = host.querySelector('.chat-welcome');
      return {
        anchors: card.querySelectorAll('a').length,
        bold: card.querySelectorAll('b').length,
        images: card.querySelectorAll('img').length,
        text: card.textContent,
      };
    }, text);
    await page.waitForTimeout(150);
    assert.equal(result.anchors, 0);
    assert.equal(result.bold, 0);
    assert.equal(result.images, 0);
    assert.equal(await page.evaluate(() => window.__pwned), 0);
    for (const literal of ['<b>there</b>', '<a href="https://evil.example">click</a>', '[docs](https://evil.example)', 'https://evil.example', '<img src=x']) {
      assert.ok(result.text.includes(literal), literal);
    }
  } finally {
    await browser.close();
    await new Promise((resolve) => server.close(resolve));
  }
});
