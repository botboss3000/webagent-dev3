// A message's files in the chat (attachments-row.js): what people send and what the agent makes.
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';

const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const root = new URL('../../../', import.meta.url);
const server = createServer(async (request, response) => {
  if (request.url === '/') { response.setHeader('content-type', 'text/html'); response.end('<!doctype html><body></body>'); return; }
  try { const file = await readFile(new URL('.' + request.url.split('?')[0], root)); response.setHeader('content-type', 'text/javascript'); response.end(file); } catch { response.statusCode = 404; response.end(); }
});
await new Promise((done) => { server.listen(0, '127.0.0.1', done); });
const browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
try {
  const page = await browser.newPage();
  await page.goto('http://127.0.0.1:' + server.address().port);
  const shown = await page.evaluate(async () => {
    const { appendAttachments } = await import('/web/chat/messages/attachments-row.js');
    const file = (id, name) => ({ id, name, media_type: 'image/png' });
    appendAttachments(document.body, [
      file('11111111-2222-4333-8444-555555555555', 'sent.png'), file('8934114cd5f8246d27cd2e9b3dae2557', 'made.png'),
      file('../../../etc', 'path.png'), file('8934114c', 'short.png'), { name: 'none.png' },
    ], 'chat');
    return [...document.querySelectorAll('.chat-attachments a')].map((link) => [link.querySelector('img')?.alt, new URL(link.href).pathname]);
  });
  assert.deepEqual(shown, [
    ['sent.png', '/api/v3/sessions/chat/attachments/11111111-2222-4333-8444-555555555555/content'],
    ['made.png', '/api/v3/sessions/chat/attachments/8934114cd5f8246d27cd2e9b3dae2557/content'],
  ]);
  console.log('ok: files of a message');
} finally {
  await browser.close();
  server.close();
}
