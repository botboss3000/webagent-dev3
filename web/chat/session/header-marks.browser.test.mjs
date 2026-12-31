// Browser fixture: the chat header's section-mode mark squares. The marks must send their
// PATCH/archive/unarchive through the transport's request helper, follow the session menu
// order, clear their remembered state when hidden (Main Chat or list mode), and show a
// failed press as the chat's note.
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
  'chat-header': { rows: [{ left: [], center: [], right: ['session-title'] }], controls: {} },
  'chat-footer': {
    surface: { style: 'plain', fill: 'page', ink: 'theme' },
    controls: { input: { placeholder: 'Send a message' } },
    idle: { rows: { 1: row } }, active: { rows: { 1: row } },
  },
  'chat-messages': { user: { surface: { style: 'plain', fill: 'tint', ink: 'auto' } }, agent: { surface: { style: 'plain', fill: null, ink: 'inherit' } }, kinds: {}, gutters: {} },
  'chat-scroll': {}, 'chat-session': { zoom: {} }, 'screen-wake': {},
};
const PAGE = `<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<link rel="stylesheet" href="/web/shell/tokens.css"><link rel="stylesheet" href="/web/chat/chat.css">
<link rel="stylesheet" href="/web/chat/header/header.css"><link rel="stylesheet" href="/web/chat/controls/session-title/session-title.css">
<link rel="stylesheet" href="/web/chat/composer/composer.css"><link rel="stylesheet" href="/web/chat/composer-above.css">
<link rel="stylesheet" href="/web/components/control-box/control-box.css">
<script src="/web/vendor/marked.min.js"></script><script src="/web/vendor/purify.min.js"></script>
<body style="margin:0"><div id="chat-panel" style="height:100vh;display:flex;flex-direction:column"></div>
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

async function openChatPage(browser, port) {
  const page = await (await browser.newContext({ viewport: { width: 1280, height: 844 } })).newPage();
  page.setDefaultTimeout(8000);
  const errors = [];
  page.on('pageerror', (error) => errors.push(error.message));
  await page.goto(`http://127.0.0.1:${port}/`);
  await page.waitForFunction(() => window.ready === true, null, { timeout: 20000 });
  await page.evaluate(() => window.openChat());
  return { page, errors };
}

const markState = (page) => page.evaluate(() => {
  const marks = document.querySelector('.chat-session-marks');
  return { hidden: marks.hidden, buttons: [...marks.querySelectorAll('.sess-mark')].map((button) => button.dataset.mark) };
});

test('header marks in a transported chat use the transport request helper, not the app api', async () => {
  const { server, port } = await startServer();
  let browser = null;
  try {
    const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
    browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
    const { page, errors } = await openChatPage(browser, port);
    await page.waitForFunction(() => {
      const marks = document.querySelector('.chat-session-marks');
      return marks && !marks.hidden && marks.querySelector('[data-mark="settle"]');
    });
    await page.locator('.chat-session-title-wrap').hover();
    await page.locator('.chat-session-marks [data-mark="settle"]').click();
    await page.waitForFunction(() => window.calls.some((call) => call.method === 'PATCH' && call.url === '/sessions/s1' && call.body?.settled === true));
    assert.equal((await page.evaluate(() => window.appApiCalls.length)), 0, 'settle did not use the app api');
    await page.locator('.chat-session-title-wrap').hover();
    const archive = page.locator('.chat-session-marks [data-mark="archive"]');
    await archive.click();
    assert.equal(await archive.evaluate((el) => el.classList.contains('is-armed')), true, 'archive asks twice');
    await archive.click();
    await page.waitForFunction(() => window.calls.some((call) => call.method === 'POST' && call.url === '/sessions/s1/archive'));
    assert.equal((await page.evaluate(() => window.appApiCalls.length)), 0, 'archive did not use the app api');
    await page.waitForFunction(() => document.querySelector('.chat-session-marks [data-mark="archive"]')?.classList.contains('is-active'));
    await page.locator('.chat-session-title-wrap').hover();
    await page.locator('.chat-session-marks [data-mark="archive"]').click();
    await page.waitForFunction(() => window.calls.some((call) => call.method === 'POST' && call.url === '/sessions/s1/unarchive'));
    assert.equal((await page.evaluate(() => window.appApiCalls.length)), 0, 'un-archive did not use the app api');
    // Opening a Main Chat hides the marks; reopening the markable chat draws them again.
    await page.evaluate(() => window.openSessionById('main'));
    await page.waitForFunction(() => {
      const marks = document.querySelector('.chat-session-marks');
      return marks.hidden && marks.querySelectorAll('.sess-mark').length === 0;
    });
    await page.evaluate(() => window.openSessionById('s1'));
    await page.waitForFunction(() => {
      const marks = document.querySelector('.chat-session-marks');
      return !marks.hidden && marks.querySelectorAll('.sess-mark').length === 2;
    });
    // Switching to list mode hides them; switching back draws them again.
    await page.evaluate(() => window.setMode('list'));
    await page.waitForFunction(() => {
      const marks = document.querySelector('.chat-session-marks');
      return marks.hidden && marks.querySelectorAll('.sess-mark').length === 0;
    });
    await page.evaluate(() => window.setMode('section'));
    await page.waitForFunction(() => {
      const marks = document.querySelector('.chat-session-marks');
      return !marks.hidden && marks.querySelectorAll('.sess-mark').length === 2;
    });
    // A failed press is shown as the chat's note and re-enables the mark.
    await page.evaluate(() => { window.failPatch = true; });
    await page.locator('.chat-session-title-wrap').hover();
    await page.locator('.chat-session-marks [data-mark="settle"]').click();
    await page.waitForFunction(() => window.notes.includes('Session is archived'));
    assert.equal(await page.locator('.chat-session-marks [data-mark="settle"]').isDisabled(), false, 'a failed press re-enables the mark');
    assert.deepEqual(errors, []);
  } finally {
    await browser?.close();
    await new Promise((resolve) => server.close(resolve));
  }
});

test('header marks follow the session menu order', async () => {
  let menuOrder = ['pin', 'rename', 'flag'];
  const { server, port } = await startServer(() => menuOrder);
  let browser = null;
  try {
    const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
    browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
    for (const [order, expected] of [
      [['pin', 'rename', 'flag'], ['settle']],
      [['pin', 'rename', 'archive'], ['archive']],
      [['pin', 'rename'], []],
    ]) {
      menuOrder = order;
      const { page, errors } = await openChatPage(browser, port);
      if (expected.length) {
        await page.waitForFunction((count) => {
          const marks = document.querySelector('.chat-session-marks');
          return marks && !marks.hidden && marks.querySelectorAll('.sess-mark').length === count;
        }, expected.length);
      } else {
        await page.waitForFunction(() => {
          const marks = document.querySelector('.chat-session-marks');
          return marks && marks.hidden && marks.querySelectorAll('.sess-mark').length === 0;
        });
      }
      assert.deepEqual(await markState(page), { hidden: expected.length === 0, buttons: expected }, JSON.stringify(order));
      assert.deepEqual(errors, []);
      await page.context().close();
    }
  } finally {
    await browser?.close();
    await new Promise((resolve) => server.close(resolve));
  }
});
