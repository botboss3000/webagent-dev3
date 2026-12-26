// Browser fixture: the chat of an outside agent, for its person. The real chat (mountChat) against
// a stand-in for the server, at phone and desktop width, in both themes:
//   - a direct chat says who reads the message; an unread one is marked until it is delivered;
//   - Stop goes to the server's whole-chat stop, never run by run; "Let NAME continue" ends it;
//   - the agent's name is text, also when it is markup, and nothing is wider than the page;
//   - a question of a direct call shows, although its run has no message, and calls stand by time;
//   - an ask chat has the card only, and an ordinary chat has none of this.
import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..', '..');
const TYPES = { '.html': 'text/html; charset=utf-8', '.css': 'text/css', '.js': 'text/javascript; charset=utf-8', '.json': 'application/json', '.svg': 'image/svg+xml' };
const row = { left: [], center: ['input'], right: ['stop', 'send'] };
// The settings files, reduced: the UI-test container mounts only the web tree.
const CONFIG = {
  'chat-shell': { surface: { style: 'plain' }, widths: { content_max_width: '800px', footer_max_width: '800px' } },
  'chat-header': { rows: [{ left: [], center: [], right: ['session-title'] }], controls: {} },
  'chat-footer': {
    surface: { style: 'plain', fill: 'page', ink: 'theme' },
    controls: { input: { placeholder: 'Send a message' } },
    idle: { rows: { 1: row } }, active: { rows: { 1: row } },
  },
  'chat-messages': { user: { surface: { style: 'plain', fill: 'tint', ink: 'auto' } }, agent: { surface: { style: 'plain', fill: null, ink: 'inherit' } }, kinds: {}, gutters: {} },
  'chat-sessions': { menu: { order: ['pin'] }, swipe: { order: ['pin'] } },
  'chat-scroll': {}, 'chat-session': { zoom: {} }, 'screen-wake': {},
};

const PAGE = `<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<link rel="stylesheet" href="/web/shell/tokens.css"><link rel="stylesheet" href="/web/chat/chat.css">
<link rel="stylesheet" href="/web/chat/header/header.css"><link rel="stylesheet" href="/web/chat/composer/composer.css">
<link rel="stylesheet" href="/web/chat/composer-above.css"><link rel="stylesheet" href="/web/components/control-box/control-box.css">
<script src="/web/vendor/marked.min.js"></script><script src="/web/vendor/purify.min.js"></script>
<body style="margin:0"><div id="chat-panel" style="height:100vh;display:flex;flex-direction:column"></div>
<script type="module">
import { mountChat } from '/web/chat/chat.js';
window.calls = [];
window.failContinue = false;
const access = { can_send: true, can_control: true, can_manage_queue: true };
// What the server holds, changed by the page's own requests.
window.server = null;
const snapshot = () => ({ session: server.session, messages: server.messages, runs: server.runs,
  last_seq: server.messages.length, history_revision: 0, access, components: server.components || [], queue: [], ...(server.outside ? { outside: server.outside } : {}) });
const request = async (url, method = 'GET', body) => {
  if (method !== 'GET') calls.push({ url, method, body });
  if (url === '/auth/me') return { user_id: 'u1' };
  if (method === 'POST' && url === '/sessions/s1/messages') {
    const row = { id: body.client_message_id, seq: server.messages.length + 1, role: 'user', content: body.text, created_at: 1766600000 };
    server.messages.push(row);
    stream.onmessage({ data: JSON.stringify(row) });
    server.outside.unread.push(body.client_message_id);
    return { run_id: null, delivered_to: 'outside_agent' };
  }
  if (method === 'POST' && url === '/sessions/s1/stop') {
    server.runs = server.runs.map((run) => ({ ...run, status: 'cancelled' }));
    server.outside.held = 'request-1';
    return { status: 'stopped' };
  }
  if (method === 'POST' && url === '/outside-agents/chats/s1/continue') {
    if (failContinue) { failContinue = false; throw Object.assign(Error('The server did not answer.'), { status: 503 }); }
    server.outside.held = null;
    return { state: 'completed' };
  }
  if (method === 'GET' && /^\\/sessions\\/s1(\\?|$)/.test(url)) return structuredClone(snapshot());
  return {};
};
const stream = { addEventListener() {}, removeEventListener() {}, close() {} };
const transport = { request, me: { user_id: 'u1' }, connect: false, welcome: null,
  createStream: () => stream };
const host = document.querySelector('#chat-panel');
window.openChat = async (state) => {
  window.server = state;
  await mountChat(host, innerWidth < 600 ? 'mobile' : 'desktop', 'fixture', transport);
  await host.attachChat({ id: 's1', agent_id: 'fixture', title: 'A chat' });
};
window.poll = () => host.chatControl.refresh();
window.ready = true;
</script>`;

const chat = (label, more = {}) => ({
  session: { id: 's1', agent_id: 'fixture', title: 'A chat', status: 'active', ...(label ? { outside_agent: label } : {}) },
  messages: [
    { id: 'm1', seq: 1, role: 'user', content: 'Use the blue one.', created_at: 1766600000 },
    { id: 'm2', seq: 2, role: 'user', content: 'And keep the old file.', created_at: 1766600100 },
  ],
  runs: [],
  ...(label ? { outside: { unread: [], held: null } } : {}),
  ...more,
});

async function withPage(width, light, run) {
  const server = createServer(async (request, response) => {
    const url = new URL(request.url, 'http://127.0.0.1');
    const json = (value) => { response.writeHead(200, { 'content-type': TYPES['.json'] }); response.end(JSON.stringify(value)); };
    if (url.pathname === '/favicon.ico') { response.writeHead(204); return response.end(); }
    if (url.pathname === '/') { response.writeHead(200, { 'content-type': TYPES['.html'] }); return response.end(PAGE); }
    if (url.pathname === '/config/web/styles.json') return json({ styles: {} });
    if (url.pathname === '/config/ui/vibrate.json') return json({ enabled: false, duration_ms: 0 });
    const named = url.pathname.match(/^\/config\/web\/chat\/([a-z-]+)\.json$/);
    if (named && CONFIG[named[1]]) return json(CONFIG[named[1]]);
    try {
      const file = path.join(ROOT, path.normalize(url.pathname));
      if (!file.startsWith(path.join(ROOT, 'web') + path.sep)) throw new Error('outside');
      const bytes = await readFile(file);
      response.writeHead(200, { 'content-type': TYPES[path.extname(file)] || 'application/octet-stream' });
      return response.end(bytes);
    } catch { response.writeHead(404); return response.end('{}'); }
  });
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  let browser = null;
  try {
    const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
    browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
    const page = await (await browser.newContext({ viewport: { width, height: 844 }, hasTouch: width < 600 })).newPage();
    page.setDefaultTimeout(8000);
    const errors = [];
    page.on('pageerror', (error) => errors.push(error.message));
    await page.goto(`http://127.0.0.1:${server.address().port}/`);
    await page.waitForFunction(() => window.ready === true, null, { timeout: 20000 });
    await page.evaluate((on) => document.body.classList.toggle('light-mode', on), light);
    const shot = (name) => process.env.SHOTS && page.screenshot({ path: path.join(process.env.SHOTS, `${name}-${width}-${light ? 'light' : 'dark'}.png`) });
    await run(page, shot);
    assert.deepEqual(errors, []);
  } finally {
    await browser?.close();
    await new Promise((resolve) => server.close(resolve));
  }
}

const unread = (page) => page.locator('.outside-unread').evaluateAll((labels) => labels.map((label) => [label.parentElement.dataset.publicId, label.textContent]));
// Clicks at the control's own middle, and only when nothing covers it there.
async function press(page, locator) {
  await locator.waitFor();
  const at = await locator.evaluate((node) => {
    const box = node.getBoundingClientRect(), x = box.x + box.width / 2, y = box.y + box.height / 2;
    return { x, y, open: node.contains(document.elementFromPoint(x, y)), inside: box.left >= 0 && box.right <= innerWidth && box.bottom <= innerHeight };
  });
  assert.ok(at.open && at.inside, 'the control can be reached: ' + JSON.stringify(at));
  await page.mouse.click(at.x, at.y);
}
const fits = (page) => page.evaluate(() => document.documentElement.scrollWidth <= innerWidth);

for (const width of [390, 1280]) for (const light of [false, true]) {
  test(`a direct chat at ${width} px, ${light ? 'light' : 'dark'}`, () => withPage(width, light, async (page, shot) => {
    const run = { id: 'r1', session_id: 's1', status: 'running', created_at: 1766600200 };
    await page.evaluate((state) => openChat(state), chat({ name: 'Claude', way: 'mcp_tools' }, { runs: [run], outside: { unread: ['m2'], held: null } }));
    const field = page.locator('.composer-input');
    await page.waitForFunction(() => document.querySelector('.composer-input').placeholder === 'Message Claude');
    assert.ok(await page.getByText('Claude reads this with its next step.').isVisible());
    assert.deepEqual(await unread(page), [['m2', 'Not read yet']]);
    await shot('unread');

    // Sending: stored for the outside agent, marked, then read with its next answer.
    await field.fill('Stop at ten files.');
    await press(page, page.locator('.composer-btn-send'));
    await page.waitForFunction(() => document.querySelectorAll('.outside-unread').length === 2);
    assert.equal(await field.getAttribute('placeholder'), 'Message Claude', 'also after the composer changed shape');
    await page.evaluate(() => { server.outside.unread = []; return poll(); });
    assert.deepEqual(await unread(page), []);

    await press(page, page.locator('.composer-btn-stop'));
    const go = page.getByRole('button', { name: 'Let Claude continue' });
    await go.waitFor();
    const sent = await page.evaluate(() => calls.map((call) => call.url));
    assert.ok(sent.includes('/sessions/s1/stop'));
    assert.ok(!sent.some((url) => url.startsWith('/runs/')), 'the whole client is stopped, not one run');
    assert.ok(await page.getByText('You stopped Claude').isVisible());
    assert.ok(await fits(page));
    await shot('held');

    // A refused press says why and can be repeated.
    await page.evaluate(() => { failContinue = true; });
    await press(page, go);
    await page.getByText('The server did not answer.').waitFor();
    assert.ok(await go.isEnabled());
    await press(page, go);
    await go.waitFor({ state: 'detached' });
    const presses = await page.evaluate(() => calls.filter((call) => call.url.endsWith('/continue')).map((call) => call.body));
    assert.deepEqual(presses, [{ request_id: 'request-1' }, { request_id: 'request-1' }]);
  }));
}

for (const width of [390, 1280]) test(`a question of a direct call shows at ${width} px, in a chat without a message and after one`, () => withPage(width, false, async (page, shot) => {
  const question = { after_seq: 0, run_id: 'r1', created_at: 1766599990500, revision: 1, component: { id: 'colour', type: 'choice', authority: 'user_reply',
    placement: 'inline', title: 'Colour', lifecycle: {}, data: { prompt: 'Which colour?', options: [{ id: 'option-1', label: 'Blue' }, { id: 'option-2', label: 'Red' }] } } };
  const run = { id: 'r1', session_id: 's1', status: 'completed', created_at: 1766600050 };
  const label = { name: 'Claude', way: 'mcp_tools' };
  await page.evaluate((state) => openChat(state), chat(label, { messages: [], runs: [run], components: [question] }));
  await page.getByText('Which colour?').waitFor();
  const blue = page.getByText('Blue', { exact: true });
  assert.ok(await blue.isVisible() && await fits(page));
  await shot('question');
  const order = () => page.evaluate(() => [...document.querySelectorAll('#chat-messages-inner > *')].map((node) => node.dataset.componentId || node.dataset.publicId).filter(Boolean));
  // What the person types later stands under it, also after the page is opened anew.
  const later = chat(label).messages;
  await page.evaluate((messages) => { server.messages = messages; return poll(); }, later);
  await page.evaluate((state) => openChat(state), chat(label, { runs: [run], components: [question, { ...question, created_at: 1766600050500, component: { ...question.component, id: 'second' } }] }));
  await page.getByText('And keep the old file.').waitFor();
  await page.waitForFunction(() => [...document.querySelectorAll('[data-component-id]')].every((node) => !node.hidden));
  assert.deepEqual(await order(), ['colour', 'm1', 'second', 'm2']);
}));

test('a long name that is markup stays text on a phone', () => withPage(390, false, async (page, shot) => {
  const name = '<img src=x onerror="window.hacked=1">' + 'W'.repeat(60);
  await page.evaluate((state) => openChat(state), chat({ name, way: 'mcp_tools' }, { outside: { unread: [], held: 'request-1' } }));
  const go = page.getByRole('button', { name: `Let ${name} continue` });
  await go.waitFor();
  assert.equal(await page.locator('#composer img[src="x"]').count(), 0);
  assert.equal(await page.evaluate(() => window.hacked), undefined);
  assert.ok(await fits(page));
  await shot('long-name');
}));

test('an ask chat has only the card, an ordinary chat nothing', () => withPage(390, true, async (page) => {
  await page.evaluate((state) => openChat(state), chat({ name: 'Claude', way: 'a2a' }, { outside: { unread: [], held: 'request-1' } }));
  await page.getByRole('button', { name: 'Let Claude continue' }).waitFor();
  assert.equal(await page.locator('.composer-input').getAttribute('placeholder'), 'Send a message');
  assert.equal(await page.getByText('reads this with its next step').count(), 0);

  const run = { id: 'r1', session_id: 's1', status: 'running', created_at: 1766600200 };
  await page.evaluate((state) => openChat(state), chat(null, { runs: [run] }));
  await page.waitForFunction(() => !document.querySelector('.outside-held'));
  assert.equal(await page.locator('.composer-input').getAttribute('placeholder'), 'Send a message');
  assert.equal(await page.locator('.outside-unread').count(), 0);
  await press(page, page.locator('.composer-btn-stop'));
  await page.waitForFunction(() => calls.some((call) => call.url === '/runs/r1/cancel'));
  assert.ok(await page.evaluate(() => !calls.some((call) => call.url === '/sessions/s1/stop')));
}));
