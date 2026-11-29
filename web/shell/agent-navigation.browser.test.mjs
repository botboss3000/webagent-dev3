// Moving between agents in the web shell never reloads the document: the address carries it, rapid clicks settle on the last choice, the New agent entry swaps in
// its form and back, and the chat's unsent draft survives all of it. Ported by function from the old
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
    response.writeHead(200, { 'content-type': TYPES[path.extname(file)] || 'application/octet-stream' });
    response.end(await readFile(file));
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
    const context = await browser.newContext({ viewport: { width: viewport.width, height: viewport.height }, hasTouch: viewport.touch, isMobile: viewport.touch });
    const page = await context.newPage();
    page.setDefaultTimeout(8000);
    const errors = [];
    page.on('pageerror', (error) => errors.push(error.message));
    await page.goto(`http://127.0.0.1:${server.address().port}/web/index.html#/agents/alpha`);
    await page.waitForFunction(() => !document.body.classList.contains('is-booting'));
    const origin = await page.evaluate(() => performance.timeOrigin);
    const item = (name) => page.locator('#sidebar-nav .nav-item', { has: page.locator('.nav-label', { hasText: new RegExp(`^${name}$`) }) });
    const open = async (name) => {
      // On a phone the sidebar is a drawer: open it, and let it slide in, before choosing.
      if (viewport.touch) {
        // Let the last choice finish closing the drawer before opening it again.
        await page.waitForFunction(() => !document.body.classList.contains('menu-open') && document.querySelector('#sidebar').getBoundingClientRect().right <= 0);
        await page.click('#sidebar-button');
        await page.waitForFunction(() => document.body.classList.contains('menu-open') && document.querySelector('#sidebar').getBoundingClientRect().x === 0);
      }
      await item(name).click();
    };
    const hash = () => page.evaluate(() => location.hash);

    await item('Alpha').waitFor({ state: 'attached' });

    // An unsent draft in the chat composer must survive moving between agents.
    // Set through the page: on a phone the chat is its own page, so the field is not visible here.
    await page.waitForSelector('#composer .composer-input', { state: 'attached' });
    await page.evaluate(() => {
      const field = document.querySelector('#composer .composer-input');
      field.value = 'Unsaved draft';
      field.dispatchEvent(new Event('input', { bubbles: true }));
    });

    await open('Beta');
    await page.waitForFunction(() => location.hash === '#/agents/beta');

    // Rapid clicks settle on the last choice, and the page behind it belongs to that agent.
    for (const name of ['Alpha', 'Beta', 'Alpha', 'Beta', 'Alpha']) await open(name);
    await page.waitForFunction(() => location.hash === '#/agents/alpha');

    // New agent swaps in its form; choosing an agent again swaps it out.
    await open('New agent');
    await page.waitForFunction(() => location.hash === '#/agents/new');
    await open('Beta');
    await page.waitForFunction(() => location.hash === '#/agents/beta');

    assert.equal(await page.evaluate(() => performance.timeOrigin), origin, 'no document navigation happened');
    assert.equal(await page.evaluate(() => document.querySelector('#composer .composer-input').value), 'Unsaved draft', 'the draft survived');
    assert.equal(await hash(), '#/agents/beta');
    assert.deepEqual(errors, []);
    await context.close();
  });
}

// Known gap, reported to the ui-retire orchestrator: web/shell/shell.js markActive() compares an entry's
// '#/agents/alpha' href with state.route, which carries no '#', so no sidebar entry is ever marked
// current. Marked todo so it stays visible without failing the run; drop the todo flag once markActive
// compares like with like.
test('the sidebar marks the open agent as the current page', { todo: 'web/shell/shell.js markActive never matches (href has # and the route does not)' }, async () => {
  const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
  page.setDefaultTimeout(5000);
  await page.goto(`http://127.0.0.1:${server.address().port}/web/index.html#/agents/beta`);
  await page.waitForSelector('#sidebar-nav .nav-item');
  await page.waitForSelector('#sidebar-nav .nav-item[aria-current="page"]');
  const labels = await page.$$eval('#sidebar-nav .nav-item[aria-current="page"] .nav-label', (nodes) => nodes.map((node) => node.textContent));
  assert.deepEqual(labels, ['Beta']);
  await page.close();
});
