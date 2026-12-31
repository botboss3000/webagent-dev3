// Browser fixture: an archived session's header marks. Settling it keeps it archived, and
// un-archiving returns it to active with the settled mark still set.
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
  'chat-sessions': { menu: { order: ['pin', 'rename', 'flag', 'archive'] }, swipe: { order: ['pin', 'rename', 'archive'] } },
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
localStorage.removeItem('v3:sessions-mode');
localStorage.removeItem('v3:sessions-open-sections');
const session = { id: 's1', agent_id: 'fixture', title: 'Archived chat', status: 'archived', metadata_revision: 4, last_active_at: 10 };
const snapshot = () => ({ session: { ...session }, messages: [], runs: [], last_seq: 0, history_revision: 0,
  access: { can_send: true, can_control: true, can_manage_queue: true }, components: [], queue: [] });
const request = async (url, method = 'GET', body) => {
  calls.push({ url, method, body });
  if (url === '/auth/me') return { user_id: 'u1' };
  if (method === 'GET' && /^\\/sessions\\/s1(\\?|$)/.test(url)) return structuredClone(snapshot());
  if (method === 'PATCH' && url === '/sessions/s1') {
    const fields = Object.keys(body || {}).filter((key) => !['client_request_id', 'expected_revision'].includes(key) && body[key] != null);
    if (session.status === 'archived' && !(fields.length === 1 && fields[0] === 'settled')) throw Object.assign(new Error('Session is archived'), { status: 409 });
    const changes = { ...body };
    delete changes.client_request_id;
    delete changes.expected_revision;
    Object.assign(session, changes);
    session.metadata_revision += 1;
    return { session: { ...session } };
  }
  if (method === 'POST' && url === '/sessions/s1/archive') {
    session.status = 'archived';
    session.metadata_revision += 1;
    return { session: { ...session } };
  }
  if (method === 'POST' && url === '/sessions/s1/unarchive') {
    session.status = 'active';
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
  await host.attachChat({ ...session });
};
window.sessionState = () => ({ ...session });
window.ready = true;
</script>`;

test('archived header marks settle in place and un-archive to settled', async () => {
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
    const page = await (await browser.newContext({ viewport: { width: 1280, height: 844 } })).newPage();
    page.setDefaultTimeout(8000);
    const errors = [];
    page.on('pageerror', (error) => errors.push(error.message));
    await page.goto(`http://127.0.0.1:${server.address().port}/`);
    await page.waitForFunction(() => window.ready === true, null, { timeout: 20000 });
    await page.evaluate(() => window.openChat());
    await page.waitForFunction(() => {
      const marks = document.querySelector('.chat-session-marks');
      return marks && !marks.hidden && marks.querySelectorAll('.sess-mark').length === 2;
    });
    const state = () => page.evaluate(() => {
      const marks = document.querySelector('.chat-session-marks');
      return {
        hidden: marks.hidden,
        settle: marks.querySelector('[data-mark="settle"]')?.classList.contains('is-active'),
        archive: marks.querySelector('[data-mark="archive"]')?.classList.contains('is-active'),
      };
    });
    assert.deepEqual(await state(), { hidden: false, settle: false, archive: true });
    // Settling an archived session saves the mark and leaves it archived.
    await page.locator('.chat-session-title-wrap').hover();
    await page.locator('.chat-session-marks [data-mark="settle"]').click();
    await page.waitForFunction(() => window.calls.some((call) => call.method === 'PATCH' && call.url === '/sessions/s1' && call.body?.settled === true));
    await page.waitForFunction(() => document.querySelector('.chat-session-marks [data-mark="settle"]')?.classList.contains('is-active'));
    assert.deepEqual(await state(), { hidden: false, settle: true, archive: true });
    assert.deepEqual(await page.evaluate(() => window.sessionState()), { id: 's1', agent_id: 'fixture', title: 'Archived chat', status: 'archived', metadata_revision: 5, last_active_at: 10, settled: true });
    // Un-archiving returns it active while keeping the settled mark.
    await page.locator('.chat-session-title-wrap').hover();
    await page.locator('.chat-session-marks [data-mark="archive"]').click();
    await page.waitForFunction(() => window.calls.some((call) => call.method === 'POST' && call.url === '/sessions/s1/unarchive'));
    await page.waitForFunction(() => !document.querySelector('.chat-session-marks [data-mark="archive"]')?.classList.contains('is-active'));
    assert.deepEqual(await state(), { hidden: false, settle: true, archive: false });
    assert.deepEqual(await page.evaluate(() => window.sessionState()), { id: 's1', agent_id: 'fixture', title: 'Archived chat', status: 'active', metadata_revision: 6, last_active_at: 10, settled: true });
    assert.deepEqual(errors, []);
  } finally {
    await browser?.close();
    await new Promise((resolve) => server.close(resolve));
  }
});
