// Browser fixture (#603): in a new empty chat the welcome must be visible at the top. It mounts the
// real welcome.js inside the real transcript layout (chat.css + messages.css), scrolls to the end as
// the chat does, and checks the welcome's top edge is inside the message area at phone and desktop
// sizes, with a short and a long text. The inner keeps the top spacer and padding the live chat
// sets (transcript-anchor.js), which hid the welcome after the first fix. A chat with messages keeps its full-height transcript.

import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const WEB = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
const PAGE = `<!doctype html><meta charset="utf-8">
<link rel="stylesheet" href="/web/chat/chat.css"><link rel="stylesheet" href="/web/chat/messages/messages.css">
<style>html,body{margin:0;height:100%}#surface{position:relative;height:100%}</style>
<body><div id="surface"><div id="chat-messages" class="chat-messages" style="--chat-messages-pad-top:72px;--bubble-pad:12px"><div class="chat-messages-inner" style="--v3-anchor-top:561px;padding:72px 0 74px"></div></div></div>
<script type="module">
import { mountWelcome } from '/web/chat/messages/welcome.js';
window.mountWelcome = mountWelcome;
window.ready = true;
</script>`;

const LONG = 'Welcome! '.repeat(60).trim();

async function serve() {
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
  return server;
}

test('the welcome is visible at the top of a new empty chat at phone and desktop sizes', async () => {
  const server = await serve();
  const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
  const browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
  try {
    for (const [width, height] of [[390, 844], [1440, 900]]) {
      for (const text of ['Hello! Ask me anything.', LONG]) {
        const page = await browser.newPage({ viewport: { width, height } });
        await page.goto(`http://127.0.0.1:${server.address().port}/`);
        await page.waitForFunction(() => window.ready === true);
        const seen = await page.evaluate((text) => {
          const list = document.querySelector('#chat-messages');
          window.mountWelcome(list, { text, starters: ['What time is it?', 'Tell me a joke'] }, 'app', { chips: true });
          list.scrollTop = list.scrollHeight;
          const box = list.getBoundingClientRect();
          const card = list.querySelector('.chat-welcome').getBoundingClientRect();
          const starter = list.querySelector('.chat-welcome-starter').getBoundingClientRect();
          return { listTop: box.top, listBottom: box.bottom, top: card.top, starterBottom: starter.bottom };
        }, text);
        const where = `${width}x${height}, ${text.length} characters`;
        assert.ok(seen.top >= seen.listTop + 72, `${where}: welcome top ${seen.top} above the message area ${seen.listTop} plus the header room 72`);
        assert.ok(seen.starterBottom <= seen.listBottom, `${where}: a starter is below the message area`);
        await page.close();
      }
    }
    const page = await browser.newPage({ viewport: { width: 390, height: 844 } });
    await page.goto(`http://127.0.0.1:${server.address().port}/`);
    await page.waitForFunction(() => window.ready === true);
    const filled = await page.evaluate(() => {
      const list = document.querySelector('#chat-messages');
      window.mountWelcome(list, { text: 'Hi', starters: [] }, 'app', { chips: true });
      const row = document.createElement('div');
      row.dataset.publicId = 'm1';
      row.textContent = 'a message';
      list.querySelector('.chat-messages-inner').append(row);
      return { inner: list.querySelector('.chat-messages-inner').getBoundingClientRect().height, list: list.clientHeight };
    });
    assert.equal(filled.inner, filled.list, 'a chat with messages keeps its full-height transcript');
  } finally {
    await browser.close();
    server.close();
  }
});
