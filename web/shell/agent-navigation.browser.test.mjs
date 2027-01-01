// Moving between agents in the web shell never reloads the document: the address carries it, rapid clicks settle on the last choice, the New agent entry swaps in
// its form and back, and the chat's unsent draft survives all of it. Picking an agent swaps the sidebar to its pages (agent-nav.js). Ported by function from the old
// Agents-tab navigation test, which exercised the old tab host.

import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const WEB = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const TYPES = { '.html': 'text/html', '.css': 'text/css', '.js': 'text/javascript', '.mjs': 'text/javascript', '.json': 'application/json', '.svg': 'image/svg+xml' };
const AGENTS = [{ id: 'alpha', name: 'Alpha', owned: true, can_manage: true }, { id: 'beta', name: 'Beta', owned: true, can_manage: true }];

const server = createServer(async (request, response) => {
  const url = new URL(request.url, 'http://127.0.0.1');
  const json = (status, body) => { response.writeHead(status, { 'content-type': 'application/json', 'cache-control': 'no-store' }); response.end(JSON.stringify(body)); };
  if (url.pathname === '/api/v3/auth/setup-status') return json(200, { initialized: true });
  if (url.pathname === '/api/v3/auth/me') return json(200, { is_admin: false, user_id: 'fixture', csrf_token: 'fixture' });
  if (url.pathname === '/api/v3/models/agents') return json(200, { agents: AGENTS });
  if (url.pathname.startsWith('/api/') || url.pathname.startsWith('/config/')) return json(404, { error: 'not found' });
  try {
    const file = path.resolve(WEB, '..', '.' + url.pathname);
    if (!file.startsWith(WEB + path.sep)) throw Error('outside');
    const body = await readFile(file);
    response.writeHead(200, { 'content-type': TYPES[path.extname(file)] || 'application/octet-stream' });
    response.end(body);
  } catch {
    response.writeHead(404);
    response.end('missing');
  }
});
await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
const browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
test.after(async () => { await browser.close(); await new Promise((resolve) => server.close(resolve)); });

for (const viewport of [{ name: 'desktop', width: 1280, height: 900, touch: false }, { name: 'phone', width: 390, height: 844, touch: true }]) {
  test(`agent navigation keeps one document, the last choice and the draft (${viewport.name})`, async () => {
    const context = await browser.newContext({ viewport: { width: viewport.width, height: viewport.height }, hasTouch: viewport.touch, isMobile: viewport.touch, reducedMotion: 'reduce' });
    const page = await context.newPage();
    page.setDefaultTimeout(8000);
    const errors = [];
    page.on('pageerror', (error) => errors.push(error.message));
    await page.goto(`http://127.0.0.1:${server.address().port}/web/index.html#/agents/alpha`);
    await page.waitForFunction(() => !document.body.classList.contains('is-booting'));
    const origin = await page.evaluate(() => performance.timeOrigin);
    const item = (name) => page.locator('#sidebar-nav .nav-item', { has: page.locator('.nav-label', { hasText: new RegExp(`^${name}$`) }) });
    const back = page.locator('#sidebar-nav .nav-agent-back');
    const menuOpen = () => page.evaluate(() => document.body.classList.contains('menu-open'));
    // On a phone the sidebar is a drawer: open it, and let it slide in, before choosing. Picking an
    // agent keeps it open on that agent's pages; any other page closes it.
    const showMenu = async () => {
      if (!viewport.touch || await menuOpen()) return;
      await page.waitForFunction(() => document.querySelector('#sidebar').getBoundingClientRect().right <= 0);
      await page.click('#sidebar-button');
      await page.waitForFunction(() => document.body.classList.contains('menu-open') && document.querySelector('#sidebar').getBoundingClientRect().x === 0);
    };
    // An agent's pages replace the main menu: its back row returns to the menu first.
    const open = async (name) => {
      await showMenu();
      if (await back.count()) await back.click();
      await item(name).click();
    };
    const hash = () => page.evaluate(() => location.hash);

    // The page of an agent opens the sidebar on that agent: its back row and its own pages.
    await back.waitFor({ state: 'attached' });
    assert.match(await back.textContent(), /Alpha/);

    // An unsent draft in the chat composer must survive moving between agents.
    // Set through the page: on a phone the chat is its own page, so the field is not visible here.
    await page.waitForSelector('#composer .composer-input', { state: 'attached' });
    await page.evaluate(() => {
      const field = document.querySelector('#composer .composer-input');
      field.value = 'Unsaved draft';
      field.dispatchEvent(new Event('input', { bubbles: true }));
    });

    // Picking an agent swaps the sidebar to it and opens its landing page.
    await open('Beta');
    await page.waitForFunction(() => location.hash.startsWith('#/agents/beta/'));
    assert.match(await back.textContent(), /Beta/);
    assert.ok(await page.locator('#sidebar-nav .nav-agent-pages .nav-item').count() > 0, 'the agent pages are listed');
    if (viewport.touch) assert.equal(await menuOpen(), true, 'the drawer stays open on the agent pages');

    // Rapid clicks settle on the last choice, and the page behind it belongs to that agent.
    for (const name of ['Alpha', 'Beta', 'Alpha', 'Beta', 'Alpha']) await open(name);
    await page.waitForFunction(() => location.hash.startsWith('#/agents/alpha/'));

    // New agent swaps in its form; choosing an agent again swaps it out.
    await open('New Agent');
    await page.waitForFunction(() => location.hash === '#/agents/new');
    if (viewport.touch) await page.waitForFunction(() => !document.body.classList.contains('menu-open'));
    await open('Beta');
    await page.waitForFunction(() => location.hash.startsWith('#/agents/beta/'));

    assert.equal(await page.evaluate(() => performance.timeOrigin), origin, 'no document navigation happened');
    assert.equal(await page.evaluate(() => document.querySelector('#composer .composer-input').value), 'Unsaved draft', 'the draft survived');
    assert.match(await hash(), /^#\/agents\/beta\//);
    assert.deepEqual(errors, []);
    await context.close();
  });
}

// On an agent's page the sidebar lists that agent's pages and marks the open one; the back row
// returns to the main menu, where the agent's own row is marked current.
test('the sidebar marks the open agent page, and the agent in the main menu', async () => {
  const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
  page.setDefaultTimeout(5000);
  await page.goto(`http://127.0.0.1:${server.address().port}/web/index.html#/agents/beta/dashboard`);
  await page.waitForSelector('#sidebar-nav .nav-agent-pages .nav-item[aria-current="page"]');
  const current = () => page.$$eval('#sidebar-nav .nav-item[aria-current="page"] .nav-label', (nodes) => nodes.map((node) => node.textContent));
  assert.deepEqual(await current(), ['Dashboard']);
  await page.click('#sidebar-nav .nav-agent-back');
  await page.waitForSelector('#sidebar-nav .nav-agent-row[data-agent-id="beta"]');
  assert.deepEqual(await current(), ['Beta']);
  assert.equal(await page.evaluate(() => document.activeElement?.closest('.nav-agent-row')?.dataset.agentId), 'beta', 'focus returns to the agent row');
  await page.close();
});

// Wiki, Plans and Notifications stay above the account row whatever the list shows. The account section
// may need the whole height: then they give way, not the account row.
test('the pinned pages stand above the account row', async () => {
  for (const [width, height] of [[1280, 900], [1280, 420]]) {
    const page = await browser.newPage({ viewport: { width, height } });
    page.setDefaultTimeout(5000);
    await page.goto(`http://127.0.0.1:${server.address().port}/web/index.html#/agents/beta/dashboard`);
    await page.waitForSelector('#sidebar-nav .nav-agent-pages .nav-item');
    assert.deepEqual(await page.$$eval('#sidebar-pins .nav-label', (nodes) => nodes.map((node) => node.textContent)), ['Wiki', 'Plans', 'Notifications']);
    const box = (what) => page.$eval(what, (node) => { const { top, bottom } = node.getBoundingClientRect(); return { top, bottom }; });
    const pins = await box('#sidebar-pins'), foot = await box('.sidebar-foot'), list = await box('#sidebar-nav');
    assert.ok(Math.abs(pins.bottom - foot.top) < 1 && Math.abs(list.bottom - pins.top) < 1, 'the list, the pinned pages and the account row follow one another');
    await page.click('#account-button');
    await page.waitForTimeout(400);
    assert.ok((await box('#account-button')).bottom <= height, 'the account row stays on screen');
    await page.close();
  }
});

// A phone with the drawer open on an agent's pages: an edge swipe or the back button returns to the
// main menu while the page stays, whatever was open before; from the main menu back works as usual.
test('an edge swipe and the back button go from an agent\'s pages to the main menu', async () => {
  const context = await browser.newContext({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true, reducedMotion: 'reduce' });
  const page = await context.newPage();
  page.setDefaultTimeout(8000);
  const errors = [];
  page.on('pageerror', (error) => errors.push(error.message));
  await page.goto(`http://127.0.0.1:${server.address().port}/web/index.html#/agents/alpha/dashboard`);
  await page.waitForFunction(() => !document.body.classList.contains('is-booting'));
  const cdp = await context.newCDPSession(page);
  const swipeIn = async (to) => {
    await cdp.send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [{ x: 6, y: 400 }] });
    for (let x = 16; x <= to; x += 10) await cdp.send('Input.dispatchTouchEvent', { type: 'touchMove', touchPoints: [{ x, y: 400 }] });
    await cdp.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] });
  };
  const list = (name) => page.waitForFunction((name) => document.body.classList.contains('menu-open')
    && document.querySelector('#sidebar').getBoundingClientRect().x === 0
    && (document.querySelector('#sidebar-nav .nav-agent-back .nav-label')?.textContent || '') === name, name);
  const closed = () => page.waitForFunction(() => !document.body.classList.contains('menu-open') && document.querySelector('#sidebar').getBoundingClientRect().right <= 0);
  const settled = () => page.waitForTimeout(150);
  const hash = () => page.evaluate(() => location.hash);
  const row = (name) => page.locator('#sidebar-nav .nav-item', { has: page.locator('.nav-label', { hasText: new RegExp(`^${name}$`) }) });
  const back = () => page.evaluate(() => history.back());

  // The swipe: the first opens the drawer on the agent's pages, the second goes one list up.
  await swipeIn(300);
  await list('Alpha');
  await settled();
  await swipeIn(200);
  await list('');
  await settled();
  const alpha = await hash();

  // Beta opens in the drawer: back shows the main menu over Beta's page, not Alpha's page.
  await row('Beta').click();
  await list('Beta');
  await page.waitForFunction(() => location.hash.startsWith('#/agents/beta/'));
  await settled();
  const beta = await hash();
  await back();
  await list('');
  await settled();
  assert.equal(await hash(), beta, 'the page stays');
  await back();
  await closed();
  await page.waitForFunction((alpha) => location.hash === alpha, alpha);

  // The arrow and a closed drawer leave no stale entry: the next back press leaves the page as usual.
  await page.evaluate(() => { location.hash = '#/agents/beta/dashboard'; });
  await settled();
  await page.click('#sidebar-button');
  await list('Beta');
  await page.click('#sidebar-nav .nav-agent-back');
  await list('');
  await settled();
  await row('Beta').click();
  await list('Beta');
  await settled();
  await page.evaluate(() => document.dispatchEvent(new CustomEvent('shell:sidebar')));
  await closed();
  await settled();
  assert.equal(await hash(), beta);
  await back();
  await page.waitForFunction((alpha) => location.hash === alpha, alpha);

  // A page picked in the list replaces the drawer's entries: back returns to the page before it.
  await page.click('#sidebar-button');
  await list('Alpha');
  const other = page.locator('#sidebar-nav .nav-agent-pages .nav-item:not([aria-current])').first();
  await other.click();
  await closed();
  await page.waitForFunction((alpha) => location.hash !== alpha, alpha);
  await back();
  await page.waitForFunction((alpha) => location.hash === alpha, alpha);

  // Two pages pressed at once: the second opens and stays, and the next back press still counts.
  await page.click('#sidebar-button');
  await list('Alpha');
  await settled();
  const second = await page.evaluate(() => {
    const [one, two] = document.querySelectorAll('#sidebar-nav .nav-agent-pages .nav-item:not([aria-current])');
    one.click(); two.click();
    return two.querySelector('.nav-label').textContent;
  });
  await closed();
  const open = () => page.evaluate(() => document.querySelector('#sidebar-nav .nav-agent-pages [aria-current] .nav-label')?.textContent);
  await page.waitForFunction((alpha) => location.hash !== alpha, alpha);
  await settled();
  assert.equal(await open(), second, 'the second page stays');
  await back();
  await page.waitForFunction((alpha) => location.hash === alpha, alpha);

  // The administrators' pages: the same swipe and the same back.
  await page.route('**/api/v3/auth/me', (route) => route.fulfill({ json: { is_admin: true, user_id: 'fixture', csrf_token: 'fixture' } }));
  await page.reload();
  await page.waitForFunction(() => !document.body.classList.contains('is-booting'));
  await page.click('#sidebar-button');
  await list('Alpha');
  await page.click('#sidebar-nav .nav-agent-back');
  await list('');
  await settled();
  for (const up of [() => swipeIn(200), back]) {
    await page.click('#sidebar-nav [data-admin-row]');
    await list('Administrator');
    await settled();
    const admin = await hash();
    await up();
    await list('');
    await settled();
    assert.equal(await hash(), admin, 'the page stays');
  }
  assert.deepEqual(errors, []);
  await context.close();
});
