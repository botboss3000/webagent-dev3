// Browser fixture (#604): a refused send says why above the message box, keeps saying it past the next
// status read, and gives the text back. A chat that could not be created says why too.
import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..', '..');
const TYPES = { '.html': 'text/html; charset=utf-8', '.css': 'text/css', '.js': 'text/javascript; charset=utf-8', '.json': 'application/json' };
const REASON = "This agent can't reply right now. Contact the administrator.";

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
window.refuse = true; window.sent = []; window.polls = 0; window.ids = []; window.lost = false;
const access = { can_send: true, can_control: true, can_manage_queue: true };
const refusal = () => { throw Object.assign(Error(${JSON.stringify(REASON)}), { status: 409 }); };
const request = async (url, method = 'GET', body) => {
  if (url === '/auth/me') return { user_id: 'member' };
  if (method === 'POST' && url === '/sessions/s1/messages') { if (window.lost) { ids.push(body.client_message_id); throw Error('The app is unreachable.'); } if (window.refuse) refusal(); ids.push(body.client_message_id); sent.push(body.text); return { run_id: 'r1' }; }
  if (method === 'GET' && url.startsWith('/sessions/s1')) { window.polls += 1; return { session: { id: 's1' }, messages: [], runs: [], last_seq: 0, access }; }
  return {};
};
const transport = { request, me: { user_id: 'member' }, connect: false, welcome: { text: 'Welcome in.', starters: [] },
  createStream: () => ({ addEventListener() {}, removeEventListener() {}, close() {} }) };
window.open1 = () => connectSession(surface, 'agent-a', { id: 's1', agent_id: 'agent-a' }, transport);
// No open chat: the page's own requests go to /api/v3, answered by the fixture server below.
surface.attachChat = async () => {};
window.openNew = async () => { window.leave = await connectSession(surface, 'agent-a', null, { welcome: transport.welcome, me: transport.me }); };
window.openOther = () => { window.leave(); surface.dataset.session = 's2'; transcript.showTranscript([{ id: 'm1', seq: 1, role: 'user', content: 'other chat' }]); };
window.ready = true;
</script>`;

async function withPage(width, run) {
  let answer = () => {};
  const held = new Promise((resolve) => { answer = resolve; });
  const server = createServer(async (request, response) => {
    const url = new URL(request.url, 'http://127.0.0.1');
    if (url.pathname === '/') { response.writeHead(200, { 'content-type': TYPES['.html'] }); return response.end(PAGE); }
    if (url.pathname.endsWith('/access-summary')) {
      await held;
      response.writeHead(409, { 'content-type': 'application/json' });
      return response.end(JSON.stringify({ error: REASON }));
    }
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
    await run(page, answer);
    assert.deepEqual(errors, []);
  } finally {
    await browser?.close();
    await new Promise((resolve) => server.close(resolve));
  }
}

for (const width of [390, 1280]) {
  test(`a refused send says why until the next send (#604, ${width}px)`, async () => {
    await withPage(width, async (page) => {
      await page.evaluate(() => window.open1());
      await page.fill('.composer-input', 'hello there');
      await page.click('.composer-btn-send');
      const card = page.getByRole('alert');
      await card.waitFor();
      // The status read one second after a note used to wipe the reason.
      const polls = await page.evaluate(() => window.polls);
      await page.waitForFunction((before) => window.polls > before, polls);
      assert.match(await card.innerText(), /Message not sent/);
      assert.ok((await card.innerText()).includes(REASON));
      assert.equal(await page.inputValue('.composer-input'), 'hello there', 'the text is back in the box');
      const box = await card.boundingBox();
      assert.ok(box.x >= 0 && box.x + box.width <= width && box.y >= 0 && box.y + box.height <= 844, `on screen: ${JSON.stringify(box)}`);
      await page.evaluate(() => { window.refuse = false; });
      await card.getByRole('button', { name: 'Retry' }).click();
      await page.waitForFunction(() => window.sent.length === 1);
      assert.deepEqual(await page.evaluate(() => window.sent), ['hello there']);
      assert.equal(await card.count(), 0, 'the reason leaves with the next send');
    });
  });
}

test('a chat that could not start says why under the welcome (#604)', async () => {
  await withPage(390, async (page, answer) => {
    await page.evaluate(() => window.openNew());
    await page.fill('.composer-input', 'hello there');
    await page.click('.composer-btn-send');
    answer();
    await page.getByText(REASON).waitFor();
    assert.equal(await page.locator('.chat-welcome').isVisible(), true, 'the welcome stays');
    assert.equal(await page.inputValue('.composer-input'), 'hello there');
  });
});

test('a new chat refused after another chat was opened leaves that chat alone', async () => {
  await withPage(390, async (page, answer) => {
    await page.evaluate(() => window.openNew());
    await page.fill('.composer-input', 'hello there');
    await page.click('.composer-btn-send');
    await page.evaluate(() => window.openOther());
    const refused = page.waitForResponse((response) => response.url().endsWith('/access-summary'));
    answer();
    await refused;
    await page.waitForTimeout(100);
    assert.equal(await page.getByText('other chat').count(), 1);
    assert.equal(await page.getByText(REASON).count(), 0);
  });
});

test('Retry after no answer came sends the same message id, so nothing is posted twice', async () => {
  await withPage(390, async (page) => {
    await page.evaluate(() => { window.refuse = false; window.lost = true; return window.open1(); });
    // The four automatic retries wait 15 s in all: run the page's timers a hundred times faster.
    await page.evaluate(() => { const later = window.setTimeout; window.setTimeout = (run, ms, ...rest) => later(run, ms / 100, ...rest); });
    await page.fill('.composer-input', 'hello there');
    await page.click('.composer-btn-send');
    const card = page.getByRole('alert');
    await card.waitFor();
    assert.equal(await page.evaluate(() => window.ids.length), 5);
    await page.evaluate(() => { window.lost = false; });
    await card.getByRole('button', { name: 'Retry' }).click();
    await page.waitForFunction(() => window.sent.length === 1);
    assert.equal(new Set(await page.evaluate(() => window.ids)).size, 1);
    // The next message is a new one, even with the same words.
    await page.fill('.composer-input', 'hello there');
    await page.click('.composer-btn-send');
    await page.waitForFunction(() => window.sent.length === 2);
    assert.equal(new Set(await page.evaluate(() => window.ids)).size, 2);
  });
});
