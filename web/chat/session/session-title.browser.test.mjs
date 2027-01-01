// Browser fixture: the chat header's session bar with a mouse and with real touch sizes. A press on
// its middle opens the session shelf, it carries no settle or archive squares, and its menu
// (right-click or long press) settles, archives and un-archives through the transport's request
// helper. The sidebar button's unread dot stays small and leaves the button its touch target.
import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..', '..');
const TYPES = { '.html': 'text/html; charset=utf-8', '.css': 'text/css', '.js': 'text/javascript; charset=utf-8', '.json': 'application/json', '.svg': 'image/svg+xml' };
const row = { left: [], center: ['input'], right: ['stop', 'send'] };
const CONFIG = {
  'chat-shell': { surface: { style: 'plain' }, widths: { content_max_width: '800px', footer_max_width: '800px' } },
  'chat-header': { rows: [{ left: ['sidebar'], center: [], right: ['session-title'] }], controls: {} },
  'chat-footer': {
    surface: { style: 'plain', fill: 'page', ink: 'theme' },
    controls: { input: { placeholder: 'Send a message' } },
    idle: { rows: { 1: row } }, active: { rows: { 1: row } },
  },
  'chat-messages': { user: { surface: { style: 'plain', fill: 'tint', ink: 'auto' } }, agent: { surface: { style: 'plain', fill: null, ink: 'inherit' } }, kinds: {}, gutters: {} },
  'chat-scroll': {}, 'chat-session': { zoom: {} }, 'screen-wake': {},
};
const PAGE = `<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<link rel="stylesheet" href="/web/shell/tokens.css"><link rel="stylesheet" href="/web/shell/shell.css"><link rel="stylesheet" href="/web/components/button/button.css"><link rel="stylesheet" href="/web/chat/chat.css">
<link rel="stylesheet" href="/web/chat/header/header.css"><link rel="stylesheet" href="/web/chat/controls/session-title/session-title.css">
<link rel="stylesheet" href="/web/chat/composer/composer.css"><link rel="stylesheet" href="/web/chat/composer-above.css">
<link rel="stylesheet" href="/web/components/control-box/control-box.css"><link rel="stylesheet" href="/web/components/shelf/shelf.css"><link rel="stylesheet" href="/web/chat/session/shelf.css">
<script src="/web/vendor/marked.min.js"></script><script src="/web/vendor/purify.min.js"></script>
<body class="has-unread" style="margin:0"><div id="chat-panel" style="height:100vh;display:flex;flex-direction:column"></div>
<script type="module">
import { mountChat } from '/web/chat/chat.js';
window.calls = [];
window.appApiCalls = [];
window.notes = [];
window.failPatch = false;
const realFetch = window.fetch.bind(window);
window.fetch = (input, init) => {
  const url = typeof input === 'string' ? input : input?.url || '';
  if (url.startsWith('/api/v3/')) window.appApiCalls.push({ url, method: init?.method || 'GET' });
  return realFetch(input, init);
};
localStorage.removeItem('v3:sessions-mode');
localStorage.removeItem('v3:sessions-open-sections');
const sessions = {
  s1: { id: 's1', agent_id: 'fixture', title: 'A chat', status: 'active', metadata_revision: 1, last_active_at: 10 },
  main: { id: 'main', agent_id: 'fixture', title: 'Main Chat', main_chat: true, status: 'active', metadata_revision: 1, last_active_at: 20 },
};
const snapshot = (id) => ({ session: { ...sessions[id] }, messages: [], runs: [], last_seq: 0, history_revision: 0,
  access: { can_send: true, can_control: true, can_manage_queue: true }, components: [], queue: [] });
const request = async (url, method = 'GET', body) => {
  calls.push({ url, method, body });
  if (url === '/auth/me') return { user_id: 'u1' };
  const single = url.match(/^\\/sessions\\/(s1|main)(\\?|$)/);
  if (method === 'GET' && single) return structuredClone(snapshot(single[1]));
  const patch = url.match(/^\\/sessions\\/(s1|main)$/);
  if (method === 'PATCH' && patch) {
    if (window.failPatch) throw Object.assign(new Error('Session is archived'), { status: 409 });
    const session = sessions[patch[1]];
    if (session.status === 'archived') {
      const fields = Object.keys(body || {}).filter((key) => !['client_request_id', 'expected_revision'].includes(key) && body[key] != null);
      if (!(fields.length === 1 && fields[0] === 'settled')) throw Object.assign(new Error('Session is archived'), { status: 409 });
    }
    const changes = { ...body };
    delete changes.client_request_id;
    delete changes.expected_revision;
    Object.assign(session, changes);
    session.metadata_revision += 1;
    return { session: { ...session } };
  }
  const lifecycle = url.match(/^\\/sessions\\/(s1|main)\\/(archive|unarchive)$/);
  if (method === 'POST' && lifecycle) {
    const session = sessions[lifecycle[1]];
    session.status = lifecycle[2] === 'archive' ? 'archived' : 'active';
    session.metadata_revision += 1;
    return { session: { ...session } };
  }
  if (url.startsWith('/sessions/stats') || url.startsWith('/sessions?')) return { flags: [], sessions: [], next_offset: null };
  return {};
};
const stream = { addEventListener() {}, removeEventListener() {}, close() {} };
const transport = { request, me: { user_id: 'u1' }, connect: false, welcome: null, createStream: () => stream };
const host = document.querySelector('#chat-panel');
window.openChat = async () => {
  await mountChat(host, 'desktop', 'fixture', transport);
  host.addEventListener('chat:note', (event) => window.notes.push(event.detail?.message));
  await host.attachChat({ ...sessions.s1 });
};
window.openSessionById = async (id) => { await host.openSession({ ...sessions[id] }); };
window.setMode = async (mode) => {
  const { writeMode } = await import('/web/chat/session/sections.js');
  writeMode(mode);
};
document.documentElement.dataset.pointer = matchMedia('(pointer: coarse)').matches ? 'coarse' : 'fine';
window.ready = true;
</script>`;

async function startServer(getMenuOrder = () => ['pin', 'rename', 'flag', 'archive']) {
  const server = createServer(async (request, response) => {
    const url = new URL(request.url, 'http://127.0.0.1');
    const json = (value) => { response.writeHead(200, { 'content-type': TYPES['.json'] }); response.end(JSON.stringify(value)); };
    if (url.pathname === '/favicon.ico') { response.writeHead(204); return response.end(); }
    if (url.pathname === '/') { response.writeHead(200, { 'content-type': TYPES['.html'] }); return response.end(PAGE); }
    if (url.pathname === '/config/web/styles.json') return json({ styles: {} });
    if (url.pathname === '/config/ui/vibrate.json') return json({ enabled: false, duration_ms: 0 });
    const named = url.pathname.match(/^\/config\/web\/chat\/([a-z-]+)\.json$/);
    if (named && named[1] === 'chat-sessions') return json({ menu: { order: getMenuOrder() }, swipe: { order: ['pin', 'rename', 'archive'] } });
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
  return { server, port: server.address().port };
}

async function openChatPage(browser, port, touch = false) {
  const page = await (await browser.newContext({ reducedMotion: 'reduce', hasTouch: touch, isMobile: touch, viewport: touch ? { width: 390, height: 844 } : { width: 1280, height: 844 } })).newPage();
  page.setDefaultTimeout(8000);
  const errors = [];
  page.on('pageerror', (error) => errors.push(error.message));
  await page.goto(`http://127.0.0.1:${port}/`);
  await page.waitForFunction(() => window.ready === true, null, { timeout: 20000 });
  await page.evaluate(() => window.openChat());
  return { page, errors };
}

const middle = (box) => [box.x + box.width / 2, box.y + box.height / 2];

/** Opens the header's session menu: a right-click, or on touch a long press. */
async function openMenu(page, touch) {
  const [x, y] = middle(await page.locator('.chat-session-title').boundingBox());
  if (!touch) await page.mouse.click(x, y, { button: 'right' });
  else {
    const cdp = await page.context().newCDPSession(page);
    await cdp.send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [{ x, y }] });
    await page.waitForTimeout(700);
    await cdp.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] });
  }
  await page.locator('.session-menu').waitFor();
  return page.locator('.session-menu [data-action]').evaluateAll((rows) => rows.map((row) => row.dataset.action));
}

for (const touch of [false, true]) {
  test(`the session bar opens the shelf and its menu settles and archives (${touch ? 'touch' : 'mouse'})`, async () => {
    const { server, port } = await startServer();
    let browser = null;
    try {
      const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
      browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
      const { page, errors } = await openChatPage(browser, port, touch);
      const press = async (locator) => { if (touch) await locator.tap(); else await locator.click(); };
      const bar = page.locator('.chat-session-title');
      await page.waitForFunction(() => document.querySelector('.chat-session-title-label')?.textContent === 'A chat');
      assert.equal(await bar.evaluate((el) => el.dataset.chatControl), 'session-title', 'the button itself is the painted control');
      assert.equal(await page.locator('.chat-panel-head .sess-mark').count(), 0, 'no settle or archive squares on the bar');
      // The unread dot: small, and the button's touch target is still a clear box around it.
      const dot = await page.evaluate(() => {
        const button = document.querySelector('.chat-panel-head .sidebar-button');
        const target = getComputedStyle(button, '::after'), mark = button.querySelector('.sidebar-button-dot');
        const a = button.getBoundingClientRect(), b = mark.getBoundingClientRect();
        return { width: b.width, height: b.height, inside: b.left >= a.left && b.right <= a.right && b.top >= a.top && b.bottom <= a.bottom, target: parseFloat(target.width), paint: target.backgroundColor };
      });
      assert.deepEqual([dot.width, dot.height, dot.inside, dot.paint], [8, 8, true, 'rgba(0, 0, 0, 0)']);
      if (touch) assert.ok(dot.target >= 44, 'the touch target stays thumb sized ' + dot.target);
      // A real press on the middle of the bar reaches the button and opens the shelf.
      const [x, y] = middle(await bar.boundingBox());
      assert.equal(await page.evaluate(([x, y]) => !!document.elementFromPoint(x, y)?.closest('button.chat-session-title'), [x, y]), true);
      if (touch) await page.touchscreen.tap(x, y); else await page.mouse.click(x, y);
      await page.locator('.chat-shelf').waitFor();
      // The shelf lies over the header: held or right-clicked there, it opens no session menu, and the browser none.
      await page.waitForTimeout(500);
      await page.evaluate(() => { window.menus = []; window.addEventListener('contextmenu', (event) => menus.push(event.defaultPrevented)); });
      for (const at of [middle(await page.locator('.chat-shelf-head h2').boundingBox()), [20, y]]) {
        if (!touch) await page.mouse.click(...at, { button: 'right' });
        else {
          const cdp = await page.context().newCDPSession(page);
          await cdp.send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [{ x: at[0], y: at[1] }] });
          await page.waitForTimeout(700);
          await cdp.send('Input.dispatchTouchEvent', { type: 'touchCancel', touchPoints: [] });
        }
        assert.equal(await page.locator('.popover').count(), 0, 'no menu over the shelf');
        assert.equal(await page.locator('.chat-shelf').count(), 1, 'the shelf stays open');
      }
      assert.ok(!(await page.evaluate(() => menus)).includes(false), "never the browser's own menu");
      await page.evaluate(() => document.querySelector('.chat-shelf-backdrop').click());
      await page.waitForFunction(() => !document.querySelector('.chat-shelf'));
      // The menu settles and archives (asking twice), through the transport.
      const before = await page.evaluate(() => window.appApiCalls.length);
      assert.deepEqual((await openMenu(page, touch)).filter((id) => ['settle', 'archive'].includes(id)), ['settle', 'archive']);
      await press(page.locator('.session-menu [data-action="settle"]'));
      await page.waitForFunction(() => window.calls.some((call) => call.method === 'PATCH' && call.url === '/sessions/s1' && call.body?.settled === true));
      await page.waitForFunction(() => !document.querySelector('.session-menu'));
      await page.waitForTimeout(750); // A second right-click this soon counts as the first press.
      await openMenu(page, touch);
      const archive = page.locator('.session-menu [data-action="archive"]');
      await press(archive);
      assert.equal(await archive.evaluate((el) => el.classList.contains('is-armed')), true, 'archive asks twice');
      await press(archive);
      await page.waitForFunction(() => window.calls.some((call) => call.method === 'POST' && call.url === '/sessions/s1/archive'));
      await page.waitForFunction(() => !document.querySelector('.session-menu'));
      assert.equal(await page.evaluate(() => window.appApiCalls.length), before, 'nothing went through the app api');
      assert.deepEqual(errors, []);
    } finally {
      await browser?.close();
      await new Promise((resolve) => server.close(resolve));
    }
  });
}

test('the header menu offers settle and archive only where the session menu order does', async () => {
  let menuOrder = [];
  const { server, port } = await startServer(() => menuOrder);
  let browser = null;
  try {
    const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
    browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
    for (const [order, expected] of [[['pin', 'flag'], ['settle', 'pin']], [['pin', 'archive'], ['pin', 'archive']]]) {
      menuOrder = order;
      const { page, errors } = await openChatPage(browser, port);
      await page.waitForFunction(() => document.querySelector('.chat-session-title-label')?.textContent === 'A chat');
      const shown = await openMenu(page, false);
      assert.deepEqual(shown.filter((id) => ['pin', 'settle', 'archive'].includes(id)), expected);
      assert.deepEqual(errors, []);
      await page.context().close();
    }
  } finally {
    await browser?.close();
    await new Promise((resolve) => server.close(resolve));
  }
});
