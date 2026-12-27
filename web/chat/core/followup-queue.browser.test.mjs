// A queued message its review stopped shows the notice a message sent directly shows.
import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const WEB = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const PAGE = `<!doctype html><meta name="viewport" content="width=device-width"><link rel="stylesheet" href="/web/chat/messages/messages.css">
<div id="list"><div class="bubble-row-user" data-public-id="own">Write a poem</div><div class="bubble-row-user" data-public-id="plain">A song</div><div class="bubble-row-user" data-public-id="failed">Sizes?</div></div>
<script type="module">
import { mountFollowupQueue } from '/web/chat/core/followup-queue.js';
window.sent = [];
const queue = mountFollowupQueue({ root: document.querySelector('#list'), client: {}, getSession: () => 's', guard: (run) => run, note() {}, keyId: () => 'k', forgetKey() {}, onSnapshot() {}, resend: async (text) => { window.sent.push(text); } });
const entry = (id, more) => ({ id, message_id: id, revision: 1, status: 'rejected', attachments: [], ...more });
queue.update({ queue_state: { revision: 1 }, queue: [
  entry('own', { review_status: 'unacceptable', review_notice: 'We only talk about clothes.' }),
  entry('plain', { review_status: 'unacceptable' }),
  entry('failed', { review_status: 'review_error', content: 'Sizes?' }),
] });
window.ready = true;
</script>`;

test('a message refused in the queue shows the refusal notice', async () => {
  const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
  const server = createServer(async (request, response) => {
    const { pathname } = new URL(request.url, 'http://127.0.0.1');
    if (pathname === '/') { response.setHeader('content-type', 'text/html'); response.end(PAGE); return; }
    try {
      response.setHeader('content-type', pathname.endsWith('.css') ? 'text/css' : 'text/javascript');
      response.end(await readFile(path.join(WEB, pathname.replace(/^\/web\//, ''))));
    } catch { response.writeHead(404).end(); }
  });
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  const browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
  try {
    for (const width of [390, 1280]) {
      const page = await browser.newPage({ viewport: { width, height: 700 } });
      page.setDefaultTimeout(8000);
      await page.goto(`http://127.0.0.1:${server.address().port}/`);
      await page.waitForFunction(() => window.ready);
      const shown = (id) => page.locator(`[data-public-id="${id}"] .message-admission-status.is-blocked`);
      assert.equal(await shown('own').textContent(), 'We only talk about clothes.');
      assert.match(await shown('plain').textContent(), /^Not sent: this is outside the topics/);
      assert.match(await shown('failed').textContent(), /could not be completed/);
      assert.equal(await page.getByText('Not sent — rejected').first().isVisible(), false, 'the plain line is gone');
      const box = await shown('own').boundingBox();
      assert.ok(box.x >= 0 && box.x + box.width <= width, JSON.stringify(box));
      await page.getByRole('button', { name: 'Try again' }).click();
      assert.deepEqual(await page.evaluate(() => window.sent), ['Sizes?']);
      await page.close();
    }
  } finally {
    await browser.close();
    server.close();
  }
});
