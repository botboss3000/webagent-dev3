// Browser fixture: the review status under a message changes while the chat is open, and a message
// whose review failed can be sent again as a new message, once per press.
import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..', '..');
const TYPES = { '.html': 'text/html; charset=utf-8', '.css': 'text/css', '.js': 'text/javascript; charset=utf-8', '.json': 'application/json' };

// The composer has no progress slot, as in a layout that places no progress control.
const PAGE = `<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<link rel="stylesheet" href="/web/shell/tokens.css"><link rel="stylesheet" href="/web/chat/chat.css"><link rel="stylesheet" href="/web/chat/composer-above.css">
<style>html,body{margin:0;height:100%}#surface{position:relative;height:100%;display:flex;flex-direction:column}#chat-messages{flex:1;min-height:0}</style>
<script src="/web/vendor/marked.min.js"></script><script src="/web/vendor/purify.min.js"></script>
<body><div id="surface"><div id="chat-messages" class="chat-messages"><div id="chat-messages-inner" class="chat-messages-inner"></div></div><div id="composer"><textarea class="composer-input"></textarea>
<button type="button" class="composer-btn-send">Send</button></div></div>
<script type="module">
import { connectSession } from '/web/chat/session/session.js';
import { mountMessages } from '/web/chat/messages/messages.js';
const surface = document.querySelector('#surface');
const transcript = await mountMessages(surface.querySelector('#chat-messages'));
window.sent = []; window.polls = 0; window.review = 'pending_review'; window.rows = [];
const access = { can_send: true, can_control: true, can_manage_queue: true };
const rows = () => window.rows.map((row, i) => ({ ...row, admission: { status: i === window.rows.length - 1 ? window.review : 'review_error', error: null, notice: i === window.rows.length - 1 ? window.notice : undefined }, not_reviewed: i === window.rows.length - 1 && window.letThrough ? true : undefined }));
const request = async (url, method = 'GET', body) => {
  if (url === '/auth/me') return { user_id: 'member' };
  if (method === 'POST' && url === '/sessions/s1/messages') {
    window.sent.push(body); window.review = 'pending_review';
    window.rows.push({ id: 'user:' + window.rows.length, seq: window.rows.length + 1, role: 'user', content: body.text });
    window.stream.onmessage({ data: JSON.stringify(rows().at(-1)) });
    return { run_id: null };
  }
  if (method === 'GET' && url.startsWith('/sessions/s1')) { window.polls += 1; return { session: { id: 's1' }, messages: rows(), runs: [], last_seq: window.rows.length, access }; }
  return {};
};
const transport = { request, me: { user_id: 'member' }, connect: false, welcome: { text: 'Welcome in.', starters: [] },
  createStream: () => (window.stream = { addEventListener() {}, removeEventListener() {}, close() {} }) };
window.open1 = () => connectSession(surface, 'agent-a', { id: 's1', agent_id: 'agent-a' }, transport);
window.ready = true;
</script>`;

async function withPage(width, run) {
  const server = createServer(async (request, response) => {
    const url = new URL(request.url, 'http://127.0.0.1');
    if (url.pathname === '/') { response.writeHead(200, { 'content-type': TYPES['.html'] }); return response.end(PAGE); }
    try {
      const file = path.join(ROOT, path.normalize(url.pathname));
      if (!file.startsWith(ROOT + path.sep + 'web' + path.sep)) throw new Error('outside');
      const bytes = await readFile(file);
      response.writeHead(200, { 'content-type': TYPES[path.extname(file)] || 'application/octet-stream' });
      response.end(bytes);
    } catch { response.writeHead(404, { 'content-type': 'application/json' }); response.end('{}'); }
  });
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  let browser = null;
  try {
    const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
    browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
    const page = await (await browser.newContext({ viewport: { width, height: 844 } })).newPage();
    page.setDefaultTimeout(8000);
    const errors = [];
    page.on('pageerror', (error) => errors.push(error.message));
    await page.goto(`http://127.0.0.1:${server.address().port}/`);
    await page.waitForFunction(() => window.ready === true, null, { timeout: 20000 });
    await run(page);
    assert.deepEqual(errors, []);
  } finally {
    await browser?.close();
    await new Promise((resolve) => server.close(resolve));
  }
}

for (const width of [390, 1280]) {
  test(`a review's outcome appears without reopening the chat, and a failed one can be tried again (${width}px)`, async () => {
    await withPage(width, async (page) => {
      await page.evaluate(() => window.open1());
      await page.fill('.composer-input', 'the blue one please');
      await page.click('.composer-btn-send');
      const status = page.locator('#chat-messages-inner .message-admission-status').last();
      await status.waitFor();
      assert.equal(await status.innerText(), 'Checking your message…');
      await page.evaluate(() => { window.review = 'review_error'; });
      const again = page.locator('#chat-messages-inner').getByRole('button', { name: 'Try again' });
      await again.waitFor();
      const box = await again.boundingBox();
      assert.ok(box.height >= 32 && box.x >= 0 && box.x + box.width <= width, `reachable: ${JSON.stringify(box)}`);
      await page.fill('.composer-input', 'a draft');
      await again.dblclick();
      await page.waitForFunction(() => window.sent.length === 2);
      const sent = await page.evaluate(() => window.sent);
      assert.deepEqual(sent.map((item) => item.text), ['the blue one please', 'the blue one please']);
      assert.notEqual(sent[0].client_message_id, sent[1].client_message_id, 'a new message, not the old result');
      assert.equal(await page.inputValue('.composer-input'), 'a draft');
      assert.equal(await again.isVisible().catch(() => false), false, 'the older message offers no button');
      // Accepted: the line goes, and the chat stops reading for a verdict.
      await page.evaluate(() => { window.review = 'acceptable'; });
      await page.waitForFunction(() => !document.querySelector('#chat-messages-inner > :last-child .message-admission-status'));
    });
  });
}

test("a refused message shows the owner's words, else the standard text", async () => {
  await withPage(390, async (page) => {
    await page.evaluate(() => window.open1());
    for (const [notice, shown] of [['Ask us about <b>clothes</b>.', /^Ask us about <b>clothes<\/b>\.$/], [undefined, /^Not sent: this is outside/]]) {
      await page.fill('.composer-input', 'a poem please');
      await page.click('.composer-btn-send');
      const last = page.locator('#chat-messages-inner .bubble-row-user').last().locator('.message-admission-status');
      await last.waitFor();
      await page.evaluate((text) => { window.notice = text; window.review = 'unacceptable'; }, notice);
      await page.waitForFunction(() => [...document.querySelectorAll('#chat-messages-inner .message-admission-status')].at(-1).classList.contains('is-blocked'));
      assert.match(await last.innerText(), shown);
      assert.equal(await last.getByRole('button').count(), 0, 'refused, not failed');
    }
  });
});

for (const width of [390, 1280]) {
  test(`a message let through without a review says so, whole, under a folded text (${width}px)`, async () => {
    await withPage(width, async (page) => {
      await page.evaluate(() => window.open1());
      await page.fill('.composer-input', 'a long question about shirts '.repeat(40));
      await page.click('.composer-btn-send');
      await page.locator('#chat-messages-inner .message-admission-status').last().waitFor();
      assert.equal(await page.locator('.message-not-reviewed').count(), 0);
      await page.evaluate(() => { window.letThrough = true; window.review = 'acceptable'; });
      const mark = page.locator('#chat-messages-inner .message-not-reviewed');
      await mark.waitFor();
      assert.equal(await mark.innerText(), 'Not reviewed: no review model answered');
      assert.equal(await mark.evaluate((node) => Boolean(node.closest('.bubble-clamp-text'))), false, 'outside the folded text');
      const box = await mark.boundingBox();
      assert.ok(box.height > 0 && box.x >= 0 && box.x + box.width <= width, JSON.stringify(box));
      if (process.env.SHOT) await page.locator('.bubble-row-user').last().screenshot({ path: `${process.env.SHOT}mark${width}.png` });
    });
  });
}
