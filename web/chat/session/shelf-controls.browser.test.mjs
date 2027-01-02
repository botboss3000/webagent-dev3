// Browser fixture: section-mode shelf rows follow the agent's row controls for this person.
// A design that leaves out Archive, Rename or the flag control draws none of the matching
// swipe buttons, hover marks or Settle menu item.
import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..', '..');
const TYPES = { '.css': 'text/css; charset=utf-8', '.js': 'text/javascript; charset=utf-8', '.mjs': 'text/javascript; charset=utf-8' };
const PAGE = `<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1">
<link rel="stylesheet" href="/web/shell/tokens.css"><link rel="stylesheet" href="/web/components/button/button.css">
<link rel="stylesheet" href="/web/components/shelf/shelf.css"><link rel="stylesheet" href="/web/chat/session/shelf.css">
<button id="trigger" type="button">Sessions</button>
<script type="module">
import { openShelf } from '/web/chat/session/shelf.js';
import { answerGroups } from '/web/chat/session/shelf-listing.fixture.js';
window.rows = [
  { id: 'open', title: 'Open chat', agent_id: 'shared_default', status: 'active', last_active_at: 30, metadata_revision: 1 },
  { id: 'arch', title: 'Archived chat', agent_id: 'shared_default', status: 'archived', last_active_at: 5, metadata_revision: 1 },
];
window.rowControls = { shared_default: { menu: ['pin'], swipe: ['pin'] } };
window.calls = [];
window.selected = [];
window.request = async (url, method = 'GET', body) => {
  calls.push({ url, method, body });
  if (url.startsWith('/sessions?')) {
    return answerGroups(window.rows, url, { row_controls: window.rowControls });
  }
  if (url.startsWith('/sessions/') && url.endsWith('/unarchive') && method === 'POST') {
    const id = url.split('/')[2];
    const row = window.rows.find((item) => item.id === id);
    if (!row) { const error = new Error('Session not found'); error.status = 404; throw error; }
    row.status = 'active';
    row.metadata_revision += 1;
    return { session: { ...row } };
  }
  throw Error('Unexpected route ' + url);
};
window.agents = async () => ({ agents: [{ id: 'shared_default', name: 'WebAgent', avatar_color: '#1D4ED8' }] });
window.openIt = (views = null) => openShelf({ views,
  agentId: 'shared_default', current: 'open', trigger: document.getElementById('trigger'),
  request: window.request, agents: window.agents,
  agentMeta: { name: 'WebAgent', avatar_color: '#1D4ED8' },
  startAgent: async () => {}, select: (item) => window.selected.push(item.id),
});
</script>`;

test('section-mode shelf rows follow the agent row controls for this person', async () => {
  const server = createServer(async (req, res) => {
    try {
      const url = new URL(req.url, 'http://localhost');
      if (url.pathname === '/') { res.setHeader('content-type', 'text/html'); return res.end(PAGE); }
      const file = path.resolve(ROOT, '.' + url.pathname);
      if (!file.startsWith(ROOT + '/web/')) throw Error('outside');
      res.setHeader('content-type', TYPES[path.extname(file)] || 'application/octet-stream');
      res.end(await readFile(file));
    } catch {
      res.statusCode = 404;
      res.end('missing');
    }
  });
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  let browser = null;
  try {
    const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
    browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
    const page = await (await browser.newContext({ viewport: { width: 1280, height: 900 } })).newPage();
    page.setDefaultTimeout(6000);
    const errors = [];
    page.on('pageerror', (error) => errors.push(error.message));
    await page.goto('http://127.0.0.1:' + server.address().port + '/');
    const frame = (id) => page.locator(`.chat-shelf-swipe[data-id="${id}"]`);
    const labels = (id) => frame(id).locator('.btn .btn-label').allTextContents();
    const reopen = async (controls) => {
      await page.evaluate((next) => {
        window.rowControls = next;
        localStorage.removeItem('v3:sessions-mode');
        localStorage.setItem('v3:sessions-open-sections', '["needs_input","open"]');
        window.openIt();
      }, controls);
      await page.waitForFunction(() => document.querySelector('.chat-shelf-swipe[data-id="open"]'));
    };
    const close = async () => {
      await page.evaluate(() => document.querySelector('.chat-shelf-backdrop').click());
      await page.waitForFunction(() => !document.querySelector('.chat-shelf'));
    };
    await page.evaluate(() => window.openIt());
    await page.waitForFunction(() => document.querySelector('.chat-shelf-swipe[data-id="open"]'));
    // An agent that shows one view has no button for the other, whatever the person picked elsewhere.
    await close();
    await page.evaluate(() => { localStorage.setItem('v3:sessions-mode', 'section'); window.openIt({ first: 'section', shown: 'list' }); });
    await page.waitForFunction(() => document.querySelector('.chat-shelf-swipe[data-id="open"]'));
    assert.deepEqual([await page.locator('.chat-shelf-mode').count(), await page.locator('.chat-shelf-section-head').count()], [0, 0]);
    await close();
    await page.evaluate(() => { localStorage.removeItem('v3:sessions-mode'); window.openIt({ first: 'list', shown: 'both' }); });
    await page.waitForFunction(() => document.querySelector('.chat-shelf-swipe[data-id="open"]'));
    assert.equal(await page.locator('.chat-shelf-section-head').count(), 0, 'it opens in the list');
    await page.locator('.chat-shelf-mode').click();
    assert.ok(await page.locator('.chat-shelf-section-head').count() > 0);
    await close();
    await page.evaluate(() => { localStorage.removeItem('v3:sessions-mode'); window.openIt(); });
    await page.waitForFunction(() => document.querySelector('.chat-shelf-swipe[data-id="open"]'));
    // A design that offers only Pin draws no section-mode marks, buttons or Settle item.
    assert.deepEqual(await labels('open'), []);
    assert.equal(await frame('open').locator('.chat-shelf-marks').count(), 0, 'no hover marks without controls');
    await page.locator('.chat-shelf-row[data-id="open"]').click({ button: 'right' });
    await page.waitForSelector('.session-menu');
    const noControlsMenu = await page.locator('.session-menu .popover-item').evaluateAll((items) => items.map((item) => item.dataset.action));
    assert.equal(noControlsMenu.includes('settle'), false, 'no Settle item without the flag control');
    assert.equal(noControlsMenu.includes('archive'), false, 'no Archive item without the archive control');
    assert.equal(noControlsMenu.includes('rename'), false, 'no Rename item without the rename control');
    await page.keyboard.press('Escape');
    await page.waitForFunction(() => !document.querySelector('.session-menu'));
    await close();
    // Without Archive, an active row keeps Settle and Rename; an archived row keeps only Settle
    // (no Un-archive and never Rename).
    await reopen({ shared_default: { menu: ['pin', 'rename', 'flag'], swipe: ['pin', 'rename'] } });
    assert.deepEqual(await labels('open'), ['Settle', 'Rename']);
    assert.equal(await frame('open').locator('.chat-shelf-marks .sess-mark.is-archive').count(), 0, 'no archive hover square without Archive');
    assert.equal(await frame('open').locator('.chat-shelf-marks .sess-mark.is-settle').count(), 1);
    await page.locator('.chat-shelf-section-head[data-section="archived"]').click();
    await page.waitForFunction(() => document.querySelector('.chat-shelf-swipe[data-id="arch"]'));
    assert.deepEqual(await labels('arch'), ['Settle'], 'no Un-archive or Rename button on an archived row');
    assert.equal(await frame('arch').locator('.chat-shelf-marks .sess-mark.is-archive').count(), 0, 'no Un-archive hover square without Archive');
    await close();
    // Without the flag control, Settle disappears while Archive and Rename stay.
    await reopen({ shared_default: { menu: ['pin', 'rename', 'archive'], swipe: ['pin', 'rename', 'archive'] } });
    assert.deepEqual(await labels('open'), ['Archive', 'Rename']);
    assert.equal(await frame('open').locator('.chat-shelf-marks .sess-mark.is-settle').count(), 0, 'no settle hover square without the flag control');
    assert.equal(await frame('open').locator('.chat-shelf-marks .sess-mark.is-archive').count(), 1);
    await page.locator('.chat-shelf-row[data-id="open"]').click({ button: 'right' });
    await page.waitForSelector('.session-menu');
    assert.equal(await page.locator('.session-menu [data-action="settle"]').count(), 0, 'no Settle item without the flag control');
    assert.equal(await page.locator('.session-menu [data-action="archive"]').count(), 1);
    assert.equal(await page.locator('.session-menu [data-action="rename"]').count(), 1);
    assert.deepEqual(errors, []);
  } finally {
    await browser?.close();
    await new Promise((resolve) => server.close(resolve));
  }
});

test('section-mode archived rows do not open until they are un-archived', async () => {
  const server = createServer(async (req, res) => {
    try {
      const url = new URL(req.url, 'http://localhost');
      if (url.pathname === '/') { res.setHeader('content-type', 'text/html'); return res.end(PAGE); }
      const file = path.resolve(ROOT, '.' + url.pathname);
      if (!file.startsWith(ROOT + '/web/')) throw Error('outside');
      res.setHeader('content-type', TYPES[path.extname(file)] || 'application/octet-stream');
      res.end(await readFile(file));
    } catch {
      res.statusCode = 404;
      res.end('missing');
    }
  });
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  let browser = null;
  try {
    const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
    browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
    const page = await (await browser.newContext({ viewport: { width: 1280, height: 900 } })).newPage();
    page.setDefaultTimeout(6000);
    const errors = [];
    page.on('pageerror', (error) => errors.push(error.message));
    await page.goto('http://127.0.0.1:' + server.address().port + '/');
    await page.evaluate(() => {
      window.rowControls = { shared_default: { menu: ['pin', 'rename', 'flag', 'archive'], swipe: ['pin', 'rename', 'archive'] } };
      window.openIt();
    });
    await page.waitForFunction(() => document.querySelector('.chat-shelf-swipe[data-id="open"]'));
    await page.locator('.chat-shelf-section-head[data-section="archived"]').click();
    await page.waitForFunction(() => document.querySelector('.chat-shelf-swipe[data-id="arch"]'));
    await page.locator('.chat-shelf-row[data-id="arch"]').click();
    await page.waitForFunction(() => document.querySelector('.chat-shelf-status')?.textContent === 'Un-archive this session to open it');
    assert.deepEqual(await page.evaluate(() => window.selected), [], 'clicking an archived row does not choose it');
    assert.equal(await page.locator('.chat-shelf').count(), 1, 'the shelf stays open');
    await page.locator('.chat-shelf-swipe[data-id="arch"] .chat-shelf-row').hover();
    await page.locator('.chat-shelf-swipe[data-id="arch"] .sess-mark.is-archive').click();
    await page.waitForFunction(() => document.querySelector('.chat-shelf-swipe[data-id="arch"]')?.closest('[data-section="open"]'));
    await page.locator('.chat-shelf-row[data-id="arch"]').click();
    await page.waitForFunction(() => window.selected.includes('arch'));
    await page.waitForFunction(() => !document.querySelector('.chat-shelf'));
    assert.deepEqual(errors, []);
  } finally {
    await browser?.close();
    await new Promise((resolve) => server.close(resolve));
  }
});
