// Browser fixture (#431): a staff member who joined a shared chat replies as the operator.
import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..', '..');
const TYPES = { '.html': 'text/html; charset=utf-8', '.css': 'text/css', '.js': 'text/javascript; charset=utf-8', '.mjs': 'text/javascript; charset=utf-8', '.json': 'application/json' };

// A bare chat surface opened by a staff member who joined a shared chat (access.operator_reply).
const PAGE = `<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<script src="/web/vendor/marked.min.js"></script><script src="/web/vendor/purify.min.js"></script>
<body><div id="surface"><div id="chat-messages"></div><div id="composer"><textarea class="composer-input"></textarea>
<div class="composer-progress-slot"></div><button type="button" class="composer-btn-send">Send</button></div></div>
<script type="module">
import { connectSession } from '/web/chat/session/session.js';
const surface = document.querySelector('#surface');
const transcript = surface.querySelector('#chat-messages');
for (const name of ['showTranscript', 'showStatus', 'addMessage', 'setRepeatSimilarity']) transcript[name] = () => {};
window.calls = [];
const access = { can_send: true, can_control: false, can_manage_queue: false, observer: true, operator_reply: true };
const request = async (url, method = 'GET', body) => {
  calls.push({ url, method, body });
  if (url === '/auth/me') return { user_id: 'staff' };
  if (method === 'GET' && url.startsWith('/sessions/s1')) return { session: { id: 's1' }, messages: [], runs: [], last_seq: 0, access };
  if (method === 'POST' && url.includes('/attachments')) return { id: 'att1' };
  if (method === 'POST' && url === '/sessions/s1/operator-replies') { window.replied = true; return { run_id: null, operator_reply: true }; }
  return {};
};
const transport = { request, me: { user_id: 'staff' }, connect: false, createStream: () => ({ addEventListener() {}, removeEventListener() {}, close() {} }) };
window.open1 = async () => { await connectSession(surface, 'agent-a', { id: 's1', agent_id: 'agent-a' }, transport); };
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
    page.setDefaultTimeout(6000);
    const errors = [];
    page.on('pageerror', (error) => errors.push(error.message));
    // Console errors (such as stub 404s) are only reported when the page fails to load.
    const logged = [];
    page.on('console', (message) => { if (message.type() === 'error') logged.push(message.text()); });
    // The page's module imports the whole session stack; allow it time under a loaded test run.
    const load = async () => {
      await page.goto(`http://127.0.0.1:${server.address().port}/`);
      await page.waitForFunction(() => window.ready === true, null, { timeout: 20000 }).catch((error) => { throw new Error(error.message + ' page errors: ' + JSON.stringify([...errors, ...logged])); });
    };
    await load();
    await run(page, load, errors);
  } finally {
    await browser?.close();
    await new Promise((resolve) => server.close(resolve));
  }
}


// Clicks Send at its measured point and proves Send is the element there.
async function clickSend(page) {
  const point = await page.locator('#composer .composer-btn-send').evaluate((button) => {
    button.scrollIntoView({ block: 'center' });
    const rect = button.getBoundingClientRect();
    return { x: rect.x + rect.width / 2, y: rect.y + rect.height / 2 };
  });
  assert.equal(await page.evaluate(({ x, y }) => document.elementFromPoint(x, y)?.closest('.composer-btn-send') !== null, point), true, 'Send is under the click point');
  await page.mouse.click(point.x, point.y);
}

const operatorPosts = (page) => page.evaluate(() => calls.filter((c) => c.method === 'POST' && c.url.endsWith('/operator-replies')).map((c) => c.body));

for (const width of [390, 1280]) {
  test(`a staff reply is plain text through operator-replies (#431, ${width}px)`, async () => {
    await withPage(width, async (page, load, errors) => {
      await page.evaluate(() => window.open1());
      await page.waitForFunction(() => calls.some((c) => c.method === 'GET' && c.url.startsWith('/sessions/s1')));
      // (a) /compact is a plain reply; the compact route is never called.
      await page.fill('#composer .composer-input', '/compact now');
      await clickSend(page);
      await page.waitForFunction(() => window.replied === true);
      // (c) No run starts, so the Sending label goes at once.
      await page.waitForFunction(() => !document.querySelector('#surface').innerText.includes('Sending'), null, { timeout: 2000 });
      // (b) Website context stays out of the staff reply.
      await page.evaluate(() => { document.querySelector('#surface').elementContext = 'secret page context'; });
      await page.fill('#composer .composer-input', 'hello visitor');
      await clickSend(page);
      await page.waitForFunction(() => calls.filter((c) => c.url.endsWith('/operator-replies')).length === 2);
      const posts = await operatorPosts(page);
      assert.deepEqual(posts.map((p) => p.text), ['/compact now', 'hello visitor']);
      for (const p of posts) assert.deepEqual(Object.keys(p).sort(), ['client_message_id', 'text']);
      const urls = await page.evaluate(() => calls.map((c) => c.method + ' ' + c.url));
      assert.equal(urls.some((u) => u.endsWith('/sessions/s1/compact')), false, `no compact call: ${urls.join(', ')}`);
      assert.equal(urls.some((u) => u.startsWith('POST') && u.endsWith('/messages')), false, 'no ordinary message (no run)');
      assert.deepEqual(errors, []);
    });
  });
}

for (const width of [390, 1280]) {
  test(`a staff reply with a file is refused at once, keeping the text (#431, ${width}px)`, async () => {
    await withPage(width, async (page, load, errors) => {
      await page.evaluate(() => window.open1());
      await page.waitForFunction(() => calls.some((c) => c.method === 'GET' && c.url.startsWith('/sessions/s1')));
      await page.evaluate(() => document.querySelector('#surface').dispatchEvent(new CustomEvent('chat:attach-files', { detail: { files: [new File(['x'], 'a.txt', { type: 'text/plain' })] } })));
      await page.fill('#composer .composer-input', 'with a file');
      await clickSend(page);
      await page.waitForFunction(() => document.querySelector('#surface').innerText.includes('Operator replies support text only'), null, { timeout: 1000 });
      assert.equal(await page.locator('#composer .composer-input').inputValue(), 'with a file', 'the text stays');
      assert.equal(await page.evaluate(() => document.querySelector('#surface').innerText.includes('retrying')), false, 'no retry');
      assert.deepEqual(await operatorPosts(page), [], 'nothing was posted');
      assert.deepEqual(errors, []);
    });
  });
}
